//! Spec 030, 3.5, 3.6.4, 3.9.1 and 3.10: what one call does with expired
//! credentials, an oversized reply, a redirect and an error body. Loopback
//! only; every credential is SYNTHETIC.
use rustev_bedrock::{
    BedrockBackend,
    adapter::Config,
    binding::BedrockBinding,
    budget::Budget,
    mapping,
    signing::{CredentialError, CredentialProvider},
};
use rustev_contract::{
    run::{Charge, CostBound},
    time::DurationMs,
};
use rustev_core::seams::{
    AttemptCall, AttemptReport, BoxFuture, CallContext, CancelSignal, DecisionBackend,
};
use std::{
    sync::Arc,
    time::{Duration, SystemTime},
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const PROJECTION: &[u8] =
    br#"{"operation":"classify","question":"Choose","options":["a","b"],"instance":{},"values":{}}"#;

struct Keys(Option<SystemTime>);
impl CredentialProvider for Keys {
    fn credentials<'a>(
        &'a self,
        _: Budget,
        _: &'a CancelSignal,
    ) -> BoxFuture<'a, Result<aws_credential_types::Credentials, CredentialError>> {
        let expiry = self.0;
        Box::pin(async move {
            Ok(aws_credential_types::Credentials::new(
                "CALLS_TEST_KEY",
                "CALLS_TEST_SECRET",
                None,
                expiry,
                "test",
            ))
        })
    }
}

fn backend(endpoint: &str, expiry: Option<SystemTime>, max_response: u64) -> BedrockBackend {
    let mut b = BedrockBinding::parse(include_bytes!("../fixtures/binding.json")).unwrap();
    b.request_limits.max_response_bytes = max_response;
    BedrockBackend::new(
        "test".into(),
        b,
        serde_json::from_slice(include_bytes!("../fixtures/policy.json")).unwrap(),
        serde_json::from_slice(include_bytes!("../fixtures/materials.json")).unwrap(),
        Config {
            endpoint: Some(endpoint.into()),
            credentials: Some(Arc::new(Keys(expiry))),
            ..Default::default()
        },
    )
    .unwrap()
}

async fn infer(b: &BedrockBackend) -> AttemptReport {
    b.infer(AttemptCall {
        projection: PROJECTION,
        attempt_id: "a",
        cancel: CancelSignal::new(),
        cx: &CallContext {
            remaining_ms: DurationMs(5_000),
            trace_id: "t".into(),
            principal_handle: vec![],
        },
    })
    .await
}

/// Answer one request with `status`, `headers` and `body`; the listener is
/// returned so a test can see whether another connection came.
async fn serve(
    status: u16,
    headers: String,
    body: String,
) -> (String, tokio::task::JoinHandle<tokio::net::TcpListener>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let task = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        // The whole request: its head, then as many bytes as it declares.
        let mut head = vec![];
        while !head.ends_with(b"\r\n\r\n") {
            head.push(stream.read_u8().await.unwrap());
        }
        let head = String::from_utf8(head).unwrap().to_ascii_lowercase();
        let length = head
            .lines()
            .find_map(|l| l.strip_prefix("content-length:"))
            .expect("a request declares its length");
        let mut sent = vec![0; length.trim().parse().unwrap()];
        stream.read_exact(&mut sent).await.unwrap();
        let head = format!(
            "HTTP/1.1 {status} Test\r\nContent-Length: {}\r\n{headers}\r\n",
            body.len()
        );
        let _ = stream.write_all((head + &body).as_bytes()).await;
        listener
    });
    (url, task)
}

async fn no_connection(listener: &tokio::net::TcpListener) {
    let more = tokio::time::timeout(Duration::from_millis(50), listener.accept()).await;
    assert!(more.is_err(), "a connection was opened");
}

/// 3.5.2 and 3.10: expired credentials are a credential failure before any
/// connection.
#[tokio::test]
async fn expired_credentials_open_no_connection() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let past = SystemTime::now() - Duration::from_secs(1);
    let report = infer(&backend(&url, Some(past), 262_144)).await;
    let detail = report.result.unwrap_err().1;
    assert_eq!(
        detail,
        "remote:transport_unsent: bedrock:expired_credentials"
    );
    assert_eq!(report.charge, Charge::Observed { units: 0 });
    no_connection(&listener).await;
}

/// 3.6.4: a reply above `max_response_bytes` is malformed, its charge unknown.
#[tokio::test]
async fn a_reply_above_its_bound_is_malformed() {
    let (url, task) = serve(200, String::new(), format!("\"{}\"", "x".repeat(300))).await;
    let report = infer(&backend(&url, None, 256)).await;
    let detail = report.result.unwrap_err().1;
    assert!(detail.starts_with("remote:malformed_response"), "{detail}");
    assert_eq!(report.charge, Charge::Unknown);
    task.await.unwrap();
}

/// 3.5.4: a redirect is an answer, never followed.
#[tokio::test]
async fn a_redirect_is_not_followed() {
    let other = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let to = format!("location: http://{}/\r\n", other.local_addr().unwrap());
    let (url, task) = serve(307, to, "{}".into()).await;
    let report = infer(&backend(&url, None, 262_144)).await;
    assert!(
        report
            .result
            .unwrap_err()
            .1
            .starts_with("remote:remote_error")
    );
    no_connection(&other).await;
    no_connection(&task.await.unwrap()).await;
}

/// 3.10: without the header the body's error type decides, and a capability
/// refusal takes its charge from usage when the body has it.
#[tokio::test]
async fn the_error_body_names_the_type_and_a_capability_refusal_its_usage() {
    let usage = r#""usage":{"inputTokens":10,"outputTokens":2}"#;
    for (status, body, detail, charge) in [
        (
            429,
            r#"{"error":{"type":"ModelNotReadyException","code":"x"}}"#.to_string(),
            "remote:overloaded: bedrock:ModelNotReadyException",
            Charge::Unknown,
        ),
        (
            429,
            r#"{"error":{"code":"ModelNotReadyException"}}"#.to_string(),
            "remote:overloaded: bedrock:ModelNotReadyException",
            Charge::Unknown,
        ),
        (
            400,
            r#"{"__type":"com.example#ExpiredTokenException:x"}"#.to_string(),
            "remote:unauthorized: bedrock:ExpiredTokenException",
            Charge::Unknown,
        ),
        (
            404,
            format!(r#"{{"__type":"ResourceNotFoundException",{usage}}}"#),
            "remote:capability: bedrock:ResourceNotFoundException",
            Charge::Estimated { units: 60_000 },
        ),
        (
            400,
            format!(r#"{{"__type":"ValidationException",{usage}}}"#),
            "remote:malformed_request: bedrock:ValidationException",
            Charge::Unknown,
        ),
    ] {
        let (url, task) = serve(status, String::new(), body.clone()).await;
        let report = infer(&backend(&url, None, 262_144)).await;
        assert_eq!(report.result.unwrap_err().1, detail, "{body}");
        assert_eq!(report.charge, charge, "{body}");
        task.await.unwrap();
    }
}

/// 3.9.1: one token per request byte at the input rate, plus `max_tokens` at
/// the output rate; unknown when no request can be made.
#[test]
fn the_cost_bound_covers_the_request_and_the_longest_answer() {
    let b = backend("http://127.0.0.1:1", None, 262_144);
    let materials = serde_json::from_slice(include_bytes!("../fixtures/materials.json")).unwrap();
    let bytes = mapping::request(b.binding(), &materials, PROJECTION)
        .unwrap()
        .len() as u64;
    assert_eq!(
        b.cost_bound(PROJECTION),
        CostBound::Estimated {
            units: bytes * 3_000 + 32 * 15_000
        }
    );
    assert_eq!(b.cost_bound(b"{}"), CostBound::Unknown);
}
