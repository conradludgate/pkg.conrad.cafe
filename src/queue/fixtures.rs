use super::Observation;
use crate::{
    discovery::{DEFAULT, Location, sources},
    proof::Proof,
    queue::Queue,
};
use anyhow::Result;
use redb::{Database, backends::InMemoryBackend};
use serde_json::{Value, json};

pub fn db() -> Database {
    Database::builder()
        .create_with_backend(InMemoryBackend::new())
        .unwrap()
}

pub fn location(name: &str) -> Location {
    Location {
        did: "did:web:example.org".into(),
        collection: format!("cafe.conrad.pkg.{name}"),
        rkey: "3jui7kd2z2y2e".into(),
    }
}

pub fn observation(seq: u64, cid: &str, value: Value) -> Observation {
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

pub fn publish(q: &Queue, seq: u64, name: &str, cid: &str, value: Value) -> Result<()> {
    publish_at(q, seq, location(name), cid, value)
}
pub fn publish_at(q: &Queue, seq: u64, loc: Location, cid: &str, mut value: Value) -> Result<()> {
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
