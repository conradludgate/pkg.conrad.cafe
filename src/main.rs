mod discovery;
mod http;
mod pds;
mod proof;
mod queue;
mod validation;

use anyhow::{Context, Result};
use queue::Queue;
use std::{
    sync::Arc,
    time::{Duration, SystemTime},
};
use tokio::{
    task::JoinSet,
    time::{sleep, timeout},
};

fn now() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

async fn worker(queue: Arc<Queue>) -> Result<()> {
    loop {
        let Some(job) = queue.run(|q| q.claim(now())).await? else {
            sleep(Duration::from_millis(250)).await;
            continue;
        };
        let result = timeout(Duration::from_secs(20), pds::fetch(&job.hint.location))
            .await
            .context("refresh timed out")
            .and_then(|r| r);
        queue.run(move |q| q.finish(job, result, now())).await?;
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let config = match std::env::var("PKG_JETSTREAM_URLS") {
        Ok(value) => value,
        Err(std::env::VarError::NotPresent) => discovery::DEFAULT.to_owned(),
        Err(err) => return Err(err.into()),
    };
    let sources = discovery::sources(&config).context("invalid PKG_JETSTREAM_URLS")?;
    let path = std::env::args_os()
        .nth(1)
        .unwrap_or_else(|| "appview.redb".into());
    let queue = Arc::new(Queue::new(redb::Database::create(path)?)?);
    let mut tasks = JoinSet::new();
    for source in sources.iter().cloned() {
        tasks.spawn(source.listen(queue.clone()));
    }
    tasks.spawn(http::serve(queue.clone(), sources.into()));
    for _ in 0..4 {
        tasks.spawn(worker(queue.clone()));
    }
    tokio::select! {
        result=tasks.join_next()=>result.context("no tasks")??,
        shutdown=tokio::signal::ctrl_c()=>Ok(shutdown?),
    }
}
