//! Direct criterion grants for a pinned audit in one database snapshot.
//! Scope, applicability and feed freshness remain client policy.
use std::collections::BTreeSet;

use anyhow::{Context, Result};
use atproto_record::aturi::ATURI;
use redb::ReadableDatabase;
use serde::{Deserialize, Serialize};
use serde_json::{Value, from_str, json};

use super::{CURRENT, HISTORY, JOBS, Observation, Queue, links};

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Pin {
    pub uri: String,
    pub cid: String,
}

#[derive(Serialize)]
#[serde(tag = "status", rename_all = "camelCase")]
pub(super) enum Status {
    HistoricalAudit,
    AuditPending,
    InvalidCriterion,
    UnresolvedCriterion,
    NoDirectGrant,
    GrantPending,
    Matched { grant: Pin },
}

#[derive(Serialize)]
struct Finding {
    #[serde(flatten)]
    criterion: Pin,
    #[serde(flatten)]
    status: Status,
}

impl Queue {
    pub fn trust(&self, roots: &BTreeSet<String>, uri: &str, cid: &str) -> Result<Option<Value>> {
        let tx = self.0.begin_read()?;
        let Some(seq) = links::version(&tx, uri, cid)? else {
            return Ok(None);
        };
        let audit = uri.parse::<ATURI>()?;
        if audit.collection != "cafe.conrad.pkg.audit" {
            return Ok(None);
        }
        let auditor = audit.authority;
        let row: Observation = from_str(
            tx.open_table(HISTORY)?
                .get((uri, seq))?
                .context("missing audit")?
                .value(),
        )?;
        let record = row.record.context("missing audit record")?;
        let current = tx
            .open_table(CURRENT)?
            .get(uri)?
            .is_some_and(|v| v.value() == seq);
        let jobs = tx.open_table(JOBS)?;
        let pending = jobs.get(uri)?.is_some();

        let pins: BTreeSet<Pin> = BTreeSet::deserialize(&record["value"]["criteria"])?;
        let mut criteria = Vec::new();
        for pin in pins {
            let status = if !current {
                Status::HistoricalAudit
            } else if pending {
                Status::AuditPending
            } else if !pin
                .uri
                .parse::<ATURI>()
                .is_ok_and(|at| at.collection == "cafe.conrad.pkg.criterion")
            {
                Status::InvalidCriterion
            } else if links::version(&tx, &pin.uri, &pin.cid)?.is_none() {
                Status::UnresolvedCriterion
            } else {
                Status::NoDirectGrant
            };
            criteria.push(Finding {
                criterion: pin,
                status,
            });
        }

        match_grants(&tx, roots, &auditor, &mut criteria)?;
        Ok(Some(
            json!({"audit":{"uri":uri,"cid":cid},"auditor":auditor,
            "current":current,"refreshOutstanding":pending,"roots":roots,"criteria":criteria}),
        ))
    }
}

impl Finding {
    fn needs_grant(&self) -> bool {
        matches!(self.status, Status::NoDirectGrant | Status::GrantPending)
    }
}

pub(super) fn direct_grant(
    tx: &redb::ReadTransaction,
    roots: &BTreeSet<String>,
    auditor: &str,
    criterion: &Pin,
) -> Result<Status> {
    let mut finding = Finding {
        criterion: criterion.clone(),
        status: Status::NoDirectGrant,
    };
    match_grants(tx, roots, auditor, std::slice::from_mut(&mut finding))?;
    Ok(finding.status)
}

fn match_grants(
    tx: &redb::ReadTransaction,
    roots: &BTreeSet<String>,
    auditor: &str,
    criteria: &mut [Finding],
) -> Result<()> {
    let jobs = tx.open_table(JOBS)?;
    // Intersect two backlinks from the same current trust record. Its
    // subject must be the auditor and its criteria must pin the exact CID.
    let incoming = tx.open_table(links::INCOMING)?;
    for root in roots {
        if !criteria.iter().any(Finding::needs_grant) {
            break;
        }
        let prefix = format!("at://{root}/cafe.conrad.pkg.trust/");
        for entry in incoming.range((auditor, "", prefix.as_str())..)? {
            let (key, source) = entry?;
            let (subject, filter, source_uri) = key.value();
            if subject != auditor || !filter.is_empty() || !source_uri.starts_with(&prefix) {
                break;
            }
            let (_, source_cid) = source.value();
            let pending = jobs.get(source_uri)?.is_some();
            for item in criteria.iter_mut().filter(|f| f.needs_grant()) {
                let pin = &item.criterion;
                if incoming
                    .get((pin.uri.as_str(), pin.cid.as_str(), source_uri))?
                    .is_none()
                {
                    continue;
                }
                item.status = if pending {
                    Status::GrantPending
                } else {
                    Status::Matched {
                        grant: Pin {
                            uri: source_uri.into(),
                            cid: source_cid.into(),
                        },
                    }
                };
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        discovery::{DEFAULT, Location, sources},
        queue::fixtures::*,
    };

    const ALICE: &str = "did:web:alice.org";
    const BOB: &str = "did:web:bob.org";
    const CAROL: &str = "did:web:carol.org";
    const AUDITOR: &str = "did:web:example.org";

    fn grant(root: &str) -> Location {
        Location {
            did: root.into(),
            ..location("trust")
        }
    }

    fn pin(cid: &str) -> Value {
        json!({"uri":location("criterion").uri(),"cid":cid})
    }

    fn report(q: &Queue, roots: &[&str]) -> Result<Value> {
        let roots = roots.iter().map(|s| s.to_string()).collect();
        Ok(q.trust(&roots, &location("audit").uri(), "a")?.unwrap()["criteria"].clone())
    }

    #[test]
    fn requires_direct_grant_for_exact_criterion_and_auditor() -> Result<()> {
        let q = Queue::new(db())?;
        publish(
            &q,
            1,
            "audit",
            "a",
            json!({"criteria":[pin("c1"),pin("c1"),pin("c2")]}),
        )?;
        publish_at(
            &q,
            2,
            grant(ALICE),
            "g1",
            json!({"subject":BOB,"criteria":[pin("c1")]}),
        )?;
        publish_at(
            &q,
            3,
            grant(BOB),
            "g2",
            json!({"subject":AUDITOR,"criteria":[pin("c1")]}),
        )?;
        assert_eq!(report(&q, &[BOB])?[0]["status"], "unresolvedCriterion");
        publish(&q, 4, "criterion", "c1", json!({}))?;
        publish(&q, 5, "criterion", "c2", json!({}))?;
        assert_eq!(report(&q, &[ALICE])?[0]["status"], "noDirectGrant");
        let result = report(&q, &[ALICE, BOB])?;
        assert_eq!(result.as_array().unwrap().len(), 2);
        assert_eq!(result[0]["status"], "matched");
        assert_eq!(
            result[0]["grant"],
            json!({"uri":grant(BOB).uri(),"cid":"g2"})
        );
        assert_eq!(result[1]["status"], "noDirectGrant");
        let different = Location {
            did: CAROL.into(),
            ..location("criterion")
        };
        publish_at(&q, 6, different, "c1", json!({}))?;
        publish_at(
            &q,
            7,
            grant(BOB),
            "g3",
            json!({"subject":AUDITOR,"criteria":[{"uri":format!("at://{CAROL}/cafe.conrad.pkg.criterion/3jui7kd2z2y2e"),"cid":"c1"}]}),
        )?;
        assert_eq!(report(&q, &[BOB])?[0]["status"], "noDirectGrant");
        Ok(())
    }

    #[test]
    fn pending_and_removed_grants_cannot_supply_a_match() -> Result<()> {
        let q = Queue::new(db())?;
        publish(&q, 1, "criterion", "c", json!({}))?;
        publish(
            &q,
            2,
            "audit",
            "a",
            json!({"subject":{"$type":"cafe.conrad.pkg.audit#violation","package":"pkg:cargo/a"},"criteria":[pin("c")]}),
        )?;
        let trust = json!({"subject":AUDITOR,"criteria":[pin("c")]});
        publish_at(&q, 3, grant(ALICE), "g1", trust.clone())?;
        publish_at(&q, 4, grant(BOB), "g2", trust)?;
        let src = &sources(DEFAULT)?[0];
        q.discover(src, 5, grant(ALICE), 5)?;
        assert_eq!(report(&q, &[ALICE])?[0]["status"], "grantPending");
        assert_eq!(report(&q, &[ALICE, BOB])?[0]["grant"]["cid"], "g2");
        q.finish(q.claim(5)?.unwrap(), Ok(observation(5, "", Value::Null)), 5)?;
        assert_eq!(report(&q, &[ALICE])?[0]["status"], "noDirectGrant");
        assert_eq!(report(&q, &[ALICE, BOB])?[0]["status"], "matched");
        q.discover(src, 6, location("audit"), 6)?;
        assert_eq!(report(&q, &[BOB])?[0]["status"], "auditPending");
        q.finish(q.claim(6)?.unwrap(), Ok(observation(6, "", Value::Null)), 6)?;
        assert_eq!(report(&q, &[BOB])?[0]["status"], "historicalAudit");
        Ok(())
    }
}
