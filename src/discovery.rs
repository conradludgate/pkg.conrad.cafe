use std::{sync::Arc, time::Duration};

use anyhow::{Result, bail};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio_tungstenite::{
    connect_async,
    tungstenite::{Message, client::IntoClientRequest},
};
use url::Url;

use crate::{now, queue::Queue};

const STREAM: &str =
    "wss://jetstream.us-east.bsky.network/xrpc/network.bsky.jetstream.subscribeEvents";
const COLLECTIONS: [&str; 6] = ["package", "release", "build", "criterion", "audit", "trust"];

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Hint {
    pub seq: u64,
    pub did: String,
    pub collection: String,
    pub rkey: String,
}

impl Hint {
    pub fn uri(&self) -> String {
        format!("at://{}/{}/{}", self.did, self.collection, self.rkey)
    }
}

pub(crate) fn parse(text: &str) -> Result<Option<Hint>> {
    let mut frame: Value = serde_json::from_str(text)?;
    if frame["$type"] == "error" {
        bail!("Jetstream error: {}", frame["error"]);
    }
    if frame["$type"] != "message" {
        return Ok(None);
    }
    let event = &mut frame["payload"];
    if event["$type"] != "network.bsky.jetstream.subscribeEvents#commit" {
        return Ok(None);
    }
    let hint: Hint = serde_json::from_value(event.take())?;
    if !hint
        .collection
        .strip_prefix("cafe.conrad.pkg.")
        .is_some_and(|name| COLLECTIONS.contains(&name))
        || !crate::pds::valid_did(&hint.did)
        || !(1..=512).contains(&hint.rkey.len())
        || matches!(hint.rkey.as_str(), "." | "..")
        || !hint
            .rkey
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-_:~".contains(&b))
    {
        return Ok(None);
    }
    Ok(Some(hint))
}

fn subscription(cursor: Option<u64>) -> Result<hyper::Request<()>> {
    let mut url = Url::parse(STREAM)?;
    url.query_pairs_mut().append_pair("kinds", "commit");
    for name in COLLECTIONS {
        url.query_pairs_mut()
            .append_pair("collections", &format!("cafe.conrad.pkg.{name}"));
    }
    if let Some(seq) = cursor {
        url.query_pairs_mut()
            .append_pair("cursor", &seq.to_string());
    }
    let mut request = url.as_str().into_client_request()?;
    request
        .headers_mut()
        .insert("Sec-WebSocket-Protocol", "xrpc.v1.json".parse()?);
    Ok(request)
}

async fn session(queue: &Arc<Queue>) -> Result<()> {
    let request = subscription(queue.run(Queue::cursor).await?)?;
    let (mut stream, _) =
        tokio::time::timeout(Duration::from_secs(20), connect_async(request)).await??;
    eprintln!("Connected to Jetstream");
    while let Some(message) = stream.next().await {
        match message? {
            Message::Text(text) => {
                if let Some(hint) = parse(&text)? {
                    queue.run(move |q| q.discover(hint, now())).await?;
                }
            }
            Message::Close(_) => break,
            Message::Binary(_) => bail!("expected Jetstream JSON"),
            _ => {}
        }
    }
    bail!("Jetstream closed")
}

pub async fn listen(queue: Arc<Queue>) -> Result<()> {
    let mut delay = 1;
    loop {
        let start = tokio::time::Instant::now();
        if let Err(error) = session(&queue).await {
            eprintln!("discovery: {error:#}");
        }
        if start.elapsed().as_secs() >= 60 {
            delay = 1;
        }
        tokio::time::sleep(Duration::from_secs(delay)).await;
        delay = (delay * 2).min(60);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn subscribe_from_last_sequence() -> Result<()> {
        let req = subscription(Some(123))?;
        let query = req.uri().query().unwrap();
        assert_eq!(req.headers()["sec-websocket-protocol"], "xrpc.v1.json");
        assert_eq!(query.matches("collections=").count(), 6);
        assert!(query.ends_with("&cursor=123"));
        Ok(())
    }

    #[test]
    fn only_location_and_sequence_survive_discovery() -> Result<()> {
        let mut event = json!({"$type":"message","payload":{
            "$type":"network.bsky.jetstream.subscribeEvents#commit","operation":"update","seq":123,
            "did":"did:plc:7e6kocyzb77xkncplrkoojej","rkey":"foo","collection":"cafe.conrad.pkg.package",
            "record":{"name":"untrusted"},"cid":"untrusted"}});
        let hint = parse(&event.to_string())?.unwrap();
        assert!(!serde_json::to_string(&hint)?.contains("untrusted"));
        event["payload"]["operation"] = json!("delete");
        assert_eq!(parse(&event.to_string())?, Some(hint));
        event["payload"]["rkey"] = json!("../other");
        assert!(parse(&event.to_string())?.is_none());
        Ok(())
    }
}
