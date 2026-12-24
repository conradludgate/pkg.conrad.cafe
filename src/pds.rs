use std::net::Ipv4Addr;

use anyhow::{Context, Result, ensure};
use reqwest::{Client, StatusCode};
use serde_json::{Value, json};
use url::{Host, Url};

use crate::{discovery::Location, now, queue::Observation};

pub fn valid_did(did: &str) -> bool {
    if let Some(key) = did.strip_prefix("did:plc:") {
        return key.len() == 24
            && key
                .bytes()
                .all(|b| b.is_ascii_lowercase() || (b'2'..=b'7').contains(&b));
    }
    did.strip_prefix("did:web:").is_some_and(|host| {
        host.len() <= 253
            && host.contains('.')
            && host.split('.').all(|label| {
                (1..=63).contains(&label.len())
                    && !label.starts_with('-')
                    && !label.ends_with('-')
                    && label
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            })
    })
}

fn public(ip: Ipv4Addr) -> bool {
    !ip.is_private()
        && !ip.is_loopback()
        && !ip.is_link_local()
        && !ip.is_documentation()
        && !matches!(
            ip.octets(),
            [0 | 224..=255, ..]
                | [100, 64..=127, ..]
                | [192, 0, 0, _]
                | [192, 88, 99, _]
                | [198, 18..=19, ..]
        )
}

async fn get(url: Url) -> Result<(StatusCode, Value)> {
    let Some(Host::Domain(host)) = url.host() else {
        anyhow::bail!("expected DNS hostname")
    };
    ensure!(
        url.scheme() == "https"
            && url.port().is_none()
            && url.username().is_empty()
            && url.password().is_none(),
        "expected HTTPS on port 443"
    );
    // Both did:web and the service endpoint are publisher-controlled. Pin the
    // checked addresses for this request so DNS cannot change between checks.
    let addresses: Vec<_> = tokio::net::lookup_host((host, 443))
        .await?
        .filter(|addr| matches!(addr.ip(), std::net::IpAddr::V4(ip) if public(ip)))
        .collect();
    ensure!(!addresses.is_empty(), "no public IPv4 address");
    let client = Client::builder()
        .no_proxy()
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .resolve_to_addrs(host, &addresses)
        .build()?;
    let mut response = client.get(url).send().await?;
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        ensure!(
            body.len() + chunk.len() <= 2 * 1024 * 1024,
            "response too large"
        );
        body.extend_from_slice(&chunk);
    }
    Ok((response.status(), serde_json::from_slice(&body)?))
}

pub async fn fetch(hint: &Location) -> Result<Observation> {
    fetch_with(hint, get).await
}

pub(crate) async fn fetch_with(
    hint: &Location,
    request: impl AsyncFn(Url) -> Result<(StatusCode, Value)>,
) -> Result<Observation> {
    let did = &hint.did;
    ensure!(valid_did(did), "invalid DID");
    let directory = match did.strip_prefix("did:web:") {
        Some(host) => format!("https://{host}/.well-known/did.json"),
        None => format!("https://plc.directory/{did}"),
    };
    let (status, doc) = request(Url::parse(&directory)?).await?;
    ensure!(
        status == StatusCode::OK && doc["id"] == *did,
        "DID resolution failed ({status})"
    );
    let service_id = format!("{did}#atproto_pds");
    let service = doc["service"]
        .as_array()
        .context("missing services")?
        .iter()
        .find(|s| s["id"] == "#atproto_pds" || s["id"] == service_id)
        .context("missing PDS")?;
    ensure!(
        service["type"] == "AtprotoPersonalDataServer",
        "wrong service type"
    );
    let mut url = Url::parse(
        service["serviceEndpoint"]
            .as_str()
            .context("missing service endpoint")?,
    )?;
    ensure!(
        url.scheme() == "https"
            && url.path() == "/"
            && url.query().is_none()
            && url.fragment().is_none(),
        "invalid PDS origin"
    );
    let pds = url.origin().ascii_serialization();
    url.set_path("/xrpc/com.atproto.repo.getRecord");
    url.query_pairs_mut()
        .append_pair("repo", did)
        .append_pair("collection", &hint.collection)
        .append_pair("rkey", &hint.rkey);
    let (status, body) = request(url).await?;
    let record = if matches!(status, StatusCode::BAD_REQUEST | StatusCode::NOT_FOUND)
        && body["error"] == "RecordNotFound"
    {
        None
    } else {
        ensure!(status == StatusCode::OK, "getRecord returned {status}");
        ensure!(
            body["uri"] == hint.uri()
                && body["value"]["$type"] == hint.collection
                && body["cid"].as_str().is_some_and(|s| !s.is_empty()),
            "unexpected getRecord response"
        );
        crate::validation::check(hint, &body["value"])?;
        Some(json!({"uri":body["uri"],"cid":body["cid"],"value":body["value"]}))
    };
    Ok(Observation {
        pds,
        fetched_at: now(),
        record,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restrict_destinations() {
        for ip in [
            "127.0.0.1",
            "169.254.169.254",
            "192.168.0.1",
            "10.1.2.3",
            "100.64.0.1",
            "0.0.0.0",
            "172.16.1.1",
        ] {
            assert!(!public(ip.parse().unwrap()));
        }
        assert!(public("1.1.1.1".parse().unwrap()));
        assert!(!valid_did("did:web:example.org@localhost"));
        assert!(!valid_did("did:web:example.org/path"));
    }

    #[tokio::test]
    async fn resolves_current_service_and_requires_explicit_not_found() -> Result<()> {
        for did in ["did:plc:7e6kocyzb77xkncplrkoojej", "did:web:example.org"] {
            let hint = Location {
                did: did.into(),
                collection: "cafe.conrad.pkg.package".into(),
                rkey: "foo".into(),
            };
            let uri = hint.uri();
            let record = json!({"uri":uri,"cid":"current","value":{"$type":hint.collection,"name":"foo","createdAt":"2026-01-01T00:00:00Z"}});
            for (status, body, expected) in [
                (StatusCode::OK, record.clone(), Some(Some(record))),
                (
                    StatusCode::BAD_REQUEST,
                    json!({"error":"RecordNotFound"}),
                    Some(None),
                ),
                (StatusCode::NOT_FOUND, json!({}), None),
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    json!({"error":"RecordNotFound"}),
                    None,
                ),
                (
                    StatusCode::OK,
                    json!({"uri":"wrong","cid":"other","value":{"$type":hint.collection,"name":"foo","createdAt":"2026-01-01T00:00:00Z"}}),
                    None,
                ),
            ] {
                let result=fetch_with(&hint,async |url| {
                    if url.host_str()==Some("pds.example.org") {
                        assert_eq!(url.path(),"/xrpc/com.atproto.repo.getRecord");
                        assert_eq!(url.query_pairs().collect::<Vec<_>>(),[("repo".into(),did.into()),("collection".into(),hint.collection.as_str().into()),("rkey".into(),"foo".into())]);
                        return Ok((status,body.clone()))
                    }
                    if did.starts_with("did:web:") {
                        assert_eq!(url.as_str(),"https://example.org/.well-known/did.json");
                    }else{
                        assert_eq!(url.as_str(),format!("https://plc.directory/{did}"));
                    }
                    Ok((StatusCode::OK,json!({"id":did,"service":[{"id":"#atproto_pds","type":"AtprotoPersonalDataServer","serviceEndpoint":"https://pds.example.org"}]})))
                }).await;
                assert_eq!(result.ok().map(|o| o.record), expected);
            }
        }
        Ok(())
    }
}
