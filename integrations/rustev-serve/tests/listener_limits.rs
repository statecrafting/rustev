//! Spec 042 3.2.1, 3.5.3, 3.6.1, 3.6.4, 3.12 and 3.13: what a listener
//! checks before a request reaches a handler, the retained-bytes bound, the
//! cancel wait, preloaded bundles, and what the service reports about
//! itself. SYNTHETIC only.

use std::collections::BTreeMap;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use std::time::Duration;

use rustev_contract::{
    Document,
    definition::{Cond, ExcessPolicy, LimitsDecl, OutcomeDecl},
    run::RunRecord,
    serve::*,
};
use rustev_core::{
    builder::DefinitionBuilder,
    seams::{BoxFuture, EvidenceSink},
};
use rustev_serve::{Host, Reply, Service, transport::serve_authenticated_connection};
use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};

/// Acknowledges every record, after a permit when `pause` is set.
#[derive(Default)]
struct Sink {
    calls: AtomicUsize,
    pause: Option<tokio::sync::Semaphore>,
}
impl EvidenceSink for Sink {
    fn deliver<'a>(&'a self, _: &'a RunRecord) -> BoxFuture<'a, Result<String, String>> {
        Box::pin(async move {
            self.calls.fetch_add(1, Ordering::SeqCst);
            if let Some(pause) = &self.pause {
                pause.acquire().await.unwrap().forget();
            }
            Ok("synthetic receipt".into())
        })
    }
}

fn config() -> Value {
    serde_json::from_str(include_str!("fixtures/config.json")).unwrap()
}
fn start(config: &Value, sink: Arc<Sink>) -> Result<Arc<Service>, String> {
    Service::new(
        ServeConfig::parse(&serde_json::to_vec(config).unwrap()).unwrap(),
        Host {
            backends: BTreeMap::new(),
            contexts: BTreeMap::new(),
            acquisitions: BTreeMap::new(),
            sink,
            replay_scopes: BTreeMap::new(),
        },
    )
}
fn service(config: &Value) -> Arc<Service> {
    start(config, Arc::default()).unwrap()
}
/// A plan identity and its registration request.
fn registration() -> (String, Value) {
    let definition = DefinitionBuilder::new("example", "1.0.0", "synthetic")
        .rule(
            "propose",
            Cond::Always,
            OutcomeDecl::Propose {
                action: "review".into(),
                params: vec![],
            },
        )
        .limits(LimitsDecl {
            acquisition: None,
            max_semantic_requests: 0,
            on_excess: ExcessPolicy::Refuse,
            max_projection_bytes: 1024,
            distribution_tolerance: rustev_contract::Decimal::parse("0.01").unwrap(),
            deadline_ms: 10000,
        })
        .build()
        .unwrap();
    let id = rustev_core::compile(&definition, &[], &[])
        .unwrap()
        .id
        .as_str()
        .to_owned();
    let request = json!({"schema":"rustev.serve-register/1","signature":"none","bundle":{
        "schema":"rustev.plan-bundle/1","definition":definition,"execution_policy":"none",
        "calibrations":[],"bindings":{},
        "compile_report":{"command":"plan compile","status":"compiled","plan_id":id,"out":"plan.json"}}});
    (id, request)
}
fn decision(id: &str) -> Vec<u8> {
    serde_json::to_vec(&json!({"schema":"rustev.serve-decide/1","decision_id":id,
        "evaluation_time":0,"snapshot":{"schema":"rustev.snapshot/1","entries":[]}}))
    .unwrap()
}
#[track_caller]
fn refused(reply: &Reply, code: RefusalCode) {
    let body = String::from_utf8_lossy(&reply.body);
    let refusal = ServeRefusal::parse(&reply.body).unwrap_or_else(|e| panic!("{e}: {body}"));
    assert_eq!((reply.status, refusal.code), (code.http_status(), code));
}

/// Everything the first listener answers to `request` on one connection.
async fn raw(s: &Arc<Service>, token: Option<&str>, request: &str) -> String {
    let (server, mut client) = tokio::io::duplex(1 << 20);
    let listener = s.config.listeners.as_slice()[0].clone();
    let token = token.map(|t| Arc::new(t.as_bytes().to_vec()));
    let task = tokio::spawn(serve_authenticated_connection(
        server,
        s.clone(),
        listener,
        token,
        None,
    ));
    client.write_all(request.as_bytes()).await.unwrap();
    let answer = read_all(&mut client).await;
    task.await.unwrap();
    answer
}
async fn read_all(from: &mut (impl AsyncRead + Unpin)) -> String {
    let mut bytes = vec![];
    tokio::time::timeout(Duration::from_secs(10), from.read_to_end(&mut bytes))
        .await
        .expect("an answer in time")
        .unwrap();
    String::from_utf8(bytes).unwrap()
}
/// The request line and headers of one HTTP/1.1 request without a body.
fn head(method: &str, path: &str, headers: &str) -> String {
    format!("{method} {path} HTTP/1.1\r\nHost: local\r\nConnection: close\r\n{headers}\r\n")
}
#[track_caller]
fn answered(answer: &str, status: u16, body: &str) {
    assert!(
        answer.starts_with(&format!("HTTP/1.1 {status} ")) && answer.contains(body),
        "wanted {status} {body}: {answer}"
    );
}

#[tokio::test]
async fn a_development_bearer_admits_its_exact_token_once() {
    let s = service(&config());
    let send =
        async |headers: &str| raw(&s, Some("secret"), &head("GET", "/healthz", headers)).await;
    answered(&send("Authorization: Bearer secret\r\n").await, 200, "");
    for headers in [
        "",
        "Authorization: Bearer wrong!\r\n",
        "Authorization: Bearer secre\r\n",
        "Authorization: Bearer secrets\r\n",
        "Authorization: Bearersecret\r\n",
        "Authorization: Basic secret\r\n",
        "Authorization: Bearer secret\r\nAuthorization: Bearer secret\r\n",
        "Authorization: Bearer secret\r\nAuthorization: Bearer wrong!\r\n",
    ] {
        answered(&send(headers).await, 401, "\"unauthenticated\"");
    }
    // Before the route is looked at.
    let unknown = raw(&s, Some("secret"), &head("GET", "/v1/none", "")).await;
    answered(&unknown, 401, "\"unauthenticated\"");
}

#[tokio::test]
async fn a_listener_serves_only_its_route_groups() {
    for group in ["decide", "admin", "ops"] {
        let mut cfg = config();
        cfg["listeners"][0]["groups"] = json!([group]);
        let s = service(&cfg);
        let mut served = 0;
        for op in operation_table() {
            let of = serde_json::to_value(op.group).unwrap();
            let method = serde_json::to_value(op.method).unwrap();
            let path = op
                .route
                .as_str()
                .replace("{planId}", "p")
                .replace("{decisionId}", "d");
            let answer = raw(&s, None, &head(method.as_str().unwrap(), &path, "")).await;
            if of == group {
                served += 1;
                assert!(
                    !answer.contains("\"code\":\"endpoint_unavailable\""),
                    "{path}: {answer}"
                );
            } else {
                answered(&answer, 404, "\"endpoint_unavailable\"");
            }
            // The same operation over gRPC on the same listener.
            let message = grpc(&s, &format!("{:?}", op.operation)).await;
            assert_eq!(
                message.contains(REFUSED),
                of != group,
                "{:?} on {group}: {message}",
                op.operation
            );
        }
        assert!(served > 0, "{group}");
    }
}
/// `{"code":"endpoint_unavailable"`, the start of the refusal document as the
/// base64 of `rustev-refusal-bin` holds it.
const REFUSED: &str = "eyJjb2RlIjoiZW5kcG9pbnRfdW5hdmFpbGFibGUi";

/// The headers and trailers that answer an empty gRPC request for `operation`.
async fn grpc(s: &Arc<Service>, operation: &str) -> String {
    use http_body_util::{BodyExt, Full};
    use hyper::body::Bytes;
    use hyper_util::rt::{TokioExecutor, TokioIo};
    let (server, client) = tokio::io::duplex(1 << 20);
    let listener = s.config.listeners.as_slice()[0].clone();
    let task = tokio::spawn(serve_authenticated_connection(
        server,
        s.clone(),
        listener,
        None,
        Some(true),
    ));
    let (mut sender, connection) =
        hyper::client::conn::http2::handshake(TokioExecutor::new(), TokioIo::new(client))
            .await
            .unwrap();
    let connection = tokio::spawn(connection);
    let request = hyper::Request::post(format!("http://local/rustev.serve.v1.Serve/{operation}"))
        .header("content-type", "application/grpc")
        .header("te", "trailers")
        .body(Full::new(Bytes::from_static(&[0; 5])))
        .unwrap();
    let answer = tokio::time::timeout(Duration::from_secs(10), sender.send_request(request))
        .await
        .unwrap()
        .unwrap();
    let headers = format!("{:?}", answer.headers());
    let trailers = answer.into_body().collect().await.unwrap();
    let text = format!("{headers} {:?}", trailers.trailers());
    connection.abort();
    task.abort();
    text
}

#[tokio::test]
async fn a_listener_bounds_header_bytes() {
    let s = service(&config());
    let send = async |bytes: usize| {
        let headers = format!("x-synthetic: {}\r\n", "a".repeat(bytes));
        raw(&s, None, &head("GET", "/healthz", &headers)).await
    };
    // The fixture's bound is 4,096 bytes, the request line included.
    answered(&send(3800).await, 200, "");
    answered(&send(4096).await, 431, "\"headers_too_large\"");
}

#[tokio::test]
async fn a_connection_has_a_request_rate() {
    let mut cfg = config();
    cfg["listeners"][0]["limits"]["requests_per_second"] = json!(1);
    let s = service(&cfg);
    // One write: every request is read within the first second.
    let kept = "GET /healthz HTTP/1.1\r\nHost: local\r\n\r\n".repeat(5);
    let answer = raw(&s, None, &(kept + &head("GET", "/healthz", ""))).await;
    assert_eq!(answer.matches("HTTP/1.1 ").count(), 6, "{answer}");
    answered(&answer, 200, "\"overloaded\"");
    assert!(answer.contains("HTTP/1.1 429 "), "{answer}");
    // The rate is a connection's own.
    answered(&raw(&s, None, &head("GET", "/healthz", "")).await, 200, "");
}

#[cfg(unix)]
#[tokio::test]
async fn a_listener_bounds_its_connections() {
    use std::os::unix::fs::PermissionsExt;
    use tokio::net::UnixStream;
    let dir = std::env::temp_dir().join(format!("rustev-connections-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    let path = dir.join("s");
    let mut cfg = config();
    cfg["listeners"][0]["transport"]["unix"]["path"] = json!(path);
    cfg["listeners"][0]["limits"]["max_connections"] = json!(1);
    let s = service(&cfg);
    let listener = s.config.listeners.as_slice()[0].clone();
    let task = tokio::spawn(rustev_serve::transport::listen(s.clone(), listener));
    let kept = "GET /healthz HTTP/1.1\r\nHost: local\r\n\r\n";
    // A connection whose first request is answered holds the one slot.
    let hold = async || loop {
        if let Ok(mut held) = UnixStream::connect(&path).await {
            let mut byte = [0];
            let _ = held.write_all(kept.as_bytes()).await;
            if held.read_exact(&mut byte).await.is_ok() {
                return held;
            }
        }
        assert!(!task.is_finished(), "the listener ended");
        tokio::task::yield_now().await;
    };
    tokio::time::timeout(Duration::from_secs(10), async {
        let held = hold().await;
        let mut second = UnixStream::connect(&path).await.unwrap();
        let _ = second.write_all(kept.as_bytes()).await;
        let mut bytes = vec![];
        // Closed without an answer; a reset is as good as an end.
        let _ = second.read_to_end(&mut bytes).await;
        assert_eq!(String::from_utf8_lossy(&bytes), "");
        drop(held);
        hold().await;
    })
    .await
    .unwrap();
    task.abort();
    let _ = task.await;
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn retained_bytes_bound_a_new_decision() {
    // 16 MiB holds one admission's reservation of 9 MiB, not two (3.6.1).
    for (bytes, second_admitted) in [(16_777_216, false), (19_922_944, true)] {
        let sink = Arc::new(Sink {
            pause: Some(tokio::sync::Semaphore::new(0)),
            ..Sink::default()
        });
        let mut cfg = config();
        cfg["max_retained_bytes"] = json!(bytes);
        cfg["runtime"]["max_in_flight"] = json!(2);
        let s = start(&cfg, sink.clone()).unwrap();
        let (id, request) = registration();
        let reply = s.register(&id, &serde_json::to_vec(&request).unwrap());
        assert_eq!(reply.status, 200);
        let decide = |name: &'static str| {
            let (s, id) = (s.clone(), id.clone());
            tokio::spawn(async move { s.decide(&id, b"a".to_vec(), &decision(name), None).await })
        };
        let delivering = async |n: usize| {
            tokio::time::timeout(Duration::from_secs(10), async {
                while sink.calls.load(Ordering::SeqCst) < n {
                    tokio::task::yield_now().await;
                }
            })
            .await
            .unwrap();
        };
        let first = decide("first");
        delivering(1).await;
        let second = decide("second");
        if second_admitted {
            delivering(2).await;
            sink.pause.as_ref().unwrap().add_permits(2);
            assert_eq!(second.await.unwrap().status, 200);
        } else {
            refused(&second.await.unwrap(), RefusalCode::IdempotencyWindowFull);
            // The excess is released once the response is known.
            sink.pause.as_ref().unwrap().add_permits(2);
        }
        assert_eq!(first.await.unwrap().status, 200);
        if !second_admitted {
            assert_eq!(decide("second").await.unwrap().status, 200);
        }
    }
}

#[tokio::test]
async fn a_cancel_waits_at_most_a_minute() {
    let s = service(&config());
    refused(
        &s.cancel(b"a", "unknown", 60_000).await,
        RefusalCode::DecisionNotFound,
    );
    refused(
        &s.cancel(b"a", "unknown", 60_001).await,
        RefusalCode::InvalidRequest,
    );
}

#[test]
fn a_preloaded_bundle_is_registered_or_the_service_does_not_start() {
    let path = std::env::temp_dir().join(format!("rustev-preload-{}.json", std::process::id()));
    let (id, mut request) = registration();
    let mut cfg = config();
    cfg["preload_bundles"] = json!([path]);
    std::fs::write(&path, serde_json::to_vec(&request).unwrap()).unwrap();
    let s = service(&cfg);
    assert!(metrics(&s).contains("\nrustev_registrations 1\n"));
    // The same bundle again is the registration it already has.
    let again = s.register(&id, &serde_json::to_vec(&request).unwrap());
    assert_eq!(again.status, 200);
    assert!(metrics(&s).contains("\nrustev_registrations 1\n"));
    request["bundle"]["bindings"] = json!({"synthetic": "unknown"});
    std::fs::write(&path, serde_json::to_vec(&request).unwrap()).unwrap();
    let error = start(&cfg, Arc::default()).err().expect("no service");
    assert!(error.contains("binding_unknown"), "{error}");
    std::fs::remove_file(&path).unwrap();
}

#[test]
fn a_binding_the_host_does_not_configure_is_unknown() {
    let s = service(&config());
    let (id, mut request) = registration();
    request["bundle"]["bindings"] = json!({"synthetic": "unknown"});
    refused(
        &s.register(&id, &serde_json::to_vec(&request).unwrap()),
        RefusalCode::BindingUnknown,
    );
    assert!(metrics(&s).contains("\nrustev_registrations 0\n"));
}

fn metrics(s: &Service) -> String {
    String::from_utf8(s.metrics().body).unwrap()
}

#[tokio::test]
async fn refusals_are_counted_by_code() {
    let s = service(&config());
    assert!(metrics(&s).contains("\nrustev_admission_refusals 0\n"));
    for path in ["/v1/none", "/v1/none", "/v1/decisions/d"] {
        raw(&s, None, &head("GET", path, "")).await;
    }
    let text = metrics(&s);
    for line in [
        "rustev_admission_refusals 3",
        "rustev_refusals_total{code=\"endpoint_unavailable\"} 2",
        "rustev_refusals_total{code=\"principal_invalid\"} 1",
    ] {
        assert!(text.lines().any(|l| l == line), "{line}: {text}");
    }
}

#[tokio::test]
async fn every_answer_names_the_configuration_and_is_not_stored() {
    let s = service(&config());
    let digest = s.config.configuration_digest().unwrap();
    for path in ["/healthz", "/v1/service", "/v1/none"] {
        let answer = raw(&s, None, &head("GET", path, "")).await;
        for header in [
            format!("rustev-configuration-digest: {}", digest.as_str()),
            "cache-control: no-store".to_owned(),
        ] {
            assert!(answer.contains(&format!("\r\n{header}\r\n")), "{answer}");
        }
    }
}

#[test]
fn the_service_reports_its_window_and_its_bearer_listeners() {
    for (auth, listed) in [
        (json!("filesystem"), vec![]),
        (
            json!({"development_bearer": {"token_file": "/synthetic/token"}}),
            vec!["local"],
        ),
    ] {
        let mut cfg = config();
        cfg["listeners"][0]["transport"]["unix"]["auth"] = auth;
        cfg["idempotency_window_ms"] = json!(61_000);
        let s = service(&cfg);
        let described: Value = serde_json::from_slice(&s.describe().body).unwrap();
        let ready: Value = serde_json::from_slice(&s.readiness().body).unwrap();
        assert_eq!(described["idempotency_window_ms"], 61_000);
        for document in [described, ready] {
            assert_eq!(document["development_bearer_listeners"], json!(listed));
            assert_eq!(document["signing_mode"], "allow_unsigned");
        }
    }
}
