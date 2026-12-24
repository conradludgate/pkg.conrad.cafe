//! One pending refresh per AT URI. Schedule entries are wakeup times for both
//! delayed jobs and running jobs whose worker may have disappeared.
use anyhow::{Context, Result};
use redb::{Database, ReadableDatabase, ReadableTable, ReadableTableMetadata, TableDefinition};
use serde::{Deserialize, Serialize};
use serde_json::{Value, from_str, to_string};

use crate::discovery::Hint;

const CURSOR: TableDefinition<&str, u64> = TableDefinition::new("cursor");
const JOBS: TableDefinition<&str, &str> = TableDefinition::new("jobs");
const DUE: TableDefinition<(u64, &str), ()> = TableDefinition::new("due");
const CURRENT: TableDefinition<&str, u64> = TableDefinition::new("current");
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
    // None means an explicit RecordNotFound from the resolved PDS.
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
        tx.open_table(CURSOR)?;
        tx.open_table(JOBS)?;
        tx.open_table(DUE)?;
        tx.open_table(CURRENT)?;
        tx.open_table(HISTORY)?;
        tx.commit()?;
        Ok(Self(db))
    }

    pub fn cursor(&self) -> Result<Option<u64>> {
        let tx = self.0.begin_read()?;
        Ok(tx.open_table(CURSOR)?.get("jetstream")?.map(|v| v.value()))
    }

    pub fn discover(&self, hint: Hint, now: u64) -> Result<()> {
        let tx = self.0.begin_write()?;
        {
            let mut cursor = tx.open_table(CURSOR)?;
            if cursor
                .get("jetstream")?
                .is_some_and(|last| last.value() >= hint.seq)
            {
                return Ok(());
            }
            let uri = hint.uri();
            let mut jobs = tx.open_table(JOBS)?;
            let mut due = tx.open_table(DUE)?;
            if let Some(old) = jobs.get(uri.as_str())? {
                let previous: Job = from_str(old.value())?;
                due.remove((previous.due, uri.as_str()))?;
            }
            cursor.insert("jetstream", hint.seq)?;
            let job = Job {
                hint,
                state: State::Pending,
                attempts: 0,
                due: now,
                error: None,
            };
            jobs.insert(uri.as_str(), to_string(&job)?.as_str())?;
            due.insert((now, uri.as_str()), ())?;
        }
        tx.commit()?;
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
        let uri = job.hint.uri();
        let uri = uri.as_str();
        let tx = self.0.begin_write()?;
        {
            let mut jobs = tx.open_table(JOBS)?;
            // Compare the whole lease, including the discovery sequence. An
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
            match result {
                Ok(observation) => {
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

    pub fn record(&self, uri: &str) -> Result<Option<Value>> {
        let tx = self.0.begin_read()?;
        let Some(seq) = tx.open_table(CURRENT)?.get(uri)? else {
            return Ok(None);
        };
        let history = tx.open_table(HISTORY)?;
        let row: Observation = from_str(
            history
                .get((uri, seq.value()))?
                .context("missing observation")?
                .value(),
        )?;
        let pending = tx.open_table(JOBS)?.get(uri)?.is_some();
        Ok(Some(
            serde_json::json!({"uri":uri,"seq":seq.value(),"observation":row,"refreshOutstanding":pending,"verified":false}),
        ))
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

    fn hint(seq: u64) -> Hint {
        Hint {
            seq,
            did: "did:web:example.org".into(),
            collection: "cafe.conrad.pkg.package".into(),
            rkey: "foo".into(),
        }
    }

    fn success(record: Option<Value>) -> Result<Observation> {
        Ok(Observation {
            pds: "https://pds.example.org".into(),
            fetched_at: 42,
            record,
        })
    }

    #[test]
    fn replay_and_superseded_worker_cannot_replace_newer_result() -> Result<()> {
        let q = queue();
        let uri = hint(1).uri();
        q.discover(hint(1), 0)?;
        let old = q.claim(0)?.unwrap();
        q.discover(hint(2), 1)?;
        q.discover(hint(3), 2)?;
        let latest = q.claim(2)?.unwrap();
        assert_eq!(latest.hint.seq, 3);
        q.finish(latest, success(Some(json!({"cid":"new"}))), 3)?;
        q.finish(old, success(None), 4)?;
        q.discover(hint(3), 5)?;
        q.discover(hint(1), 5)?;
        assert!(q.claim(100)?.is_none());
        assert_eq!(q.jobs("")?["total"], 0);
        assert_eq!(
            q.record(&uri)?.unwrap()["observation"]["record"]["cid"],
            "new"
        );
        Ok(())
    }

    #[test]
    fn restart_recovers_cursor_and_expired_lease() -> Result<()> {
        let path = std::env::temp_dir().join(format!("appview-{}.redb", std::process::id()));
        std::fs::File::create_new(&path)?;
        let q = Queue::new(Database::create(&path)?)?;
        q.discover(hint(1), 0)?;
        let old = q.claim(0)?.unwrap();
        drop(q);
        let q = Queue::new(Database::open(&path)?)?;
        assert_eq!(q.cursor()?, Some(1));
        assert!(q.claim(LEASE - 1)?.is_none());
        let new = q.claim(LEASE)?.unwrap();
        assert_eq!(new.attempts, 2);
        q.finish(old, success(None), LEASE + 1)?;
        assert!(q.record(&hint(1).uri())?.is_none());
        q.finish(new, success(None), LEASE + 2)?;
        assert_eq!(q.records("")?["total"], 1);
        drop(q);
        std::fs::remove_file(path)?;
        Ok(())
    }

    #[test]
    fn failures_keep_prior_observation_until_confirmed_deletion() -> Result<()> {
        let q = queue();
        let uri = hint(1).uri();
        q.discover(hint(1), 0)?;
        q.finish(q.claim(0)?.unwrap(), success(Some(json!({"cid":"a"}))), 1)?;
        q.discover(hint(2), 2)?;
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
        let row = q.record(&uri)?.unwrap();
        assert_eq!(row["refreshOutstanding"], true);
        assert_eq!(row["seq"], 1);
        assert!(q.retry(&uri, 101)?);
        q.finish(q.claim(101)?.unwrap(), success(None), 102)?;
        let row = q.record(&uri)?.unwrap();
        assert!(row["observation"]["record"].is_null());
        assert_eq!(row["seq"], 2);
        assert_eq!(row["refreshOutstanding"], false);
        assert_eq!(q.0.begin_read()?.open_table(HISTORY)?.len()?, 2);
        Ok(())
    }
}
