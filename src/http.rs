use crate::{discovery::Source, now, queue::Queue};
use anyhow::Result;
use http_body_util::Full;
use hyper::{
    Method, Request, Response, StatusCode, body::Bytes, server::conn::http1, service::service_fn,
};
use hyper_util::rt::TokioIo;
use matchit::Router;
use serde_json::{Value, json};
use std::{convert::Infallible, sync::Arc};
use tokio::net::TcpListener;

#[derive(Clone, Copy, PartialEq)]
enum Route {
    Status,
    Jobs,
    Retry,
    Records,
    Record,
}

fn routes() -> Router<Route> {
    let mut router = Router::new();
    for (path, route) in [
        ("/status", Route::Status),
        ("/jobs", Route::Jobs),
        ("/jobs/retry", Route::Retry),
        ("/records", Route::Records),
        ("/record", Route::Record),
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
    let param = |name: &str| {
        url::form_urlencoded::parse(req.uri().query().unwrap_or_default().as_bytes())
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.into_owned())
            .unwrap_or_default()
    };
    let after = param("after");
    let uri = param("uri");
    if matches!(route, Route::Retry | Route::Record) && uri.is_empty() {
        return Ok((StatusCode::BAD_REQUEST, json!({"error":"uri required"})));
    }
    queue
        .run(move |q| {
            let value = match route {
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
                Route::Record => match q.record(&uri)? {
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
        let result=pds::fetch_with(&job.hint.location,async |url| {
            let body=match url.host_str().unwrap() {
                "example.org"=>json!({"id":"did:web:example.org","service":[{
                    "id":"#atproto_pds","type":"AtprotoPersonalDataServer","serviceEndpoint":"https://pds.example.org"
                }]}),
                "pds.example.org"=>json!({"uri":uri,"cid":"newer","value":{"$type":"cafe.conrad.pkg.package","name":"foo","createdAt":"2026-01-01T00:00:00Z"}}),
                _=>panic!("unexpected endpoint"),
            };
            Ok((StatusCode::OK,body))
        }).await;
        q.finish(job, result, 2)?;
        let (status, row) = handle(&router, &q, &sources, &req).await?;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(row["observation"]["record"]["cid"], "newer");
        assert_eq!(row["verified"], false);
        Ok(())
    }
}
