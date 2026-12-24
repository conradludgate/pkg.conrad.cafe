use crate::{
    discovery::Source,
    now,
    queue::{Pin, Queue},
};
use anyhow::Result;
use http_body_util::Full;
use hyper::{
    Method, Request, Response, StatusCode, body::Bytes, server::conn::http1, service::service_fn,
};
use hyper_util::rt::TokioIo;
use matchit::Router;
use serde_json::{Value, json};
use std::{collections::BTreeSet, convert::Infallible, sync::Arc};
use tokio::net::TcpListener;

#[derive(Clone, Copy, PartialEq)]
enum Route {
    Status,
    Jobs,
    Retry,
    Records,
    Record,
    References,
    Trust,
    Coverage,
}

fn routes() -> Router<Route> {
    let mut router = Router::new();
    for (path, route) in [
        ("/status", Route::Status),
        ("/jobs", Route::Jobs),
        ("/jobs/retry", Route::Retry),
        ("/records", Route::Records),
        ("/record", Route::Record),
        ("/references", Route::References),
        ("/trust", Route::Trust),
        ("/coverage", Route::Coverage),
    ] {
        router.insert(path, route).unwrap();
    }
    router
}

async fn handle<B>(
    router: &Router<Route>,
    queue: &Arc<Queue>,
    sources: &Arc<[Source]>,
    req: &Request<B>,
) -> Result<(StatusCode, Value)> {
    let host = req
        .headers()
        .get("host")
        .and_then(|h| h.to_str().ok())
        .and_then(|h| h.split(':').next());
    if !matches!(host, Some("127.0.0.1" | "localhost")) {
        return Ok((StatusCode::FORBIDDEN, Value::Null));
    }
    let Ok(matched) = router.at(req.uri().path()) else {
        return Ok((StatusCode::NOT_FOUND, Value::Null));
    };
    let route = *matched.value;
    let method = if route == Route::Retry {
        Method::POST
    } else {
        Method::GET
    };
    if req.method() != method {
        return Ok((StatusCode::METHOD_NOT_ALLOWED, Value::Null));
    }
    if route == Route::Retry && !req.headers().get("x-pkg-retry").is_some_and(|v| v == "1") {
        return Ok((StatusCode::FORBIDDEN, Value::Null));
    }
    let sources = sources.clone();
    let query = url::form_urlencoded::parse(req.uri().query().unwrap_or_default().as_bytes());
    let param = |name: &str| {
        query
            .clone()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.into_owned())
    };
    let after = param("after").unwrap_or_default();
    let uri = param("uri").unwrap_or_default();
    let target = param("target").unwrap_or_default();
    let cid = param("cid");
    let criterion = Pin {
        uri: param("criterion").unwrap_or_default(),
        cid: param("criterionCid").unwrap_or_default(),
    };
    if route == Route::Coverage && (criterion.uri.is_empty() || criterion.cid.is_empty()) {
        return Ok((
            StatusCode::BAD_REQUEST,
            json!({"error":"criterion and criterionCid required"}),
        ));
    }
    let roots: BTreeSet<_> = query
        .filter(|(key, _)| key == "root")
        .map(|(_, v)| v.into_owned())
        .collect();
    if matches!(route, Route::Trust | Route::Coverage)
        && (roots.is_empty() || roots.iter().any(|did| !crate::pds::valid_did(did)))
    {
        return Ok((
            StatusCode::BAD_REQUEST,
            json!({"error":"expected one or more root DIDs"}),
        ));
    }
    if route == Route::References && target.is_empty() {
        return Ok((StatusCode::BAD_REQUEST, json!({"error":"target required"})));
    }
    if matches!(route, Route::Record | Route::References) && cid.as_deref() == Some("") {
        return Ok((StatusCode::BAD_REQUEST, json!({"error":"empty cid"})));
    }
    if matches!(
        route,
        Route::Retry | Route::Record | Route::Trust | Route::Coverage
    ) && uri.is_empty()
    {
        return Ok((StatusCode::BAD_REQUEST, json!({"error":"uri required"})));
    }
    queue
        .run(move |q| {
            let value = match route {
                Route::Trust | Route::Coverage => {
                    let Some(pin) = cid.as_deref().filter(|s| !s.is_empty()) else {
                        return Ok((StatusCode::BAD_REQUEST, json!({"error":"cid required"})));
                    };
                    let result = if route == Route::Trust {
                        q.trust(&roots, &uri, pin)?
                    } else {
                        q.coverage(
                            &roots,
                            &Pin {
                                uri,
                                cid: pin.to_owned(),
                            },
                            &criterion,
                        )?
                    };
                    let Some(report) = result else {
                        return Ok((StatusCode::NOT_FOUND, Value::Null));
                    };
                    report
                }
                Route::Status => {
                    let mut streams = Vec::new();
                    for source in sources.iter() {
                        let url = source.url.as_str();
                        streams.push(json!({"url":url,"api":source.api,"cursor":q.cursor(url)?}));
                    }
                    json!({"cursor":streams[0]["cursor"],"sources":streams})
                }
                Route::Jobs => q.jobs(&after)?,
                Route::Records => q.records(&after)?,
                Route::References => {
                    q.references(&target, cid.as_deref().unwrap_or_default(), &after)?
                }
                Route::Record => match q.record(&uri, cid.as_deref())? {
                    Some(value) => value,
                    None => return Ok((StatusCode::NOT_FOUND, Value::Null)),
                },
                Route::Retry => {
                    return Ok(if q.retry(&uri, now())? {
                        (StatusCode::ACCEPTED, json!({"uri":uri}))
                    } else {
                        (StatusCode::CONFLICT, json!({"error":"expected a dead job"}))
                    });
                }
            };
            Ok((StatusCode::OK, value))
        })
        .await
}

pub async fn serve(queue: Arc<Queue>, sources: Arc<[Source]>) -> Result<()> {
    let port = std::env::var("PKG_PORT").map_or(Ok(8787u16), |s| s.parse())?;
    let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port)).await?;
    let router = Arc::new(routes());
    eprintln!("Listening on http://{}", listener.local_addr()?);
    loop {
        let (stream, _) = listener.accept().await?;
        let router = router.clone();
        let sources = sources.clone();
        let queue = queue.clone();
        tokio::spawn(async move {
            let service = service_fn(async |req| {
                let (status, value) = handle(&router, &queue, &sources, &req)
                    .await
                    .unwrap_or_else(|err| {
                        eprintln!("request: {err:#}");
                        (StatusCode::INTERNAL_SERVER_ERROR, Value::Null)
                    });
                Ok::<_, Infallible>(
                    Response::builder()
                        .status(status)
                        .header("content-type", "application/json")
                        .body(Full::new(Bytes::from(value.to_string())))
                        .unwrap(),
                )
            });
            if let Err(err) = http1::Builder::new()
                .serve_connection(TokioIo::new(stream), service)
                .await
            {
                eprintln!("connection: {err}");
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{discovery, pds};

    #[tokio::test]
    async fn coverage_requires_pinned_subject_and_criterion() -> Result<()> {
        use crate::queue::fixtures::*;
        let q = Arc::new(Queue::new(db())?);
        let sources: Arc<[Source]> = discovery::sources(discovery::DEFAULT)?.into();
        let router = routes();
        publish(&q, 1, "release", "r", json!({}))?;
        let uri = location("release").uri();
        let criterion = location("criterion").uri();
        let query = format!("/coverage?uri={uri}&root=did:web:root.org&criterion={criterion}");
        for (params, expected) in [
            ("cid=r", StatusCode::BAD_REQUEST),
            ("criterionCid=c", StatusCode::BAD_REQUEST),
            ("criterionCid=c&cid=absent", StatusCode::NOT_FOUND),
            ("criterionCid=c&cid=r", StatusCode::OK),
        ] {
            let req = Request::get(format!("{query}&{params}"))
                .header("Host", "localhost")
                .body(())?;
            let (status, body) = handle(&router, &q, &sources, &req).await?;
            assert_eq!(status, expected);
            if status == StatusCode::OK {
                assert_eq!(body["status"], "insufficientEvidence");
            }
        }
        Ok(())
    }

    #[tokio::test]
    async fn trust_requires_explicit_roots_and_an_exact_verified_audit() -> Result<()> {
        use crate::queue::fixtures::*;
        let q = Arc::new(Queue::new(db())?);
        let sources: Arc<[Source]> = discovery::sources(discovery::DEFAULT)?.into();
        let router = routes();
        let audit = location("audit").uri();
        let criterion = json!({"uri":location("criterion").uri(),"cid":"c"});
        publish(&q, 1, "criterion", "c", json!({}))?;
        publish(
            &q,
            2,
            "audit",
            "a",
            json!({"criteria":[criterion,{"uri":audit,"cid":"a"}]}),
        )?;
        let mut grant = location("trust");
        grant.did = "did:web:root.org".into();
        publish_at(
            &q,
            3,
            grant,
            "g",
            json!({"subject":"did:web:example.org","criteria":[criterion]}),
        )?;
        let roots = "root=did:web:other.org&root=did:web:root.org";
        for (params, expected) in [
            ("cid=a", StatusCode::BAD_REQUEST),
            ("root=bad&cid=a", StatusCode::BAD_REQUEST),
            (roots, StatusCode::BAD_REQUEST),
            ("root=did:web:root.org&cid=unknown", StatusCode::NOT_FOUND),
        ] {
            let req = Request::get(format!("/trust?uri={audit}&{params}"))
                .header("Host", "localhost")
                .body(())?;
            assert_eq!(handle(&router, &q, &sources, &req).await?.0, expected);
        }
        let req = Request::get(format!("/trust?uri={audit}&cid=a&{roots}"))
            .header("Host", "localhost")
            .body(())?;
        let (status, body) = handle(&router, &q, &sources, &req).await?;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["criteria"][0]["status"], "invalidCriterion");
        assert_eq!(body["criteria"][1]["status"], "matched");
        assert_eq!(body["criteria"][1]["grant"]["cid"], "g");
        Ok(())
    }

    #[tokio::test]
    async fn delete_hint_still_reads_current_pds_record() -> Result<()> {
        let q = Arc::new(Queue::new(
            redb::Database::builder().create_with_backend(redb::backends::InMemoryBackend::new())?,
        )?);
        let event = json!({"$type":"message","payload":{
            "$type":"network.bsky.jetstream.subscribeEvents#commit","operation":"delete","seq":42,
            "did":"did:web:example.org","rkey":"foo","collection":"cafe.conrad.pkg.package"}});
        let sources: Arc<[Source]> = discovery::sources(discovery::DEFAULT)?.into();
        let (cursor, hint) = sources[0].api.parse(&event.to_string())?.unwrap();
        let uri = hint.uri();
        let router = routes();
        let req = Request::get(format!("/record?uri={uri}"))
            .header("Host", "localhost")
            .body(())?;
        q.discover(&sources[0], cursor, hint, 1)?;
        assert_eq!(
            handle(&router, &q, &sources, &req).await?.0,
            StatusCode::NOT_FOUND
        );
        let job = q.claim(1)?.unwrap();
        let (doc, car) = crate::proof::tests::fixture(
            &job.hint.location,
            atproto_identity::key::KeyType::P256Private,
        )
        .await?;
        let result = pds::fetch_with(&job.hint.location, async |url| {
            let body = match url.host_str().unwrap() {
                "example.org" => serde_json::to_vec(&doc)?,
                "pds.example.org" => car.clone(),
                _ => panic!("unexpected endpoint"),
            };
            Ok((StatusCode::OK, body))
        })
        .await;
        q.finish(job, result, 2)?;
        let (status, row) = handle(&router, &q, &sources, &req).await?;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(row["observation"]["record"]["value"]["name"], "foo");
        assert_eq!(row["verified"], true);
        let cid = row["observation"]["record"]["cid"].as_str().unwrap();
        for (path, expected) in [
            (format!("/record?uri={uri}&cid={cid}"), StatusCode::OK),
            (
                format!("/record?uri={uri}&cid=unknown"),
                StatusCode::NOT_FOUND,
            ),
            (format!("/record?uri={uri}&cid="), StatusCode::BAD_REQUEST),
            (format!("/references?target={uri}"), StatusCode::OK),
            ("/references".into(), StatusCode::BAD_REQUEST),
        ] {
            let request = Request::get(path).header("Host", "localhost").body(())?;
            let (status, body) = handle(&router, &q, &sources, &request).await?;
            assert_eq!(status, expected);
            if request.uri().path() == "/record" && status == StatusCode::OK {
                assert_eq!(body, row);
            }
        }
        Ok(())
    }
}
