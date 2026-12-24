use std::{sync::Arc, time::Duration};

use anyhow::{Result, bail, ensure};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio_tungstenite::{
    connect_async,
    tungstenite::{Message, client::IntoClientRequest},
};
use url::Url;

use crate::{now, queue::Queue};

pub const DEFAULT: &str =
    "wss://jetstream.us-east.bsky.network/xrpc/network.bsky.jetstream.subscribeEvents";
const COLLECTIONS: [&str; 6] = ["package", "release", "build", "criterion", "audit", "trust"];

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Location {
    pub did: String,
    pub collection: String,
    pub rkey: String,
}

impl Location {
    pub fn uri(&self) -> String {
        format!("at://{}/{}/{}", self.did, self.collection, self.rkey)
    }

    fn valid(&self) -> bool {
        self.collection
            .strip_prefix("cafe.conrad.pkg.")
            .is_some_and(|name| COLLECTIONS.contains(&name))
            && crate::pds::valid_did(&self.did)
            && (1..=512).contains(&self.rkey.len())
            && !matches!(self.rkey.as_str(), "." | "..")
            && self
                .rkey
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".-_:~".contains(&b))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Api {
    Xrpc,
    Legacy,
}

#[derive(Clone)]
pub struct Source {
    pub url: Url,
    pub api: Api,
}

pub fn sources(config: &str) -> Result<Vec<Source>> {
    let mut sources = Vec::new();
    for endpoint in config.split(',') {
        let url = Url::parse(endpoint.trim())?;
        ensure!(
            url.scheme() == "wss"
                && url.username().is_empty()
                && url.password().is_none()
                && url.query().is_none()
                && url.fragment().is_none(),
            "expected a wss endpoint without credentials, query or fragment"
        );
        let api = match url.path() {
            "/xrpc/network.bsky.jetstream.subscribeEvents" => Api::Xrpc,
            "/subscribe" => Api::Legacy,
            _ => bail!("expected /subscribe or /xrpc/network.bsky.jetstream.subscribeEvents"),
        };
        ensure!(
            !sources.iter().any(|s: &Source| s.url == url),
            "duplicate Jetstream source {url}"
        );
        sources.push(Source { url, api });
    }
    Ok(sources)
}

impl Api {
    pub fn parse(self, text: &str) -> Result<Option<(u64, Location)>> {
        let mut frame: Value = serde_json::from_str(text)?;
        let (cursor, location) = match self {
            Self::Xrpc => {
                if frame["$type"] == "error" {
                    bail!("Jetstream error: {}", frame["error"]);
                }
                if frame["$type"] != "message"
                    || frame["payload"]["$type"] != "network.bsky.jetstream.subscribeEvents#commit"
                {
                    return Ok(None);
                }
                let event = &mut frame["payload"];
                (event["seq"].take(), serde_json::from_value(event.take())?)
            }
            Self::Legacy => {
                if frame["kind"] != "commit" {
                    return Ok(None);
                }
                let location = Location {
                    did: serde_json::from_value(frame["did"].take())?,
                    collection: serde_json::from_value(frame["commit"]["collection"].take())?,
                    rkey: serde_json::from_value(frame["commit"]["rkey"].take())?,
                };
                (frame["time_us"].take(), location)
            }
        };
        Ok(location
            .valid()
            .then_some((serde_json::from_value(cursor)?, location)))
    }
}

impl Source {
    fn subscription(&self, cursor: Option<u64>) -> Result<hyper::Request<()>> {
        let mut url = self.url.clone();
        let filter = match self.api {
            Api::Xrpc => {
                url.query_pairs_mut().append_pair("kinds", "commit");
                "collections"
            }
            Api::Legacy => "wantedCollections",
        };
        for name in COLLECTIONS {
            url.query_pairs_mut()
                .append_pair(filter, &format!("cafe.conrad.pkg.{name}"));
        }
        if let Some(cursor) = cursor {
            // Include every record at the last microsecond even on servers
            // which begin replay strictly after the requested timestamp.
            let cursor = match self.api {
                Api::Legacy => cursor.saturating_sub(1),
                Api::Xrpc => cursor,
            };
            url.query_pairs_mut()
                .append_pair("cursor", &cursor.to_string());
        }
        let mut request = url.as_str().into_client_request()?;
        if self.api == Api::Xrpc {
            request
                .headers_mut()
                .insert("Sec-WebSocket-Protocol", "xrpc.v1.json".parse()?);
        }
        Ok(request)
    }

    async fn session(&self, queue: &Arc<Queue>) -> Result<()> {
        let source = self.url.clone();
        let cursor = queue.run(move |q| q.cursor(source.as_str())).await?;
        let request = self.subscription(cursor)?;
        let (mut stream, _) =
            tokio::time::timeout(Duration::from_secs(20), connect_async(request)).await??;
        eprintln!("Connected to {}", self.url);
        while let Some(message) = stream.next().await {
            match message? {
                Message::Text(text) => {
                    if let Some((cursor, location)) = self.api.parse(&text)? {
                        let source = self.clone();
                        queue
                            .run(move |q| q.discover(&source, cursor, location, now()))
                            .await?;
                    }
                }
                Message::Close(_) => break,
                Message::Binary(_) => bail!("expected Jetstream JSON"),
                _ => {}
            }
        }
        bail!("Jetstream closed")
    }

    pub async fn listen(self, queue: Arc<Queue>) -> Result<()> {
        let mut delay = 1;
        loop {
            let start = tokio::time::Instant::now();
            if let Err(error) = self.session(&queue).await {
                eprintln!("discovery {}: {error:#}", self.url);
            }
            if start.elapsed().as_secs() >= 60 {
                delay = 1;
            }
            tokio::time::sleep(Duration::from_secs(delay)).await;
            delay = (delay * 2).min(60);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn subscribe_from_last_sequence() -> Result<()> {
        let req = sources(DEFAULT)?[0].subscription(Some(123))?;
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
        let hint = Api::Xrpc.parse(&event.to_string())?.unwrap();
        assert!(!serde_json::to_string(&hint)?.contains("untrusted"));
        event["payload"]["operation"] = json!("delete");
        assert_eq!(Api::Xrpc.parse(&event.to_string())?, Some(hint));
        event["payload"]["rkey"] = json!("../other");
        assert!(Api::Xrpc.parse(&event.to_string())?.is_none());
        Ok(())
    }

    #[test]
    fn configure_both_protocols() -> Result<()> {
        let config = format!("{DEFAULT}, wss://example.org/subscribe");
        let streams = sources(&config)?;
        assert_eq!(streams[0].api, Api::Xrpc);
        assert_eq!(streams[1].api, Api::Legacy);
        let request = streams[1].subscription(Some(1725911162329308))?;
        let query = request.uri().query().unwrap();
        assert_eq!(query.matches("wantedCollections=").count(), 6);
        assert!(query.ends_with("&cursor=1725911162329307"));
        assert!(!query.contains("kinds"));
        assert!(!request.headers().contains_key("sec-websocket-protocol"));
        for invalid in [
            "",
            "ws://example.org/subscribe",
            "wss://example.org/unknown",
            "wss://example.org/subscribe?cursor=1",
            "wss://token@example.org/subscribe",
            "wss://example.org/subscribe,wss://EXAMPLE.org/subscribe",
        ] {
            assert!(sources(invalid).is_err());
        }
        Ok(())
    }

    #[test]
    fn legacy_filters_and_extracts_commit_locations() -> Result<()> {
        let mut event = json!({"did":"did:web:example.org","time_us":1725911162329308_u64,"kind":"commit",
            "commit":{"operation":"delete","collection":"cafe.conrad.pkg.release","rkey":"foo"}});
        let (time, location) = Api::Legacy.parse(&event.to_string())?.unwrap();
        assert_eq!(time, 1725911162329308);
        assert_eq!(
            location.uri(),
            "at://did:web:example.org/cafe.conrad.pkg.release/foo"
        );
        event["commit"]["collection"] = json!("app.bsky.feed.post");
        assert!(Api::Legacy.parse(&event.to_string())?.is_none());
        assert!(Api::Legacy.parse(r#"{"kind":"identity"}"#)?.is_none());
        Ok(())
    }
}
