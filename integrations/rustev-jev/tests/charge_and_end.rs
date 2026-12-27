//! Spec 012, 3.6.4 and spec 009, 3.4 and 3.6: what a refusal's stated cost
//! establishes, and what becomes of a result determined before the signal.
//! SYNTHETIC only; nothing leaves 127.0.0.1.

mod common;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::*;
use rustev_contract::remote::ExchangeRecord;
use rustev_contract::run::Charge;
use rustev_core::seams::{CancelAck, CancelSignal, RemoteEnd};
use rustev_jev::adapter::JevBackend;
use rustev_jev::binding::JevBinding;
use rustev_jev::exchange::{ExchangeSink, ReconciliationOffer, RetainedBytes};
use rustev_jev::spend::{BudgetKind, SetClock, SpendJournal};
use serde_json::json;

/// A refusal that states a cost with no value in the deployment's units is
/// charged `unknown`, and its reservation stays liability, also where the
/// host declares that refusals are not charged. One that states no cost is
/// then free, and a readable cost is charged as stated.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refusal_with_an_unusable_cost_is_charged_unknown() {
    let huge = "9".repeat(30);
    for (name, cost, expected) in [
        ("none", None, Charge::Observed { units: 0 }),
        (
            "stated",
            Some("0.000000042".to_string()),
            Charge::Observed { units: 42 },
        ),
        ("malformed", Some("SYNTHETIC".to_string()), Charge::Unknown),
        ("too-large", Some(huge), Charge::Unknown),
    ] {
        let g = gateway(move |_| {
            Canned::Reply(
                429,
                vec![],
                serde_json::to_vec(&json!({
                    "error": {"type": "rate_limit_exceeded"},
                    "providerMetadata": metadata(cost.as_deref()),
                }))
                .unwrap(),
            )
        })
        .await;
        let dir =
            std::env::temp_dir().join(format!("rustev-jev-charge-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let journal = SpendJournal::open(
            dir.join("journal.jsonl"),
            BudgetKind::Testing,
            Arc::new(SetClock::new(1_789_430_400_000)),
        )
        .unwrap();
        let mut cfg = config(&g.url(), JevBinding::gateway());
        cfg.cost.refusals_charged = false;
        let (b, sink) = adapter_with(cfg, Some(journal.clone()));
        let p = boolean_projection();
        let r = call(&b, "refused/1", &p, 5_000, &CancelSignal::new()).await;
        assert_eq!(code(&r), "rate_limited", "{name}");
        assert_eq!(r.charge, expected, "{name}");
        assert_eq!(sink.records()[0].members[0].charge, expected, "{name}");
        let s = journal.summary();
        let settled = match expected {
            Charge::Observed { units } => (units, 0),
            _ => (0, b.estimate(&p)),
        };
        assert_eq!((s.observed, s.liability), settled, "{name}");
        std::fs::remove_dir_all(&dir).unwrap();
    }
    assert_loopback_only();
}

/// 3.6.4 for a refusal: `observed` from a readable cost, else `estimated`
/// from usage, else `unknown` when a cost was stated. The host's declaration
/// about refusals decides only for one that states neither.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refusal_is_charged_from_its_cost_then_its_usage() {
    // 100 input tokens at 42 units; output has no price.
    let usage = json!({"inputTokens": 100, "outputTokens": 10});
    let estimated = Charge::Estimated { units: 4_200 };
    let free = Charge::Observed { units: 0 };
    for (name, cost, usage, charged, uncharged) in [
        ("usage", None, Some(&usage), estimated, estimated),
        (
            "text and usage",
            Some(json!("SYNTHETIC")),
            Some(&usage),
            estimated,
            estimated,
        ),
        (
            "number and usage",
            Some(json!(0.5)),
            Some(&usage),
            estimated,
            estimated,
        ),
        (
            "number",
            Some(json!(0.5)),
            None,
            Charge::Unknown,
            Charge::Unknown,
        ),
        (
            "cost and usage",
            Some(json!("0.000000042")),
            Some(&usage),
            Charge::Observed { units: 42 },
            Charge::Observed { units: 42 },
        ),
        ("null", Some(json!(null)), None, Charge::Unknown, free),
        ("neither", None, None, Charge::Unknown, free),
    ] {
        let mut body = json!({
            "error": {"type": "rate_limit_exceeded"},
            "providerMetadata": metadata(None),
        });
        if let Some(c) = &cost {
            body["providerMetadata"]["gateway"]["cost"] = c.clone();
        }
        if let Some(u) = usage {
            body["usage"] = u.clone();
        }
        let g =
            gateway(move |_| Canned::Reply(429, vec![], serde_json::to_vec(&body).unwrap())).await;
        for (refusals_charged, expected) in [(true, charged), (false, uncharged)] {
            let mut cfg = config(&g.url(), JevBinding::gateway());
            cfg.cost.refusals_charged = refusals_charged;
            let (b, sink) = adapter_with(cfg, None);
            let p = boolean_projection();
            let r = call(&b, "refused/1", &p, 5_000, &CancelSignal::new()).await;
            assert_eq!(code(&r), "rate_limited", "{name}");
            assert_eq!(r.charge, expected, "{name}, {refusals_charged}");
            let record = &sink.records()[0];
            assert_eq!(record.members[0].charge, expected, "{name}");
            if matches!(cost, Some(serde_json::Value::Number(_))) {
                assert_eq!(record.reported_cost, None, "{name}");
                assert_eq!(record.provider_extras["gateway.cost"], "0.5", "{name}");
            }
        }
    }
    assert_loopback_only();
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
        let until = Instant::now() + LONG / 2;
        while !self.release.load(Ordering::SeqCst) {
            assert!(Instant::now() < until, "never let go");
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

/// An adapter with `sink` over a fake Gateway that charges 42 units.
async fn held(sink: &Arc<HoldingSink>) -> (FakeGateway, JevBackend) {
    let g = auto_gateway(Some("0.000000042")).await;
    let b = JevBackend::new(config(&g.url(), JevBinding::gateway()), sink.clone(), None).unwrap();
    (g, b)
}

/// A result determined before the signal is the attempt's result (spec 003,
/// 3.3.4): the attempt supplies it, with the charge its record lists, once
/// the sink has the record.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_result_ready_before_the_signal_is_supplied_as_recorded() {
    let sink = Arc::new(HoldingSink::default());
    let (_g, b) = held(&sink).await;
    let holding = sink.clone();
    // The signal is up for a while before the sink lets the record go.
    let letting_go = std::thread::spawn(move || {
        while !holding.signal.is_raised() {
            std::thread::sleep(Duration::from_millis(2));
        }
        std::thread::sleep(Duration::from_millis(300));
        holding.release.store(true, Ordering::SeqCst);
    });
    let r = call(&b, "ready/1", &boolean_projection(), 20_000, &sink.signal).await;
    let after_the_sink = sink.left.load(Ordering::SeqCst);
    letting_go.join().unwrap();
    assert!(r.result.is_ok(), "{r:?}");
    assert_eq!(
        (r.charge, r.cancel, r.remote),
        (
            Charge::Observed { units: 42 },
            CancelAck::NotRequested,
            RemoteEnd::Finished
        )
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
/// never receives the result; its final charge is offered (spec 009, 3.4.4).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_final_charge_no_caller_waits_for_is_offered() {
    let sink = Arc::new(HoldingSink::default());
    let (_g, b) = held(&sink).await;
    let projection = boolean_projection();
    let early = {
        let attempt = call(&b, "left/1", &projection, 20_000, &sink.signal);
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
        ("left/1", 42)
    );
}
