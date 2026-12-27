//! Spec 020, 3.1 and 3.3: `infer_batch` called directly, over a canned
//! server that records each request's item count. The negotiated member
//! bound, and members whose budget is spent before the send. SYNTHETIC only;
//! loopback only.
mod common;

use std::sync::{Arc, Mutex};

use common::*;
use rustev_contract::Document;
use rustev_contract::remote::{Batching, InferRequest, RemoteCode};
use rustev_contract::run::Charge;
use rustev_contract::time::DurationMs;
use rustev_core::seams::{
    AdapterFailure, BatchAttemptCall, BatchMemberCall, CallContext, CancelSignal, DecisionBackend,
    RemoteEnd,
};
use rustev_remote_http::client::{RemoteClient, SetupError};
use rustev_remote_http::taxonomy::code_of_detail;

/// A server offering batches of at most `max_items`, and the item count of
/// every inference request it received.
async fn counting(max_items: u32) -> (CannedServer, Arc<Mutex<Vec<usize>>>) {
    let counts = Arc::new(Mutex::new(vec![]));
    let seen = counts.clone();
    let mut t = terms();
    t.batching = Batching::SharedState { max_items };
    let srv = canned_backend(linear_head(), t, move |req| {
        seen.lock()
            .unwrap()
            .push(InferRequest::parse(req).unwrap().items.len());
        let out = serde_json::to_value(support_output("support.topic")).unwrap();
        ok_json(&infer_answer(
            req,
            &linear_head(),
            serde_json::json!({ "output": out }),
        ))
    })
    .await;
    (srv, counts)
}

async fn dispatching(srv: &CannedServer, max_members: u32) -> RemoteClient {
    let mut cfg = client_config(&srv.url(), "synthetic-linear-head");
    cfg.batch_dispatch = Some(max_members);
    connect(cfg).await.0
}

/// A batch with one member for each remaining budget.
fn batch(id: &str, remaining_ms: &[u64]) -> BatchAttemptCall {
    BatchAttemptCall {
        batch_id: id.into(),
        cancel: CancelSignal::new(),
        members: remaining_ms
            .iter()
            .enumerate()
            .map(|(i, ms)| BatchMemberCall {
                projection: topic_projection(),
                attempt_id: format!("{id}/{i}"),
                cancel: CancelSignal::new(),
                cx: CallContext {
                    remaining_ms: DurationMs(*ms),
                    trace_id: "SYNTHETIC-decision".into(),
                    principal_handle: vec![],
                },
            })
            .collect(),
    }
}

/// 3.1: a batch has at most the smaller of the binding's bound and the
/// endpoint's; a larger one is refused before any byte.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_batch_holds_at_most_the_smaller_of_the_two_bounds() {
    for (offered, bound) in [(2, 10), (10, 2)] {
        let (srv, counts) = counting(offered).await;
        let c = dispatching(&srv, bound).await;
        let over = c.infer_batch(batch("over", &[20_000; 3])).await;
        let (class, detail) = over.result.unwrap_err();
        assert_eq!(class, AdapterFailure::Permanent);
        assert_eq!(code_of_detail(&detail), Some(RemoteCode::Capability));
        assert_eq!(
            (over.charge, over.remote),
            (Charge::Observed { units: 0 }, RemoteEnd::Finished)
        );
        assert!(counts.lock().unwrap().is_empty(), "nothing was sent");
        let within = c.infer_batch(batch("within", &[20_000; 2])).await;
        assert!(within.result.unwrap().iter().all(|m| m.result.is_ok()));
        assert_eq!(*counts.lock().unwrap(), [2]);
    }
}

/// 3.3: a binding accepts batches of 2 to 32 members.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_binding_takes_a_member_bound_from_2_to_32() {
    let (srv, _) = counting(32).await;
    for (bound, accepted) in [(1, false), (2, true), (32, true), (33, false)] {
        let mut cfg = client_config(&srv.url(), "synthetic-linear-head");
        cfg.batch_dispatch = Some(bound);
        match RemoteClient::connect(cfg, Arc::new(KeepExchanges::default())).await {
            Ok(_) => assert!(accepted, "{bound}"),
            Err(SetupError::Config(_)) => assert!(!accepted, "{bound}"),
            Err(e) => panic!("{bound}: {e}"),
        }
    }
}

/// 3.3: a member whose budget is spent before the first request byte is
/// removed and answered unsent; its sibling is sent and keeps its result.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_member_expired_before_the_send_is_removed_and_its_sibling_is_sent() {
    let (srv, counts) = counting(4).await;
    let c = dispatching(&srv, 4).await;
    let report = c.infer_batch(batch("mixed", &[0, 20_000])).await;
    let members = report.result.unwrap();
    assert_eq!(*counts.lock().unwrap(), [1]);
    assert_eq!(members[0].attempt_id, "mixed/0");
    let (_, detail) = members[0].result.clone().unwrap_err();
    assert_eq!(code_of_detail(&detail), Some(RemoteCode::Cancelled));
    assert_eq!(members[1].attempt_id, "mixed/1");
    assert_eq!(members[1].result, Ok(support_output("support.topic")));
    assert_eq!(report.charge, Charge::Observed { units: 1 });
}
