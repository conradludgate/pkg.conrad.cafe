//! Exact record versions survive updates. Reverse links come only from the
//! current verified source, even when the target has not been seen yet.
use anyhow::{Context, Result};
use atproto_record::aturi::ATURI;
use redb::{ReadTransaction, ReadableTable, TableDefinition, TableHandle, WriteTransaction};
use serde_json::{Value, from_str, json};

use super::{CURRENT, HISTORY, JOBS, Observation};

// (record URI, record CID) -> latest observation of that version
const VERSIONS: TableDefinition<(&str, &str), u64> = TableDefinition::new("versions");
// (target, optional target CID, source URI) -> (source sequence, source CID)
const INCOMING: TableDefinition<(&str, &str, &str), (u64, &str)> = TableDefinition::new("incoming");

struct Link<'a> {
    kind: &'static str,
    target: &'a str,
    cid: Option<&'a str>,
}

fn links<'a>(value: &'a Value) -> Vec<Link<'a>> {
    let mut out = Vec::new();
    let mut add = |kind, target: &'a Value, cid: Option<&'a Value>| {
        if let Some(target) = target.as_str() {
            out.push(Link {
                kind,
                target,
                cid: cid.and_then(Value::as_str),
            });
        }
    };
    let ty = value["$type"].as_str().unwrap_or_default();
    match ty {
        "cafe.conrad.pkg.release" => {
            add("package", &value["package"], None);
            if let Some(deps) = value["dependencies"].as_array() {
                for dep in deps {
                    add("dependency", &dep["package"], None);
                }
            }
        }
        "cafe.conrad.pkg.build" => {
            let release = &value["release"];
            add("release", &release["uri"], Some(&release["cid"]));
        }
        "cafe.conrad.pkg.audit" | "cafe.conrad.pkg.trust" => {
            if let Some(criteria) = value["criteria"].as_array() {
                for r in criteria {
                    add("criterion", &r["uri"], Some(&r["cid"]));
                }
            }
            let subject = &value["subject"];
            if ty == "cafe.conrad.pkg.trust" {
                add("auditor", subject, None);
            } else {
                match subject["$type"].as_str() {
                    Some("cafe.conrad.pkg.audit#full") => {
                        add("full", &subject["package"]["purl"], None)
                    }
                    Some("cafe.conrad.pkg.audit#delta") => {
                        add("from", &subject["from"]["purl"], None);
                        add("to", &subject["to"]["purl"], None);
                    }
                    Some("cafe.conrad.pkg.audit#violation") => {
                        add("violation", &subject["package"], None)
                    }
                    _ => {}
                }
            }
        }
        _ => {}
    }
    out
}

fn verified_record(row: &Observation) -> Option<&Value> {
    row.proof.as_ref()?;
    row.record.as_ref()
}

pub(super) fn init(tx: &WriteTransaction) -> Result<()> {
    if tx.list_tables()?.any(|t| t.name() == VERSIONS.name()) {
        return Ok(());
    }
    tx.open_table(VERSIONS)?;
    tx.open_table(INCOMING)?;
    let current = tx.open_table(CURRENT)?;
    for entry in tx.open_table(HISTORY)?.iter()? {
        let (key, raw) = entry?;
        let (uri, seq) = key.value();
        let row: Observation = from_str(raw.value())?;
        if let Some(record) = verified_record(&row) {
            let active = current.get(uri)?.is_some_and(|v| v.value() == seq);
            index(tx, uri, seq, record, active)?;
        }
    }
    Ok(())
}

fn index(tx: &WriteTransaction, uri: &str, seq: u64, record: &Value, active: bool) -> Result<()> {
    let cid = record["cid"].as_str().context("missing verified CID")?;
    tx.open_table(VERSIONS)?.insert((uri, cid), seq)?;
    if active {
        let mut incoming = tx.open_table(INCOMING)?;
        for link in links(&record["value"]) {
            incoming.insert((link.target, "", uri), (seq, cid))?;
            if let Some(pin) = link.cid {
                incoming.insert((link.target, pin, uri), (seq, cid))?;
            }
        }
    }
    Ok(())
}

pub(super) fn replace(
    tx: &WriteTransaction,
    uri: &str,
    seq: u64,
    old: Option<&Observation>,
    new: &Observation,
) -> Result<()> {
    if let Some(record) = old.and_then(verified_record) {
        let mut incoming = tx.open_table(INCOMING)?;
        for link in links(&record["value"]) {
            incoming.remove((link.target, "", uri))?;
            if let Some(pin) = link.cid {
                incoming.remove((link.target, pin, uri))?;
            }
        }
    }
    if let Some(record) = verified_record(new) {
        index(tx, uri, seq, record, true)?;
    }
    Ok(())
}

pub(super) fn version(tx: &ReadTransaction, uri: &str, cid: &str) -> Result<Option<u64>> {
    Ok(tx.open_table(VERSIONS)?.get((uri, cid))?.map(|v| v.value()))
}

fn resolve(tx: &ReadTransaction, link: &Link<'_>) -> Result<&'static str> {
    let Ok(uri) = link.target.parse::<ATURI>() else {
        return Ok("unresolved");
    };
    if uri.collection.strip_prefix("cafe.conrad.pkg.") != Some(link.kind) {
        return Ok("wrongCollection");
    }
    let head = tx.open_table(CURRENT)?.get(link.target)?.map(|v| v.value());
    if let Some(cid) = link.cid {
        return Ok(match version(tx, link.target, cid)? {
            None => "unresolved",
            Some(seq) if Some(seq) == head => "current",
            Some(_) => "historical",
        });
    }
    // Mutable package references must never fall back to a historical version.
    let Some(seq) = head else {
        return Ok("unresolved");
    };
    let history = tx.open_table(HISTORY)?;
    let target: Observation = from_str(
        history
            .get((link.target, seq))?
            .context("missing package observation")?
            .value(),
    )?;
    Ok(if verified_record(&target).is_some() {
        "current"
    } else {
        "unresolved"
    })
}

pub(super) fn outgoing(tx: &ReadTransaction, row: &Observation) -> Result<Vec<Value>> {
    let Some(record) = verified_record(row) else {
        return Ok(vec![]);
    };
    let mut result = Vec::new();
    for link in links(&record["value"]) {
        let mut item = json!({"kind":link.kind,"target":link.target});
        if let Some(cid) = link.cid {
            item["cid"] = json!(cid);
        }
        if matches!(link.kind, "package" | "release" | "criterion") {
            item["resolution"] = json!(resolve(tx, &link)?);
        }
        result.push(item);
    }
    Ok(result)
}

pub(super) fn incoming(
    tx: &ReadTransaction,
    target: &str,
    cid: &str,
    after: &str,
) -> Result<Value> {
    let index = tx.open_table(INCOMING)?;
    let jobs = tx.open_table(JOBS)?;
    let mut page = Vec::new();
    for entry in index.range((target, cid, after)..)? {
        let (key, source) = entry?;
        let (name, pin, uri) = key.value();
        if (name, pin) != (target, cid) {
            break;
        }
        if uri == after {
            continue;
        }
        let (seq, source_cid) = source.value();
        page.push(json!({"uri":uri,"cid":source_cid,"seq":seq,"refreshOutstanding":jobs.get(uri)?.is_some()}));
        if page.len() == 100 {
            break;
        }
    }
    Ok(json!({"references":page}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        discovery::{DEFAULT, Location, sources},
        proof::Proof,
        queue::Queue,
    };
    use redb::{Database, backends::InMemoryBackend};

    fn db() -> Database {
        Database::builder()
            .create_with_backend(InMemoryBackend::new())
            .unwrap()
    }

    fn location(name: &str) -> Location {
        Location {
            did: "did:web:example.org".into(),
            collection: format!("cafe.conrad.pkg.{name}"),
            rkey: "3jui7kd2z2y2e".into(),
        }
    }

    fn observation(seq: u64, cid: &str, value: Value) -> Observation {
        Observation {
            pds: "https://example.org".into(),
            fetched_at: seq,
            proof: Some(Proof {
                rev: format!("{seq:013}"),
                commit: seq.to_string(),
                key: "test".into(),
                car: vec![],
            }),
            record: (!value.is_null()).then(|| json!({"cid":cid,"value":value})),
        }
    }

    fn publish(q: &Queue, seq: u64, name: &str, cid: &str, mut value: Value) -> Result<()> {
        let loc = location(name);
        if !value.is_null() {
            value["$type"] = json!(loc.collection);
        }
        q.discover(&sources(DEFAULT)?[0], seq, loc, seq)?;
        q.finish(
            q.claim(seq)?.unwrap(),
            Ok(observation(seq, cid, value)),
            seq,
        )
    }

    #[test]
    fn strong_links_follow_exact_verified_history_in_either_arrival_order() -> Result<()> {
        let q = Queue::new(db())?;
        let release = location("release").uri();
        let build = location("build").uri();
        let package = location("package").uri();
        let resolution = || -> Result<Value> {
            Ok(q.record(&build, None)?.unwrap()["links"][0]["resolution"].clone())
        };
        publish(
            &q,
            1,
            "build",
            "b1",
            json!({"release":{"uri":release,"cid":"r1"}}),
        )?;
        assert_eq!(resolution()?, "unresolved");
        publish(
            &q,
            2,
            "release",
            "r1",
            json!({"package":package,"dependencies":[{"package":"pkg:cargo/a"}]}),
        )?;
        assert_eq!(resolution()?, "current");
        assert_eq!(
            q.references(&release, "r1", "")?["references"][0]["uri"],
            build
        );
        assert_eq!(
            q.record(&release, None)?.unwrap()["links"][0]["resolution"],
            "unresolved"
        );
        publish(&q, 3, "package", "p1", json!({}))?;
        assert_eq!(
            q.record(&release, None)?.unwrap()["links"][0]["resolution"],
            "current"
        );
        assert!(q.record(&package, Some("r1"))?.is_none());
        publish(&q, 4, "release", "r2", json!({"package":package}))?;
        assert_eq!(resolution()?, "historical");
        assert_eq!(q.record(&release, Some("r1"))?.unwrap()["current"], false);
        assert_eq!(
            q.references("pkg:cargo/a", "", "")?["references"],
            json!([])
        );
        assert_eq!(q.references(&release, "r2", "")?["references"], json!([]));
        publish(&q, 5, "release", "", Value::Null)?;
        assert_eq!(resolution()?, "historical");
        assert_eq!(q.references(&package, "", "")?["references"], json!([]));
        publish(&q, 6, "build", "", Value::Null)?;
        assert_eq!(q.references(&release, "r1", "")?["references"], json!([]));
        assert_eq!(q.references(&release, "", "")?["references"], json!([]));
        Ok(())
    }

    #[test]
    fn criteria_and_subjects_are_distinct_from_authority() -> Result<()> {
        let q = Queue::new(db())?;
        let criterion = location("criterion").uri();
        let auditor = "did:web:auditor.org";
        let reference = json!({"uri":criterion,"cid":"c1"});
        publish(&q, 1, "criterion", "c1", json!({}))?;
        publish(
            &q,
            2,
            "trust",
            "t1",
            json!({"subject":auditor,"criteria":[reference]}),
        )?;
        publish(
            &q,
            3,
            "audit",
            "a1",
            json!({"criteria":[reference,reference],"subject":{
                "$type":"cafe.conrad.pkg.audit#delta","from":{"purl":"pkg:cargo/a@1"},"to":{"purl":"pkg:cargo/a@2"}
            }}),
        )?;
        let audit = location("audit").uri();
        let trust = location("trust").uri();
        let page = q.references(&criterion, "c1", "")?;
        assert_eq!(page["references"].as_array().unwrap().len(), 2);
        assert_eq!(
            q.references(&criterion, "c1", &audit)?["references"][0]["uri"],
            trust
        );
        assert_eq!(
            q.references(auditor, "", "")?["references"][0]["uri"],
            trust
        );
        for purl in ["pkg:cargo/a@1", "pkg:cargo/a@2"] {
            assert_eq!(q.references(purl, "", "")?["references"][0]["uri"], audit);
        }
        publish(&q, 4, "criterion", "c2", json!({}))?;
        assert_eq!(
            q.record(&trust, None)?.unwrap()["links"][0]["resolution"],
            "historical"
        );
        publish(&q, 5, "build", "b1", json!({"release":reference}))?;
        assert_eq!(
            q.record(&location("build").uri(), None)?.unwrap()["links"][0]["resolution"],
            "wrongCollection"
        );
        Ok(())
    }

    #[test]
    fn edited_audit_replaces_subject_without_losing_the_pinned_version() -> Result<()> {
        let q = Queue::new(db())?;
        let audit = location("audit").uri();
        let full = "pkg:cargo/foo@1.0.0";
        let violation = "pkg:cargo/foo";
        publish(
            &q,
            1,
            "audit",
            "a1",
            json!({"subject":{"$type":"cafe.conrad.pkg.audit#full","package":{"purl":full}}}),
        )?;
        assert_eq!(q.references(full, "", "")?["references"][0]["uri"], audit);
        publish(
            &q,
            2,
            "audit",
            "a2",
            json!({"subject":{"$type":"cafe.conrad.pkg.audit#violation","package":violation,"requirement":"<1"}}),
        )?;
        assert_eq!(q.references(full, "", "")?["references"], json!([]));
        assert_eq!(
            q.references(violation, "", "")?["references"][0]["cid"],
            "a2"
        );
        assert_eq!(
            q.record(&audit, Some("a1"))?.unwrap()["links"][0]["target"],
            full
        );
        Ok(())
    }

    #[test]
    fn startup_indexes_verified_versions_and_only_current_backlinks() -> Result<()> {
        let database = db();
        let tx = database.begin_write()?;
        let source = location("trust").uri();
        for seq in 1..=3 {
            let mut row = observation(
                seq,
                &seq.to_string(),
                json!({"$type":"cafe.conrad.pkg.trust","subject":format!("did:web:{seq}.org")}),
            );
            if seq == 1 {
                row.proof = None;
            }
            tx.open_table(HISTORY)?.insert(
                (source.as_str(), seq),
                serde_json::to_string(&row)?.as_str(),
            )?;
        }
        tx.open_table(CURRENT)?.insert(source.as_str(), 3)?;
        tx.commit()?;
        let q = Queue::new(database)?;
        assert!(q.record(&source, Some("1"))?.is_none());
        assert!(q.record(&source, Some("2"))?.is_some());
        assert_eq!(
            q.references("did:web:2.org", "", "")?["references"],
            json!([])
        );
        assert_eq!(
            q.references("did:web:3.org", "", "")?["references"][0]["uri"],
            source
        );
        Ok(())
    }
}
