use std::net::Ipv4Addr;

use anyhow::{Context, Result, ensure};
use reqwest::{Client, StatusCode};
use serde_json::Value;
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

async fn get(url: Url) -> Result<(StatusCode, Vec<u8>)> {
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
    Ok((response.status(), body))
}

pub async fn fetch(hint: &Location) -> Result<Observation> {
    fetch_with(hint, get).await
}

pub(crate) async fn fetch_with(
    hint: &Location,
    request: impl AsyncFn(Url) -> Result<(StatusCode, Vec<u8>)>,
) -> Result<Observation> {
    let did = &hint.did;
    ensure!(valid_did(did), "invalid DID");
    let directory = match did.strip_prefix("did:web:") {
        Some(host) => format!("https://{host}/.well-known/did.json"),
        None => format!("https://plc.directory/{did}"),
    };
    let (status, body) = request(Url::parse(&directory)?).await?;
    let doc: Value = serde_json::from_slice(&body)?;
    ensure!(
        status == StatusCode::OK && doc["id"] == *did,
        "DID resolution failed ({status})"
    );
    let key = crate::proof::signing_key(&doc, did)?;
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
    url.set_path("/xrpc/com.atproto.sync.getRecord");
    url.query_pairs_mut()
        .append_pair("did", did)
        .append_pair("collection", &hint.collection)
        .append_pair("rkey", &hint.rkey);
    let (status, body) = request(url).await?;
    ensure!(status == StatusCode::OK, "sync.getRecord returned {status}");
    let (proof, record) = crate::proof::verify(hint, key, body).await?;
    if let Some(record) = &record {
        crate::validation::check(hint, &record["value"])?;
    }
    Ok(Observation {
        pds,
        fetched_at: now(),
        proof: Some(proof),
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
    async fn resolves_current_service_and_requires_proof_even_for_not_found() -> Result<()> {
        for did in ["did:plc:7e6kocyzb77xkncplrkoojej", "did:web:example.org"] {
            let hint = Location {
                did: did.into(),
                collection: "cafe.conrad.pkg.package".into(),
                rkey: "foo".into(),
            };
            let (doc, car) =
                crate::proof::tests::fixture(&hint, atproto_identity::key::KeyType::P256Private)
                    .await?;
            for status in [
                StatusCode::OK,
                StatusCode::BAD_REQUEST,
                StatusCode::NOT_FOUND,
                StatusCode::INTERNAL_SERVER_ERROR,
            ] {
                let result = fetch_with(&hint, async |url| {
                    if url.host_str() == Some("pds.example.org") {
                        assert_eq!(url.path(), "/xrpc/com.atproto.sync.getRecord");
                        assert_eq!(
                            url.query_pairs().collect::<Vec<_>>(),
                            [
                                ("did".into(), did.into()),
                                ("collection".into(), hint.collection.as_str().into()),
                                ("rkey".into(), "foo".into())
                            ]
                        );
                        return Ok((
                            status,
                            if status == StatusCode::OK {
                                car.clone()
                            } else {
                                br#"{"error":"RecordNotFound"}"#.to_vec()
                            },
                        ));
                    }
                    if did.starts_with("did:web:") {
                        assert_eq!(url.as_str(), "https://example.org/.well-known/did.json");
                    } else {
                        assert_eq!(url.as_str(), format!("https://plc.directory/{did}"));
                    }
                    Ok((StatusCode::OK, serde_json::to_vec(&doc)?))
                })
                .await;
                assert_eq!(result.is_ok(), status == StatusCode::OK);
            }
        }
        Ok(())
    }
}
