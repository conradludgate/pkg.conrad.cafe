//! Local audit coverage for one exact subject and criterion. This does not
//! establish artifact availability, feed completeness or release maturity.
use std::collections::BTreeSet;

use anyhow::{Context, Result};
use atproto_record::aturi::ATURI;
use redb::{ReadTransaction, ReadableDatabase};
use semver::{Version, VersionReq};
use serde_json::{Value, from_str, json};

use super::{CURRENT, HISTORY, JOBS, Observation, Pin, Queue, links, trust};

fn observed(tx: &ReadTransaction, uri: &str, seq: u64) -> Result<Value> {
    let row: Observation = from_str(
        tx.open_table(HISTORY)?
            .get((uri, seq))?
            .context("missing evidence")?
            .value(),
    )?;
    Ok(row.record.context("missing record")?["value"].take())
}

fn exact(tx: &ReadTransaction, pin: &Pin, kind: &str) -> Result<Option<Value>> {
    if !pin
        .uri
        .parse::<ATURI>()
        .is_ok_and(|uri| uri.collection == kind)
    {
        return Ok(None);
    }
    links::version(tx, &pin.uri, &pin.cid)?
        .map(|seq| observed(tx, &pin.uri, seq))
        .transpose()
}

fn integrity(value: &Value) -> Option<&str> {
    let digest = value["digest"].as_str()?;
    (value["algorithm"] == "sha256"
        && digest.len() == 64
        && digest
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
    .then_some(digest)
}

// Keep unsupported identities out of range comparisons until their
// ecosystem's version and normalization rules are implemented.
fn identity<'a>(release: &'a Value, publisher: &str) -> Option<(&'a str, &'a str, Version)> {
    let purl = release["purl"].as_str()?;
    let (package, version) = purl.rsplit_once('@')?;
    let package_uri = release["package"].as_str()?.parse::<ATURI>().ok()?;
    if package_uri.authority != publisher
        || package_uri.collection != "cafe.conrad.pkg.package"
        || release["version"] != version
    {
        return None;
    }
    let name = if let Some(name) = package.strip_prefix("pkg:cargo/") {
        name
    } else {
        let (method, id) = publisher.strip_prefix("did:")?.split_once(':')?;
        if id != id.to_ascii_lowercase() {
            return None;
        }
        let name = package.strip_prefix(&format!("pkg:pkg.conrad.cafe/{method}/{id}/"))?;
        if name != package_uri.record_key {
            return None;
        }
        name
    };
    if name.is_empty()
        || !name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
    {
        return None;
    }
    let version = Version::parse(version).ok()?;
    if !version.build.is_empty() {
        return None;
    }
    Some((purl, package, version))
}

#[derive(PartialEq)]
enum Effect {
    Review,
    Violation,
    Unknown,
}

enum Subject<'a> {
    Library {
        purl: &'a str,
        package: &'a str,
        version: Version,
        digest: &'a str,
    },
    Recipe,
}

fn matches_pin(value: &Value, pin: &Pin) -> bool {
    value["uri"] == pin.uri && value["cid"] == pin.cid
}

impl Subject<'_> {
    fn effect(&self, pin: &Pin, subject: &Value) -> Option<Effect> {
        match (self, subject["$type"].as_str()?) {
            (Self::Library { purl, digest, .. }, "cafe.conrad.pkg.audit#library")
                if subject["purl"] == *purl
                    && integrity(&subject["integrity"]) == Some(*digest)
                    && (subject.get("release").is_none()
                        || matches_pin(&subject["release"], pin)) =>
            {
                Some(Effect::Review)
            }
            (
                Self::Library {
                    package, version, ..
                },
                "cafe.conrad.pkg.audit#violation",
            ) if subject["package"] == *package => {
                if !package.starts_with("pkg:cargo/") {
                    return Some(Effect::Unknown);
                }
                match VersionReq::parse(subject["requirement"].as_str()?) {
                    Ok(req) => req.matches(version).then_some(Effect::Violation),
                    Err(_) => Some(Effect::Unknown),
                }
            }
            (Self::Recipe, "cafe.conrad.pkg.audit#build")
                if matches_pin(&subject["build"], pin) =>
            {
                Some(Effect::Review)
            }
            (Self::Recipe, "cafe.conrad.pkg.audit#buildViolation")
                if matches_pin(&subject["build"], pin) =>
            {
                Some(Effect::Violation)
            }
            _ => None,
        }
    }
}

impl Queue {
    pub fn coverage(
        &self,
        roots: &BTreeSet<String>,
        pin: &Pin,
        criterion: &Pin,
    ) -> Result<Option<Value>> {
        let tx = self.0.begin_read()?;
        let Some(seq) = links::version(&tx, &pin.uri, &pin.cid)? else {
            return Ok(None);
        };
        let location = pin.uri.parse::<ATURI>()?;
        let value = observed(&tx, &pin.uri, seq)?;
        let missing = |reason: &str| {
            Ok(Some(json!({
                "subject":pin,"criterion":criterion,"roots":roots,"status":"insufficientEvidence",
                "reviews":[],"blocks":[],"gaps":[{"reason":reason}]
            })))
        };
        let subject = match location.collection.as_str() {
            "cafe.conrad.pkg.release" => {
                let Some((purl, package, version)) = identity(&value, &location.authority) else {
                    return missing("unsupportedReleaseIdentity");
                };
                let Some(digest) = integrity(&value["source"]["integrity"]) else {
                    return missing("unsupportedSourceIntegrity");
                };
                Subject::Library {
                    purl,
                    package,
                    version,
                    digest,
                }
            }
            "cafe.conrad.pkg.build" => {
                let release: Pin = serde_json::from_value(value["release"].clone())?;
                let Some(source) = exact(&tx, &release, "cafe.conrad.pkg.release")? else {
                    return missing("missingRelease");
                };
                if integrity(&source["source"]["integrity"]).is_none()
                    || value
                        .get("recipe")
                        .is_some_and(|r| integrity(&r["integrity"]).is_none())
                {
                    return missing("unsupportedRecipeInputs");
                }
                Subject::Recipe
            }
            _ => return Ok(None),
        };
        if exact(&tx, criterion, "cafe.conrad.pkg.criterion")?.is_none() {
            return missing("missingCriterion");
        }
        let targets = match &subject {
            Subject::Library { purl, package, .. } => vec![*purl, *package],
            Subject::Recipe => vec![pin.uri.as_str()],
        };
        let evidence = tx.open_table(links::EVIDENCE)?;
        let current = tx.open_table(CURRENT)?;
        let jobs = tx.open_table(JOBS)?;
        let mut reviews = vec![];
        let mut blocks = vec![];
        let mut gaps = vec![];
        if jobs.get(pin.uri.as_str())?.is_some() {
            gaps.push(json!({"reason":"subjectPending"}));
        }
        for target in targets {
            for entry in evidence.range((target, "", "")..)? {
                let (key, seq) = entry?;
                let (name, uri, cid) = key.value();
                if name != target {
                    break;
                }
                let author = uri.parse::<ATURI>()?;
                let record = observed(&tx, uri, seq.value())?;
                if let Subject::Library { digest, purl, .. } = &subject
                    && author.collection == "cafe.conrad.pkg.release"
                    && author.authority == location.authority
                    && record["purl"] == *purl
                    && integrity(&record["source"]["integrity"]) != Some(*digest)
                {
                    blocks.push(json!({"reason":"conflictingDigest","uri":uri,"cid":cid}));
                    continue;
                }
                if author.collection != "cafe.conrad.pkg.audit"
                    || !record["criteria"]
                        .as_array()
                        .is_some_and(|pins| pins.iter().any(|c| matches_pin(c, criterion)))
                {
                    continue;
                }
                let Some(effect) = subject.effect(pin, &record["subject"]) else {
                    continue;
                };
                // A missing or superseded positive audit stops supplying
                // coverage. A deletion alone cannot clear a known violation.
                if effect == Effect::Review
                    && (current.get(uri)?.is_none_or(|v| v.value() != seq.value())
                        || jobs.get(uri)?.is_some())
                {
                    continue;
                }
                let grant = trust::direct_grant(&tx, roots, &author.authority, criterion)?;
                match grant {
                    trust::Status::Matched { .. } => {}
                    trust::Status::GrantPending if effect != Effect::Review => {}
                    _ => continue,
                }
                let finding = json!({"uri":uri,"cid":cid,"authority":grant});
                match effect {
                    Effect::Review => reviews.push(finding),
                    Effect::Violation => blocks.push(json!({"reason":"violation","audit":finding})),
                    Effect::Unknown => gaps.push(json!({"reason":"unknownRange","audit":finding})),
                }
            }
        }
        if reviews.is_empty() {
            gaps.push(json!({"reason":"missingReview"}));
        }
        let status = if !blocks.is_empty() {
            "blocked"
        } else if gaps.is_empty() {
            "covered"
        } else {
            "insufficientEvidence"
        };
        Ok(Some(json!({
            "subject":pin,"criterion":criterion,"roots":roots,"status":status,
            "reviews":reviews,"blocks":blocks,"gaps":gaps
        })))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{discovery::Location, queue::fixtures::*};

    const ROOT: &str = "did:web:root.org";
    const REVIEWER: &str = "did:web:alice.org";
    const REPORTER: &str = "did:web:bob.org";
    const PURL: &str = "pkg:cargo/foo@1.2.3";

    fn pin(name: &str, cid: &str) -> Pin {
        Pin {
            uri: location(name).uri(),
            cid: cid.into(),
        }
    }

    fn review(author: &str) -> Location {
        Location {
            did: author.into(),
            ..location("audit")
        }
    }

    fn grant(author: &str) -> Location {
        let key = if author == REVIEWER {
            "3jui7kd2z2y2e"
        } else {
            "3jui7kd2z2y2f"
        };
        Location {
            did: ROOT.into(),
            rkey: key.into(),
            ..location("trust")
        }
    }

    fn digest(d: &str) -> Value {
        json!({"algorithm":"sha256","digest":d.repeat(64)})
    }

    fn release() -> Value {
        json!({"package":location("package").uri(),"version":"1.2.3","purl":PURL,"source":{"integrity":digest("a")}})
    }

    fn library() -> Value {
        json!({"$type":"cafe.conrad.pkg.audit#library","purl":PURL,"integrity":digest("a")})
    }

    fn audit(subject: Value) -> Value {
        json!({"criteria":[pin("criterion","c")],"subject":subject})
    }

    fn setup() -> Result<Queue> {
        let q = Queue::new(db())?;
        publish(&q, 1, "release", "r", release())?;
        publish(&q, 2, "criterion", "c", json!({}))?;
        for (seq, author) in [(3, REVIEWER), (4, REPORTER)] {
            publish_at(
                &q,
                seq,
                grant(author),
                "g",
                json!({"subject":author,"criteria":[pin("criterion","c")]}),
            )?;
        }
        publish_at(&q, 5, review(REVIEWER), "a", audit(library()))?;
        Ok(q)
    }

    fn report(q: &Queue, subject: Pin) -> Result<Value> {
        Ok(q.coverage(
            &BTreeSet::from([ROOT.into()]),
            &subject,
            &pin("criterion", "c"),
        )?
        .unwrap())
    }

    #[test]
    fn source_and_recipe_have_independent_coverage() -> Result<()> {
        let q = setup()?;
        let source = pin("release", "r");
        let recipe = pin("build", "b");
        publish(&q, 6, "build", "b", json!({"release":source}))?;
        assert_eq!(report(&q, source.clone())?["status"], "covered");
        assert_eq!(
            report(&q, recipe.clone())?["status"],
            "insufficientEvidence"
        );
        publish_at(
            &q,
            7,
            review(REPORTER),
            "b1",
            audit(json!({"$type":"cafe.conrad.pkg.audit#build","build":recipe})),
        )?;
        assert_eq!(report(&q, recipe.clone())?["status"], "covered");
        publish(&q, 8, "build", "new", json!({"release":source}))?;
        assert_eq!(
            report(&q, pin("build", "new"))?["status"],
            "insufficientEvidence"
        );
        publish_at(
            &q,
            9,
            review(REVIEWER),
            "v",
            audit(json!({"$type":"cafe.conrad.pkg.audit#buildViolation","build":recipe})),
        )?;
        assert_eq!(report(&q, recipe)?["status"], "blocked");
        assert_eq!(report(&q, source)?["status"], "insufficientEvidence");
        Ok(())
    }

    #[test]
    fn known_violation_survives_deletion_until_authority_is_removed() -> Result<()> {
        let q = setup()?;
        let source = pin("release", "r");
        let violation = |req: &str| {
            audit(
                json!({"$type":"cafe.conrad.pkg.audit#violation","package":"pkg:cargo/foo","requirement":req}),
            )
        };
        publish_at(&q, 6, review(REPORTER), "past", violation("<1"))?;
        assert_eq!(report(&q, source.clone())?["status"], "covered");
        publish_at(&q, 7, review(REPORTER), "unknown", violation("not a range"))?;
        assert_eq!(
            report(&q, source.clone())?["status"],
            "insufficientEvidence"
        );
        publish_at(&q, 8, review(REPORTER), "bad", violation(">=1, <2"))?;
        assert_eq!(report(&q, source.clone())?["status"], "blocked");
        publish_at(&q, 9, review(REPORTER), "", Value::Null)?;
        assert_eq!(report(&q, source.clone())?["status"], "blocked");
        publish_at(&q, 10, grant(REPORTER), "", Value::Null)?;
        assert_eq!(report(&q, source.clone())?["status"], "covered");
        publish_at(&q, 11, grant(REVIEWER), "", Value::Null)?;
        assert_eq!(report(&q, source)?["status"], "insufficientEvidence");
        Ok(())
    }

    #[test]
    fn source_requires_purl_digest_and_optional_release_pin_to_agree() -> Result<()> {
        let q = setup()?;
        let source = pin("release", "r");
        let mut wrong_digest = library();
        wrong_digest["integrity"] = digest("b");
        let mut wrong_record = library();
        wrong_record["release"] = json!(pin("release", "other"));
        let mut wrong_purl = library();
        wrong_purl["purl"] = json!("pkg:cargo/foo@1.2.4");
        for (seq, subject) in (6..).zip([
            wrong_digest,
            wrong_record,
            wrong_purl,
            json!({"$type":"cafe.conrad.pkg.audit#full","package":{"purl":PURL}}),
        ]) {
            publish_at(
                &q,
                seq,
                review(REVIEWER),
                &format!("audit{seq}"),
                audit(subject),
            )?;
            assert_eq!(
                report(&q, source.clone())?["status"],
                "insufficientEvidence"
            );
        }
        let mut changed = release();
        changed["source"]["integrity"] = digest("b");
        publish(&q, 10, "release", "r2", changed)?;
        assert_eq!(report(&q, source)?["status"], "blocked");
        Ok(())
    }

    #[test]
    fn missing_bindings_and_unknown_criteria_never_supply_coverage() -> Result<()> {
        let q = setup()?;
        let mut old = release();
        old.as_object_mut().unwrap().remove("purl");
        publish(&q, 6, "release", "old", old)?;
        assert_eq!(
            report(&q, pin("release", "old"))?["gaps"][0]["reason"],
            "unsupportedReleaseIdentity"
        );
        let roots = BTreeSet::from([ROOT.to_owned()]);
        assert_eq!(
            q.coverage(&roots, &pin("release", "r"), &pin("criterion", "absent"))?
                .unwrap()["status"],
            "insufficientEvidence"
        );
        publish(
            &q,
            7,
            "build",
            "unknown",
            json!({"release":pin("release","unknown")}),
        )?;
        assert_eq!(
            report(&q, pin("build", "unknown"))?["gaps"][0]["reason"],
            "missingRelease"
        );
        Ok(())
    }

    #[test]
    fn native_identity_binds_publisher_name_and_version() {
        let mut value = release();
        value["package"] = json!("at://did:web:example.org/cafe.conrad.pkg.package/foo");
        value["purl"] = json!("pkg:pkg.conrad.cafe/web/example.org/foo@1.2.3");
        assert!(identity(&value, "did:web:example.org").is_some());
        assert!(identity(&value, "did:web:other.org").is_none());
        value["version"] = json!("1.2.4");
        assert!(identity(&value, "did:web:example.org").is_none());
    }
}
