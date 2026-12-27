//! Spec 009 rules a conforming peer never exercises: what the client does
//! with an answer, a description or a size the server here would not send,
//! and what the server does with a request the client here would not send.
//! SYNTHETIC only; nothing leaves 127.0.0.1.

mod common;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::*;
use rustev_contract::Identified;
use rustev_contract::remote::{
    Batching, CancelSupport, Disclosure, ExchangeRecord, InferItem, InferRequest, InferResponse,
    ItemResult, RemoteCode, RemoteTerms, ServedTerms,
};
use rustev_contract::run::{Charge, CostBound, CostModel};
use rustev_contract::{Document, schema};
use rustev_core::seams::{
    AdapterFailure, AttemptReport, CancelAck, CancelSignal, DecisionBackend, RemoteEnd,
};
use rustev_remote_http::budget::Budget;
use rustev_remote_http::client::{RemoteClient, SetupError};
use rustev_remote_http::cost::UnitRate;
use rustev_remote_http::exchange::{ExchangeSink, ReconciliationOffer, RetainedBytes};
use rustev_remote_http::http::{Endpoint, HttpPool, HttpReply, HttpTransport};
use rustev_remote_http::pool::{OnExhaustion, PoolPolicy};
use rustev_remote_http::server::{INFER_PATH, ServerConfig, ServerHandle};
use rustev_remote_http::taxonomy::code_of_detail;
use rustev_remote_http::wire::SentTracker;
use serde_json::{Value as Json, json};

const O0: Charge = Charge::Observed { units: 0 };
const O1: Charge = Charge::Observed { units: 1 };

fn failure(r: &AttemptReport) -> (AdapterFailure, Option<RemoteCode>, &str) {
    let (class, detail) = r.result.as_ref().expect_err("no output is supplied");
    (*class, code_of_detail(detail), detail)
}

fn good_result() -> Json {
    serde_json::to_value(ItemResult::Output(support_output("support.topic"))).unwrap()
}

async fn topic_call(c: &RemoteClient, id: &str) -> AttemptReport {
    call(c, id, &topic_projection(), 10_000, &CancelSignal::new()).await
}

// ---------------------------------------------------------------------------
// The client against answers and descriptions of a canned remote side.

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn privacy_options_are_sent_on_every_request() {
    // 3.8.2: what the record calls requested was in the request.
    let seen = Arc::new(Mutex::new(vec![]));
    let s2 = seen.clone();
    let mut t = terms();
    t.privacy = vec!["no_retention".into()];
    let srv = canned_backend(linear_head(), t, move |body| {
        s2.lock()
            .unwrap()
            .push(InferRequest::parse(body).unwrap().privacy);
        ok_json(&infer_answer(body, &linear_head(), good_result()))
    })
    .await;
    let mut cfg = client_config(&srv.url(), "synthetic-linear-head");
    cfg.privacy.insert("no_retention".into(), "true".into());
    let sent = cfg.privacy.clone();
    let (c, _) = connect(cfg).await;
    for id in ["p/1", "p/2"] {
        assert!(topic_call(&c, id).await.result.is_ok());
    }
    assert_eq!(*seen.lock().unwrap(), vec![sent.clone(), sent]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_answer_that_establishes_no_end_is_never_finished_or_priced() {
    // 3.6 and spec 013, 3.1: `in_progress` keeps its charge unknown even
    // when the exchange reports one, and `cancelled` without a request is a
    // remote error, not this adapter's own cancellation.
    let cases = [
        (json!("in_progress"), json!({"observed": {"units": 1}})),
        (
            json!({"failure": {"code": "cancelled", "detail": "SYNTHETIC"}}),
            json!("unknown"),
        ),
    ];
    for (result, charge) in cases {
        let answer = result.clone();
        let srv = canned_backend(linear_head(), terms(), move |body| {
            let mut v = infer_answer(body, &linear_head(), answer.clone());
            v["charge"] = charge.clone();
            ok_json(&v)
        })
        .await;
        let (c, _) = connect(client_config(&srv.url(), "synthetic-linear-head")).await;
        let r = topic_call(&c, "e/1").await;
        let (class, code, _) = failure(&r);
        assert_eq!(
            (class, code, r.charge, r.remote),
            (
                AdapterFailure::Transient,
                Some(RemoteCode::RemoteError),
                Charge::Unknown,
                RemoteEnd::PossiblyContinuing
            ),
            "{result}"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_body_of_undeclared_length_is_cut_off_at_the_response_maximum() {
    // 3.5.1: the bound holds while reading, on a fresh and on a pooled
    // connection. The answer is well formed apart from its size.
    let srv = canned_backend(linear_head(), terms(), |body| {
        let v = infer_answer(body, &linear_head(), good_result());
        let mut bytes = serde_json::to_vec(&v).unwrap();
        bytes.resize(5_000, b' ');
        Canned::Reply(200, vec![("transfer-encoding", "chunked".into())], bytes)
    })
    .await;
    for pooled in [false, true] {
        let mut cfg = client_config(&srv.url(), "synthetic-linear-head");
        cfg.pool = pooled.then(|| {
            HttpPool::new(PoolPolicy {
                max_connections: 1,
                max_per_origin: 1,
                max_streams: 1,
                max_idle: 1,
                idle_lifetime_ms: 60_000,
                max_lifetime_ms: 60_000,
                max_uses: 10,
                on_exhaustion: OnExhaustion::Refuse,
            })
            .unwrap()
        });
        let (c, _) = connect(cfg).await;
        let r = topic_call(&c, "o/1").await;
        let (class, code, detail) = failure(&r);
        assert_eq!(
            (class, code),
            (
                AdapterFailure::Permanent,
                Some(RemoteCode::MalformedResponse)
            ),
            "pooled: {pooled}"
        );
        assert!(detail.contains("4096"), "pooled: {pooled}: {detail}");
        assert_eq!(
            (r.charge, r.remote),
            (Charge::Unknown, RemoteEnd::PossiblyContinuing)
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_request_over_the_negotiated_size_is_never_sent() {
    // 3.2.4: the adapter enforces the terms' request maximum.
    let mut t = terms();
    t.max_request_bytes = 100;
    let srv = canned_backend(linear_head(), t, |body| {
        ok_json(&infer_answer(body, &linear_head(), good_result()))
    })
    .await;
    let (c, _) = connect(client_config(&srv.url(), "synthetic-linear-head")).await;
    let r = topic_call(&c, "s/1").await;
    let (class, code, _) = failure(&r);
    assert_eq!(
        (class, code),
        (AdapterFailure::Permanent, Some(RemoteCode::Capability))
    );
    assert_eq!((r.charge, r.remote), (O0, RemoteEnd::Finished));
    assert_eq!(srv.hits.load(Ordering::SeqCst), 1, "only the describe");
}

async fn connect_error(describe: Vec<u8>) -> Option<SetupError> {
    let srv = canned(move |_, _| Canned::Reply(200, vec![], describe.clone())).await;
    let cfg = client_config(&srv.url(), "synthetic-linear-head");
    RemoteClient::connect(cfg, Arc::new(KeepExchanges::default()))
        .await
        .err()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unusable_terms_and_a_wrong_descriptor_identity_are_refused_at_setup() {
    // 3.2.4 and 3.7: a pinned disclosure names its identity, and only a
    // pinned one does; limits are usable.
    let served = |disclosure, identity: Option<&str>| RemoteTerms {
        served: ServedTerms {
            disclosure,
            identity: identity.map(Into::into),
        },
        ..terms()
    };
    let refused = [
        served(Disclosure::Pinned, None),
        served(Disclosure::Reported, Some("synthetic-model@1")),
        served(Disclosure::Unknown, Some("synthetic-model@1")),
        RemoteTerms {
            max_request_bytes: 0,
            ..terms()
        },
        RemoteTerms {
            max_response_bytes: 0,
            ..terms()
        },
        RemoteTerms {
            batching: Batching::SharedState { max_items: 0 },
            ..terms()
        },
    ];
    for t in refused {
        let e = connect_error(describe_body(&linear_head(), t.clone())).await;
        assert!(matches!(e, Some(SetupError::Terms(_))), "{t:?}: {e:?}");
    }
    assert_eq!(
        connect_error(describe_body(&linear_head(), terms())).await,
        None
    );
    // 3.10.1: the stated identity is the described descriptor's.
    let mut other = linear_head();
    other.artifact = artifact('f');
    let mut v: Json = serde_json::from_slice(&describe_body(&linear_head(), terms())).unwrap();
    v["backends"][0]["descriptor_id"] = json!(other.id().unwrap());
    let e = connect_error(serde_json::to_vec(&v).unwrap()).await;
    assert!(matches!(e, Some(SetupError::Identity(_))), "{e:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_binding_holds_the_remote_identity_and_the_request_limits() {
    // 3.2.3: a client of another remote artifact, or under other limits, is
    // another adapter. The served terms are `unknown`, so they add nothing.
    let mut other = linear_head();
    other.artifact = artifact('f');
    let limits = |request, response| RemoteTerms {
        max_request_bytes: request,
        max_response_bytes: response,
        ..terms()
    };
    let mut bindings = vec![];
    for (d, t) in [
        (linear_head(), limits(65_536, 4_096)),
        (other, limits(65_536, 4_096)),
        (linear_head(), limits(65_535, 4_096)),
        (linear_head(), limits(65_536, 4_095)),
    ] {
        let srv = canned_backend(d, t, |_| Canned::HangUp).await;
        let (c, _) = connect(client_config(&srv.url(), "synthetic-linear-head")).await;
        assert!(
            !bindings.contains(c.binding()),
            "variant {}",
            bindings.len()
        );
        bindings.push(c.binding().clone());
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cost_is_bounded_only_when_the_remote_side_enforces_the_maximum() {
    // 3.8.1, as the client reads the terms.
    for (cost, model) in [
        (CostBound::Bounded { max_units: 3 }, CostModel::Bounded),
        (CostBound::Estimated { units: 3 }, CostModel::Estimated),
        (CostBound::Unknown, CostModel::Unknown),
    ] {
        let t = RemoteTerms { cost, ..terms() };
        let srv = canned_backend(linear_head(), t, |_| Canned::HangUp).await;
        let (c, _) = connect(client_config(&srv.url(), "synthetic-linear-head")).await;
        assert_eq!((c.cost_model(), c.cost_bound(b"{}")), (model, cost));
    }
    // As the server states them for a hosted backend: a maximum the backend
    // does not enforce is an estimate.
    for (model, cost) in [
        (CostModel::Bounded, CostBound::Bounded { max_units: 3 }),
        (CostModel::Estimated, CostBound::Estimated { units: 3 }),
        (CostModel::Unknown, CostBound::Unknown),
    ] {
        let s = scripted_head(|c| ok(c.task(), 1))
            .with_cost(model, CostBound::Bounded { max_units: 3 });
        let (_server, h) = serve(ServerConfig::default(), vec![hosted(Handle(s))]).await;
        let (c, _) = connect(client_config(&h.url(), "synthetic-linear-head")).await;
        assert_eq!(c.terms().cost, cost, "{model:?}");
    }
}

// ---------------------------------------------------------------------------
// The server against requests this client never builds.

async fn post_infer(url: &str, budget_ms: u64, items: &[(&str, Vec<u8>)]) -> HttpReply {
    let d = linear_head();
    let body = InferRequest {
        schema: schema::REMOTE_INFER.into(),
        version: 1,
        backend_id: d.backend_id.clone(),
        descriptor: d.id().unwrap(),
        artifact: d.artifact.clone(),
        budget_ms,
        trace_id: "SYNTHETIC".into(),
        privacy: Default::default(),
        items: items
            .iter()
            .map(|(id, p)| InferItem {
                attempt_id: id.to_string(),
                projection: String::from_utf8(p.clone()).unwrap(),
            })
            .collect(),
        principal: None,
    }
    .canonical()
    .unwrap();
    HttpTransport::new(Endpoint::parse(url).unwrap(), None, None, None)
        .unwrap()
        .post(
            INFER_PATH,
            body,
            1 << 20,
            &Budget::from_ms(20_000),
            &SentTracker::new(),
        )
        .await
        .unwrap()
}

/// The failure code of every item of a 200 answer, and its charge.
fn item_codes(reply: &HttpReply) -> (Vec<Option<RemoteCode>>, Charge) {
    assert_eq!(reply.status, 200);
    let r = InferResponse::parse(&reply.body).unwrap();
    let codes = r.items.iter().map(|i| match &i.result {
        ItemResult::Failure { code, .. } => Some(*code),
        _ => None,
    });
    (codes.collect(), r.charge)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_server_starts_no_work_for_an_expired_budget() {
    // 3.4.1: told zero, it answers `remote_deadline` and runs nothing.
    let s = scripted_head(|c| ok(c.task(), 1));
    let (server, h) = serve(ServerConfig::default(), vec![hosted(Handle(s.clone()))]).await;
    let reply = post_infer(&h.url(), 0, &[("z/1", topic_projection())]).await;
    assert_eq!(
        item_codes(&reply),
        (vec![Some(RemoteCode::RemoteDeadline)], O0)
    );
    assert_eq!((server.dispatched(), s.dispatched().len()), (0, 0));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_server_refuses_items_that_may_not_share_a_request() {
    // 3.10.4: several items only under shared-state terms and their bound,
    // only for one state; 3.3.2: an attempt id names one item.
    let config = |batching| ServerConfig {
        batching,
        ..ServerConfig::default()
    };
    let shared = Batching::SharedState { max_items: 2 };
    let a = topic_projection();
    let b = projection("support.topic", &["other"], json!({"text": "SYNTHETIC b"}));
    let two = [("m/1", a.clone()), ("m/2", a.clone())];
    let three = [("m/1", a.clone()), ("m/2", a.clone()), ("m/3", a.clone())];
    let s = scripted_head(|c| ok(c.task(), 1));
    let (off, off_h) = serve(config(Batching::None), vec![hosted(Handle(s.clone()))]).await;
    let (on, on_h) = serve(config(shared), vec![hosted(Handle(s))]).await;
    let capability = Some(RemoteCode::Capability);
    let reply = post_infer(&off_h.url(), 5_000, &two).await;
    assert_eq!(item_codes(&reply), (vec![capability; 2], O0));
    let reply = post_infer(&on_h.url(), 5_000, &three).await;
    assert_eq!(item_codes(&reply), (vec![capability; 3], O0));
    let mixed = [("m/1", a.clone()), ("m/2", b)];
    assert_eq!(post_infer(&on_h.url(), 5_000, &mixed).await.status, 422);
    let twice = [("m/1", a.clone()), ("m/1", a)];
    assert_eq!(post_infer(&on_h.url(), 5_000, &twice).await.status, 400);
    assert_eq!((off.dispatched(), on.dispatched()), (0, 0));
    // The same two items are served where the terms allow them.
    let reply = post_infer(&on_h.url(), 5_000, &two).await;
    assert_eq!(item_codes(&reply).0, vec![None; 2]);
    assert_eq!(on.dispatched(), 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_full_idempotency_memory_refuses_and_forgets_nothing() {
    // 3.3.2: within the window an attempt id never runs twice, so a server
    // out of room refuses a new id instead of dropping a remembered one.
    let config = ServerConfig {
        max_remembered: 1,
        ..ServerConfig::default()
    };
    let s = scripted_head(|c| ok(c.task(), 1));
    let (server, h) = serve(config, vec![hosted(Handle(s))]).await;
    let (first, _) = connect(client_config(&h.url(), "synthetic-linear-head")).await;
    let (again, _) = connect(client_config(&h.url(), "synthetic-linear-head")).await;
    let ran = topic_call(&first, "i/1").await;
    assert_eq!(ran.charge, O1);
    let r = topic_call(&first, "i/2").await;
    assert_eq!(failure(&r).1, Some(RemoteCode::Overloaded));
    assert_eq!(topic_call(&again, "i/1").await.result, ran.result);
    assert_eq!(server.dispatched(), 1);
}

/// A sink that raises `signal` when a record arrives and holds the record
/// until it is let go. It blocks its thread, so nothing here waits on a
/// tokio timer while it holds one.
#[derive(Default)]
struct HoldingSink {
    signal: CancelSignal,
    entered: tokio::sync::Notify,
    release: AtomicBool,
    left: AtomicBool,
    records: Mutex<Vec<ExchangeRecord>>,
    offers: Mutex<Vec<ReconciliationOffer>>,
}

impl ExchangeSink for HoldingSink {
    fn deliver(&self, r: &ExchangeRecord, _: Option<&RetainedBytes>) -> Result<(), String> {
        self.records.lock().unwrap().push(r.clone());
        self.signal.raise();
        self.entered.notify_one();
        let until = std::time::Instant::now() + LONG / 2;
        while !self.release.load(Ordering::SeqCst) {
            assert!(std::time::Instant::now() < until, "never let go");
            std::thread::sleep(Duration::from_millis(2));
        }
        self.left.store(true, Ordering::SeqCst);
        Ok(())
    }

    fn offer(&self, o: &ReconciliationOffer) -> Result<(), String> {
        self.offers.lock().unwrap().push(o.clone());
        Ok(())
    }
}

/// A client with `sink` over a hosted head that charges 1 unit; the handle
/// keeps the server up.
async fn held(sink: &Arc<HoldingSink>) -> (ServerHandle, RemoteClient) {
    let s = scripted_head(|c| ok(c.task(), 1));
    let (_, h) = serve(ServerConfig::default(), vec![hosted(Handle(s))]).await;
    let c = RemoteClient::connect(
        client_config(&h.url(), "synthetic-linear-head"),
        sink.clone(),
    )
    .await
    .unwrap();
    (h, c)
}

/// A result determined before the signal is the attempt's result (spec 003,
/// 3.3.4): the attempt supplies it, with the charge its record lists, once
/// the sink has the record.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_result_ready_before_the_signal_is_supplied_as_recorded() {
    let sink = Arc::new(HoldingSink::default());
    let (_server, c) = held(&sink).await;
    let holding = sink.clone();
    // The signal is up for a while before the sink lets the record go.
    let letting_go = std::thread::spawn(move || {
        while !holding.signal.is_raised() {
            std::thread::sleep(Duration::from_millis(2));
        }
        std::thread::sleep(Duration::from_millis(300));
        holding.release.store(true, Ordering::SeqCst);
    });
    let r = call(&c, "ready/1", &topic_projection(), 20_000, &sink.signal).await;
    let after_the_sink = sink.left.load(Ordering::SeqCst);
    letting_go.join().unwrap();
    assert!(r.result.is_ok(), "{r:?}");
    assert_eq!(
        (r.charge, r.cancel, r.remote),
        (O1, CancelAck::NotRequested, RemoteEnd::Finished)
    );
    assert!(after_the_sink, "answered before the sink");
    let recorded = sink.records.lock().unwrap()[0].members[0].charge;
    assert_eq!(recorded, r.charge);
    assert!(
        sink.offers.lock().unwrap().is_empty(),
        "supplied, so not offered"
    );
}

/// A caller that stops waiting while the record is on its way to the sink
/// never receives the result; its final charge is offered (3.4.4).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_final_charge_no_caller_waits_for_is_offered() {
    let sink = Arc::new(HoldingSink::default());
    let (_server, c) = held(&sink).await;
    let projection = topic_projection();
    let early = {
        let attempt = call(&c, "left/1", &projection, 20_000, &sink.signal);
        tokio::pin!(attempt);
        tokio::select! {
            biased;
            r = &mut attempt => Some(r),
            _ = sink.entered.notified() => {
                // As the runtime does: the signal is up, poll once more, and
                // stop waiting.
                tokio::select! {
                    biased;
                    r = &mut attempt => Some(r),
                    _ = std::future::ready(()) => None,
                }
            }
        }
    };
    sink.release.store(true, Ordering::SeqCst);
    assert!(early.is_none(), "answered before the sink: {early:?}");
    wait_until(|| !sink.offers.lock().unwrap().is_empty()).await;
    let offers = sink.offers.lock().unwrap().clone();
    assert_eq!(offers.len(), 1);
    assert_eq!(
        (offers[0].attempt_id.as_str(), offers[0].observed_units),
        ("left/1", 1)
    );
}

// ---------------------------------------------------------------------------
// Charges stated as unknown, and what a cancel answer establishes
// ---------------------------------------------------------------------------

/// A refusal whose charge the hosted backend states as unknown stays
/// unknown, also when refusals are documented as not charged (3.6).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refusal_that_states_an_unknown_charge_stays_unknown() {
    for (class, detail, code) in [
        (
            AdapterFailure::Permanent,
            "SYNTHETIC",
            RemoteCode::MalformedRequest,
        ),
        (
            AdapterFailure::Overloaded,
            "SYNTHETIC",
            RemoteCode::Overloaded,
        ),
        (
            AdapterFailure::Overloaded,
            "remote:rate_limited: SYNTHETIC",
            RemoteCode::RateLimited,
        ),
    ] {
        let s = scripted_head(move |_| Answer::Fail(class, detail.into(), Charge::Unknown));
        let (_srv, h) = serve(ServerConfig::default(), vec![hosted(Handle(s))]).await;
        let (c, _) = connect(client_config(&h.url(), "synthetic-linear-head")).await;
        let r = topic_call(&c, "unknown/1").await;
        let got = failure(&r);
        assert_eq!((got.0, got.1), (class, Some(code)));
        assert_eq!(r.charge, Charge::Unknown, "{code:?}");
    }
}

/// A stated charge that has no value in the deployment's units is unknown,
/// for a refusal as for any other answer (3.6).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refusal_charge_that_cannot_be_converted_is_unknown() {
    for (units, expected) in [
        (3, Charge::Observed { units: 6 }),
        (u64::MAX, Charge::Unknown),
    ] {
        let srv = canned_backend(linear_head(), terms(), move |body| {
            let mut v = infer_answer(
                body,
                &linear_head(),
                json!({"failure": {"code": "capability", "detail": "SYNTHETIC"}}),
            );
            v["charge"] = json!({"observed": {"units": units}});
            ok_json(&v)
        })
        .await;
        let mut cfg = client_config(&srv.url(), "synthetic-linear-head");
        cfg.unit_rate = UnitRate::parse("2").unwrap();
        let (c, _) = connect(cfg).await;
        let r = topic_call(&c, "convert/1").await;
        assert_eq!(failure(&r).1, Some(RemoteCode::Capability));
        assert_eq!(r.charge, expected, "{units}");
    }
}

/// A remote side that never answers infer, and answers each cancel `stopped`
/// for `units` under protocol `version`.
async fn stopping(support: CancelSupport, version: u32, units: u64) -> CannedServer {
    let describe = describe_body(
        &linear_head(),
        RemoteTerms {
            cancellation: support,
            ..terms()
        },
    );
    canned(move |path, body| match path {
        "/rustev/remote/1/describe" => Canned::Reply(200, vec![], describe.clone()),
        "/rustev/remote/1/cancel" => {
            let req: Json = serde_json::from_slice(body).unwrap();
            ok_json(
                &json!({"schema": "rustev.remote-cancel/1", "version": version,
                "answers": [{"attempt_id": req["attempt_ids"][0],
                    "answer": {"stopped": {"charge": {"observed": {"units": units}}}}}]}),
            )
        }
        _ => Canned::Hang,
    })
    .await
}

/// Call `c` and raise the signal once the infer request reached `srv`.
async fn cancelled_call(c: &RemoteClient, srv: &CannedServer) -> AttemptReport {
    let signal = CancelSignal::new();
    let (raised, hits) = (signal.clone(), srv.hits.clone());
    tokio::spawn(async move {
        wait_until(|| hits.load(Ordering::SeqCst) >= 2).await;
        raised.raise();
    });
    call(c, "stop/1", &topic_projection(), 2_000, &signal).await
}

/// A `stopped` answer that comes after the attempt reported is offered for
/// reconciliation under `confirmed` cancellation, and never under
/// `best_effort`, whose answer establishes no final charge (3.4.3).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_a_confirmed_stop_is_offered_for_reconciliation() {
    for (support, offered) in [
        (CancelSupport::Confirmed, vec![4]),
        (CancelSupport::BestEffort, vec![]),
    ] {
        let srv = stopping(support, 1, 4).await;
        let mut cfg = client_config(&srv.url(), "synthetic-linear-head");
        cfg.await_cancel_confirmation = false;
        let (c, sink) = connect(cfg).await;
        let r = cancelled_call(&c, &srv).await;
        assert_eq!(
            (r.cancel, r.charge),
            (CancelAck::Unconfirmed, Charge::Unknown)
        );
        // The cancel is sent under either declaration.
        wait_until(|| srv.hits.load(Ordering::SeqCst) >= 3).await;
        sink.until_records(1).await;
        // The task that reads the cancel answer keeps the client's sink; once
        // only this test holds it, the answer has been read and acted on.
        drop(c);
        wait_until(|| Arc::strong_count(&sink) == 1).await;
        let units: Vec<u64> = sink.offers().iter().map(|o| o.observed_units).collect();
        assert_eq!(units, offered, "{support:?}");
    }
}

/// A cancel answer that names another protocol version than the negotiated
/// one is refused as `identity_mismatch` and confirms nothing (3.4.3).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_cancel_answer_of_another_version_is_refused_by_name() {
    for (version, ack, charge) in [
        (1, CancelAck::Stopped, O1),
        (2, CancelAck::Unconfirmed, Charge::Unknown),
    ] {
        let srv = stopping(CancelSupport::Confirmed, version, 1).await;
        let mut cfg = client_config(&srv.url(), "synthetic-linear-head");
        cfg.await_cancel_confirmation = true;
        let (c, sink) = connect(cfg).await;
        let r = cancelled_call(&c, &srv).await;
        assert_eq!((r.cancel, r.charge), (ack, charge), "version {version}");
        let (class, code, detail) = failure(&r);
        assert_eq!(
            (class, code),
            (AdapterFailure::Cancelled, Some(RemoteCode::Cancelled))
        );
        assert_eq!(
            detail.contains("identity_mismatch: protocol version 2 where 1 was negotiated"),
            version == 2,
            "{detail}"
        );
        assert!(sink.offers().is_empty());
    }
}

/// A hosted report whose work may go on reaches the caller as such: possibly
/// continuing, with an unknown charge whatever the report priced (spec 013,
/// 3.2.2). It is never sent as a refusal, which would say no work was taken.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_hosted_report_that_may_continue_stays_unpriced_and_continuing() {
    use AdapterFailure::{Overloaded, Permanent, Transient};
    for (class, detail, code) in [
        (Transient, "SYNTHETIC", "remote:remote_error"),
        (
            Transient,
            "remote:remote_deadline: SYNTHETIC",
            "remote:remote_deadline",
        ),
        (
            Permanent,
            "remote:malformed_response: SYNTHETIC",
            "remote:malformed_response",
        ),
        (Permanent, "SYNTHETIC", "remote:malformed_response"),
        (Overloaded, "SYNTHETIC", "remote:remote_error"),
    ] {
        let s = scripted_head(move |_| {
            Answer::Fail(class, detail.into(), Charge::Observed { units: 5 })
        })
        .with_remote(RemoteEnd::PossiblyContinuing);
        let (_srv, h) = serve(ServerConfig::default(), vec![hosted(Handle(s))]).await;
        let (c, _) = connect(client_config(&h.url(), "synthetic-linear-head")).await;
        let r = call(&c, "go/1", &topic_projection(), 5_000, &CancelSignal::new()).await;
        assert_eq!(
            (r.charge, r.remote),
            (Charge::Unknown, RemoteEnd::PossiblyContinuing),
            "{class:?} {detail}: {r:?}"
        );
        let told = r.result.unwrap_err().1;
        assert!(told.starts_with(code), "{class:?} {detail}: {told}");
        assert!(told.contains("SYNTHETIC"), "{told}");
    }
}
