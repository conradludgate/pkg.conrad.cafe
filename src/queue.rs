//! One pending refresh per AT URI. Schedule entries are wakeup times for both
//! delayed jobs and running jobs whose worker may have disappeared.
mod coverage;
#[cfg(test)]
pub(crate) mod fixtures;
mod links;
mod trust;
pub(crate) use trust::Pin;

use anyhow::{Context, Result};
use redb::{
    Database, MultimapTableDefinition, ReadableDatabase, ReadableTable, ReadableTableMetadata,
    TableDefinition,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, from_str, to_string};

use crate::discovery::{Api, DEFAULT, Location, Source};

// Legacy commits can share a microsecond. Retain the URIs at the current
// timestamp to distinguish replays from other records at the same time.
const BOUNDARY: MultimapTableDefinition<&str, &str> = MultimapTableDefinition::new("boundary");

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Hint {
    pub seq: u64,
    #[serde(flatten)]
    pub location: Location,
}

const CURSOR: TableDefinition<&str, u64> = TableDefinition::new("cursor");
const JOBS: TableDefinition<&str, &str> = TableDefinition::new("jobs");
const DUE: TableDefinition<(u64, &str), ()> = TableDefinition::new("due");
const CURRENT: TableDefinition<&str, u64> = TableDefinition::new("current");
const PROOFS: TableDefinition<(&str, u64), &[u8]> = TableDefinition::new("proofs");
const HISTORY: TableDefinition<(&str, u64), &str> = TableDefinition::new("observations");

const LEASE: u64 = 60;
const MAX_ATTEMPTS: u32 = 5;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Pending,
    Running,
    Dead,
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Job {
    pub hint: Hint,
    pub state: State,
    pub attempts: u32,
    pub due: u64,
    pub error: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Observation {
    pub pds: String,
    pub fetched_at: u64,
    pub proof: Option<crate::proof::Proof>,
    pub record: Option<Value>,
}

pub struct Queue(Database);

impl Queue {
    pub async fn run<T: Send + 'static>(
        self: &std::sync::Arc<Self>,
        f: impl FnOnce(&Self) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let db = self.clone();
        tokio::task::spawn_blocking(move || f(&db)).await?
    }
    pub fn new(db: Database) -> Result<Self> {
        let tx = db.begin_write()?;
        {
            let mut cursors = tx.open_table(CURSOR)?;
            // Existing jobs and history used the original stream sequence as
            // their local ID. Continue above that high-water mark.
            let original = cursors.remove("jetstream")?.map(|v| v.value());
            if let Some(seq) = original {
                cursors.insert(DEFAULT, seq)?;
                cursors.insert("generation", seq)?;
            }
        }
        tx.open_multimap_table(BOUNDARY)?;
        tx.open_table(JOBS)?;
        tx.open_table(DUE)?;
        tx.open_table(CURRENT)?;
        tx.open_table(PROOFS)?;
        tx.open_table(HISTORY)?;
        links::init(&tx)?;
        tx.commit()?;
        Ok(Self(db))
    }

    pub fn cursor(&self, source: &str) -> Result<Option<u64>> {
        let tx = self.0.begin_read()?;
        Ok(tx.open_table(CURSOR)?.get(source)?.map(|v| v.value()))
    }

    pub fn discover(
        &self,
        source: &Source,
        cursor: u64,
        location: Location,
        now: u64,
    ) -> Result<()> {
        let tx = self.0.begin_write()?;
        {
            let key = source.url.as_str();
            let mut cursors = tx.open_table(CURSOR)?;
            let last = cursors.get(key)?.map(|v| v.value());
            if last.is_some_and(|v| v > cursor) {
                return Ok(());
            }
            match source.api {
                Api::Xrpc if last == Some(cursor) => return Ok(()),
                Api::Legacy => {
                    let mut boundary = tx.open_multimap_table(BOUNDARY)?;
                    if last != Some(cursor) {
                        boundary.remove_all(key)?;
                    }
                    if boundary.insert(key, location.uri().as_str())? {
                        return Ok(());
                    }
                }
                _ => {}
            }
            cursors.insert(key, cursor)?;
        }
        Self::enqueue(&tx, location, now)?;
        tx.commit()?;
        Ok(())
    }

    fn enqueue(tx: &redb::WriteTransaction, location: Location, now: u64) -> Result<()> {
        let uri = location.uri();
        // A local ID fences workers regardless of the source's cursor units.
        let mut counters = tx.open_table(CURSOR)?;
        let seq = counters
            .get("generation")?
            .map_or(0, |v| v.value())
            .checked_add(1)
            .context("queue sequence exhausted")?;
        counters.insert("generation", seq)?;
        let hint = Hint { seq, location };
        let mut jobs = tx.open_table(JOBS)?;
        let mut due = tx.open_table(DUE)?;
        if let Some(old) = jobs.get(uri.as_str())? {
            let previous: Job = from_str(old.value())?;
            due.remove((previous.due, uri.as_str()))?;
        }

        let job = Job {
            hint,
            state: State::Pending,
            attempts: 0,
            due: now,
            error: None,
        };
        jobs.insert(uri.as_str(), to_string(&job)?.as_str())?;
        due.insert((now, uri.as_str()), ())?;
        Ok(())
    }

    pub fn claim(&self, now: u64) -> Result<Option<Job>> {
        // Idle workers can check the schedule without starting a write transaction.
        if self
            .0
            .begin_read()?
            .open_table(DUE)?
            .first()?
            .is_none_or(|(key, _)| key.value().0 > now)
        {
            return Ok(None);
        }
        let tx = self.0.begin_write()?;
        let claimed = {
            let mut due = tx.open_table(DUE)?;
            let mut jobs = tx.open_table(JOBS)?;
            loop {
                let Some((key, _)) = due.first()? else {
                    break None;
                };
                let (time, uri) = key.value();
                if time > now {
                    break None;
                }
                let uri = uri.to_owned();
                drop(key);
                due.remove((time, uri.as_str()))?;
                let mut job: Job = from_str(
                    jobs.get(uri.as_str())?
                        .context("missing scheduled job")?
                        .value(),
                )?;
                if job.attempts == MAX_ATTEMPTS {
                    job.state = State::Dead;
                    job.error = Some("final lease expired".into());
                } else {
                    job.attempts += 1;
                    job.state = State::Running;
                    job.due = now + LEASE;
                    due.insert((job.due, uri.as_str()), ())?;
                }
                jobs.insert(uri.as_str(), to_string(&job)?.as_str())?;
                if job.state == State::Running {
                    break Some(job);
                }
            }
        };
        tx.commit()?;
        Ok(claimed)
    }

    pub fn finish(&self, mut job: Job, result: Result<Observation>, now: u64) -> Result<()> {
        let uri = job.hint.location.uri();
        let uri = uri.as_str();
        let tx = self.0.begin_write()?;
        {
            let mut jobs = tx.open_table(JOBS)?;
            // Compare the whole lease, including the local sequence. An
            // update arriving during a fetch supersedes even a successful reply.
            let Some(current) = jobs.get(uri)? else {
                return Ok(());
            };
            if from_str::<Job>(current.value())? != job
                || job.state != State::Running
                || now >= job.due
            {
                return Ok(());
            }
            drop(current);
            let mut due = tx.open_table(DUE)?;
            due.remove((job.due, uri))?;
            let mut result = result;
            let mut previous_row = None;
            if let Ok(observation) = &result
                && let Some(previous) = tx.open_table(CURRENT)?.get(uri)?
            {
                let history = tx.open_table(HISTORY)?;
                let old: Observation = from_str(
                    history
                        .get((uri, previous.value()))?
                        .context("missing observation")?
                        .value(),
                )?;
                if let Some(prior) = &old.proof
                    && !observation.proof.as_ref().is_some_and(|next| {
                        next.rev > prior.rev
                            || (next.rev == prior.rev && next.commit == prior.commit)
                    })
                {
                    result = Err(anyhow::anyhow!("older or conflicting repository snapshot"));
                }
                previous_row = Some(old);
            }
            match result {
                Ok(observation) => {
                    links::replace(&tx, uri, job.hint.seq, previous_row.as_ref(), &observation)?;
                    if let Some(proof) = &observation.proof {
                        tx.open_table(PROOFS)?
                            .insert((uri, job.hint.seq), proof.car.as_slice())?;
                    }
                    tx.open_table(HISTORY)?
                        .insert((uri, job.hint.seq), to_string(&observation)?.as_str())?;
                    tx.open_table(CURRENT)?.insert(uri, job.hint.seq)?;
                    jobs.remove(uri)?;
                }
                Err(err) => {
                    job.error = Some(err.to_string().chars().take(256).collect());
                    if job.attempts == MAX_ATTEMPTS {
                        job.state = State::Dead;
                    } else {
                        job.state = State::Pending;
                        job.due = now + (1 << (job.attempts - 1));
                        due.insert((job.due, uri), ())?;
                    }
                    jobs.insert(uri, to_string(&job)?.as_str())?;
                }
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn retry(&self, uri: &str, now: u64) -> Result<bool> {
        let tx = self.0.begin_write()?;
        {
            let mut jobs = tx.open_table(JOBS)?;
            let Some(value) = jobs.get(uri)? else {
                return Ok(false);
            };
            let mut job: Job = from_str(value.value())?;
            drop(value);
            if job.state != State::Dead {
                return Ok(false);
            }
            job.state = State::Pending;
            job.attempts = 0;
            job.due = now;
            jobs.insert(uri, to_string(&job)?.as_str())?;
            tx.open_table(DUE)?.insert((now, uri), ())?;
        }
        tx.commit()?;
        Ok(true)
    }

    pub fn jobs(&self, after: &str) -> Result<Value> {
        let tx = self.0.begin_read()?;
        let jobs = tx.open_table(JOBS)?;
        let mut page = vec![];
        for item in jobs.range(after..)? {
            let (uri, job) = item?;
            if uri.value() != after {
                page.push(
                    serde_json::json!({"uri":uri.value(),"job":from_str::<Job>(job.value())?}),
                );
            }
            if page.len() == 100 {
                break;
            }
        }
        Ok(serde_json::json!({"total":jobs.len()?,"jobs":page}))
    }

    pub fn records(&self, after: &str) -> Result<Value> {
        let tx = self.0.begin_read()?;
        let records = tx.open_table(CURRENT)?;
        let mut page = vec![];
        for item in records.range(after..)? {
            let (uri, seq) = item?;
            if uri.value() != after {
                page.push(serde_json::json!({"uri":uri.value(),"seq":seq.value()}));
            }
            if page.len() == 100 {
                break;
            }
        }
        Ok(serde_json::json!({"total":records.len()?,"records":page}))
    }

    pub fn references(&self, target: &str, cid: &str, after: &str) -> Result<Value> {
        links::incoming(&self.0.begin_read()?, target, cid, after)
    }

    pub fn record(&self, uri: &str, cid: Option<&str>) -> Result<Option<Value>> {
        let tx = self.0.begin_read()?;
        let current = tx.open_table(CURRENT)?.get(uri)?.map(|v| v.value());
        let Some(seq) = (match cid {
            Some(cid) => links::version(&tx, uri, cid)?,
            None => current,
        }) else {
            return Ok(None);
        };
        let history = tx.open_table(HISTORY)?;
        let row: Observation = from_str(
            history
                .get((uri, seq))?
                .context("missing observation")?
                .value(),
        )?;
        let pending = tx.open_table(JOBS)?.get(uri)?.is_some();
        let links = links::outgoing(&tx, &row)?;
        Ok(Some(serde_json::json!({
            "uri":uri,"seq":seq,"current":Some(seq)==current,"observation":row,
            "refreshOutstanding":pending,"verified":row.proof.is_some(),"links":links
        })))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn queue() -> Queue {
        Queue::new(
            Database::builder()
                .create_with_backend(redb::backends::InMemoryBackend::new())
                .unwrap(),
        )
        .unwrap()
    }

    fn location() -> Location {
        Location {
            did: "did:web:example.org".into(),
            collection: "cafe.conrad.pkg.package".into(),
            rkey: "foo".into(),
        }
    }

    fn source() -> Source {
        crate::discovery::sources(DEFAULT).unwrap().remove(0)
    }

    fn success(record: Option<Value>) -> Result<Observation> {
        Ok(Observation {
            pds: "https://pds.example.org".into(),
            fetched_at: 42,
            proof: None,
            record,
        })
    }

    #[test]
    fn replay_and_superseded_worker_cannot_replace_newer_result() -> Result<()> {
        let q = queue();
        let uri = location().uri();
        q.discover(&source(), 1, location(), 0)?;
        let old = q.claim(0)?.unwrap();
        q.discover(&source(), 2, location(), 1)?;
        q.discover(&source(), 3, location(), 2)?;
        let latest = q.claim(2)?.unwrap();
        assert_eq!(latest.hint.seq, 3);
        q.finish(latest, success(Some(json!({"cid":"new"}))), 3)?;
        q.finish(old, success(None), 4)?;
        q.discover(&source(), 3, location(), 5)?;
        q.discover(&source(), 1, location(), 5)?;
        assert!(q.claim(100)?.is_none());
        assert_eq!(q.jobs("")?["total"], 0);
        assert_eq!(
            q.record(&uri, None)?.unwrap()["observation"]["record"]["cid"],
            "new"
        );
        Ok(())
    }

    #[test]
    fn restart_recovers_cursor_and_expired_lease() -> Result<()> {
        let path = std::env::temp_dir().join(format!("appview-{}.redb", std::process::id()));
        std::fs::File::create_new(&path)?;
        let q = Queue::new(Database::create(&path)?)?;
        q.discover(&source(), 1, location(), 0)?;
        let old = q.claim(0)?.unwrap();
        drop(q);
        let q = Queue::new(Database::open(&path)?)?;
        assert_eq!(q.cursor(DEFAULT)?, Some(1));
        assert!(q.claim(LEASE - 1)?.is_none());
        let new = q.claim(LEASE)?.unwrap();
        assert_eq!(new.attempts, 2);
        q.finish(old, success(None), LEASE + 1)?;
        assert!(q.record(&location().uri(), None)?.is_none());
        q.finish(new, success(None), LEASE + 2)?;
        assert_eq!(q.records("")?["total"], 1);
        drop(q);
        std::fs::remove_file(path)?;
        Ok(())
    }

    #[test]
    fn failures_keep_prior_observation_until_confirmed_deletion() -> Result<()> {
        let q = queue();
        let uri = location().uri();
        q.discover(&source(), 1, location(), 0)?;
        q.finish(q.claim(0)?.unwrap(), success(Some(json!({"cid":"a"}))), 1)?;
        q.discover(&source(), 2, location(), 2)?;
        assert!(!q.retry(&uri, 2)?);
        for time in [2, 3, 5, 9, 17] {
            assert!(q.claim(time - 1)?.is_none());
            q.finish(
                q.claim(time)?.unwrap(),
                Err(anyhow::anyhow!("offline")),
                time,
            )?;
        }
        assert!(q.claim(100)?.is_none());
        assert_eq!(q.jobs("")?["jobs"][0]["job"]["state"], "dead");
        let row = q.record(&uri, None)?.unwrap();
        assert_eq!(row["refreshOutstanding"], true);
        assert_eq!(row["seq"], 1);
        assert!(q.retry(&uri, 101)?);
        q.finish(q.claim(101)?.unwrap(), success(None), 102)?;
        let row = q.record(&uri, None)?.unwrap();
        assert!(row["observation"]["record"].is_null());
        assert_eq!(row["seq"], 2);
        assert_eq!(row["refreshOutstanding"], false);
        assert_eq!(q.0.begin_read()?.open_table(HISTORY)?.len()?, 2);
        Ok(())
    }

    #[test]
    fn two_sources_cannot_clobber_each_others_cursors_or_leases() -> Result<()> {
        let q = queue();
        let legacy = crate::discovery::sources("wss://example.org/subscribe")?.remove(0);
        let time = 1725911162329308;
        q.discover(&legacy, time, location(), 0)?;
        let old = q.claim(0)?.unwrap();
        q.discover(&source(), 1, location(), 0)?;
        let current = q.claim(0)?.unwrap();
        assert_ne!(old.hint.seq, current.hint.seq);
        q.finish(old, success(None), 1)?;
        assert!(q.record(&location().uri(), None)?.is_none());
        q.finish(current, success(None), 1)?;
        q.discover(&legacy, time, location(), 2)?;
        q.discover(&source(), 1, location(), 2)?;
        assert!(q.claim(2)?.is_none());
        let mut other = location();
        other.rkey = "bar".into();
        q.discover(&legacy, time, other, 3)?;
        assert_eq!(q.claim(3)?.unwrap().hint.location.rkey, "bar");
        assert_eq!(q.cursor(DEFAULT)?, Some(1));
        assert_eq!(q.cursor(legacy.url.as_str())?, Some(time));
        Ok(())
    }

    #[test]
    fn existing_database_keeps_checkpoint_and_job_ids() -> Result<()> {
        let q = queue();
        let tx = q.0.begin_write()?;
        tx.open_table(CURSOR)?.insert("jetstream", 42)?;
        let uri = location().uri();
        let old = json!({"hint":{"seq":42,"did":"did:web:example.org","collection":"cafe.conrad.pkg.package","rkey":"foo"},"state":"pending","attempts":0,"due":1,"error":null});
        tx.open_table(JOBS)?
            .insert(uri.as_str(), old.to_string().as_str())?;
        tx.open_table(DUE)?.insert((1, uri.as_str()), ())?;
        tx.commit()?;
        let q = Queue::new(q.0)?;
        assert_eq!(q.cursor(DEFAULT)?, Some(42));
        let job = q.claim(1)?.unwrap();
        assert_eq!(job.hint.seq, 42);
        q.finish(job, success(None), 2)?;
        q.discover(&source(), 100, location(), 3)?;
        assert_eq!(q.claim(3)?.unwrap().hint.seq, 43);
        Ok(())
    }

    #[test]
    fn signed_history_rejects_rollback_and_conflicting_commits() -> Result<()> {
        let q = queue();
        let uri = location().uri();
        for (seq, rev, commit) in [
            (1, "3jui7kd2z2y2e", "a"),
            (2, "3jui7kd2z2y2d", "b"),
            (3, "3jui7kd2z2y2e", "c"),
        ] {
            q.discover(&source(), seq, location(), seq)?;
            let mut observation = success(None)?;
            observation.proof = Some(crate::proof::Proof {
                commit: commit.into(),
                rev: rev.into(),
                key: "key".into(),
                car: vec![1, 2, 3],
            });
            q.finish(q.claim(seq)?.unwrap(), Ok(observation), seq)?;
            let row = q.record(&uri, None)?.unwrap();
            assert_eq!(row["seq"], 1);
            assert_eq!(row["verified"], true);
            assert_eq!(row["refreshOutstanding"], seq != 1);
        }
        let tx = q.0.begin_read()?;
        let proofs = tx.open_table(PROOFS)?;
        assert_eq!(proofs.len()?, 1);
        assert_eq!(proofs.get((uri.as_str(), 1))?.unwrap().value(), [1, 2, 3]);
        Ok(())
    }

    #[test]
    fn existing_observations_are_unverified() -> Result<()> {
        let q = queue();
        let uri = location().uri();
        let tx = q.0.begin_write()?;
        tx.open_table(CURRENT)?.insert(uri.as_str(), 1)?;
        tx.open_table(HISTORY)?.insert(
            (uri.as_str(), 1),
            r#"{"pds":"https://example.org","fetched_at":42,"record":null}"#,
        )?;
        tx.commit()?;
        assert_eq!(q.record(&uri, None)?.unwrap()["verified"], false);
        Ok(())
    }
}
