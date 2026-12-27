//! Spec 028, 3.6 to 3.9.4 and the acceptance's sink, trace-context and
//! sampling items: acknowledgement modes under every spec 003 sink policy,
//! `TeeSink`, conservation with succeeding, failing, hanging and panicking
//! exporters, the context table, the join buffer, sampling, metrics and
//! logs, and the equivalence of 3.8.6. SYNTHETIC only.

mod common;

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::run::{decide, runtime};
use common::*;
use rustev_contract::Document;
use rustev_contract::execution::FailureClass;
use rustev_contract::judgment::{Outcome, Unresolved};
use rustev_contract::redaction::{FieldOverride, RedactionPolicy};
use rustev_contract::run::{CoreEvidence, RunRecord, Termination, Transition};
use rustev_core::seams::{BoxFuture, EvidenceSink};
use rustev_otel::metrics::{MetricsSnapshot, name};
use rustev_otel::sink::{loss, ratio_sampled};
use rustev_otel::{
    AckMode, AlwaysSampleOn, BeginError, ConfigError, DecisionTelemetry, ExportError, OtelSink,
    ParentSampling, RootSampling, SeededIds, SinkClock, SinkConfig, TeeSink, TelemetryExporter,
};
use rustev_runtime::{DecideError, Delivery, SinkPolicy};

#[derive(Clone, Copy, PartialEq)]
enum Behavior {
    Succeed,
    Fail,
    Hang,
    Panic,
}

struct TestExporter {
    behavior: Mutex<Behavior>,
    trees: Mutex<Vec<DecisionTelemetry>>,
    metrics: Mutex<Vec<MetricsSnapshot>>,
    gate: tokio::sync::Semaphore,
    gated: bool,
    entered: AtomicU64,
}

impl TestExporter {
    fn new(b: Behavior) -> Arc<Self> {
        Arc::new(TestExporter {
            behavior: Mutex::new(b),
            trees: Mutex::new(vec![]),
            metrics: Mutex::new(vec![]),
            gate: tokio::sync::Semaphore::new(0),
            gated: false,
            entered: AtomicU64::new(0),
        })
    }

    fn gated() -> Arc<Self> {
        Arc::new(TestExporter {
            behavior: Mutex::new(Behavior::Succeed),
            trees: Mutex::new(vec![]),
            metrics: Mutex::new(vec![]),
            gate: tokio::sync::Semaphore::new(0),
            gated: true,
            entered: AtomicU64::new(0),
        })
    }

    fn set(&self, b: Behavior) {
        *self.behavior.lock().unwrap() = b;
    }

    fn trees(&self) -> Vec<DecisionTelemetry> {
        self.trees.lock().unwrap().clone()
    }
}

impl TelemetryExporter for TestExporter {
    fn export<'a>(
        &'a self,
        batch: &'a [DecisionTelemetry],
    ) -> BoxFuture<'a, Result<(), ExportError>> {
        Box::pin(async move {
            if self.gated {
                self.entered.fetch_add(1, Ordering::SeqCst);
                self.gate.acquire().await.unwrap().forget();
            }
            let b = *self.behavior.lock().unwrap();
            match b {
                Behavior::Succeed => {
                    self.trees.lock().unwrap().extend(batch.iter().cloned());
                    Ok(())
                }
                Behavior::Fail => Err(ExportError::Failed("refused".into())),
                Behavior::Hang => std::future::pending().await,
                Behavior::Panic => panic!("exporter panicked on purpose"),
            }
        })
    }

    fn export_metrics<'a>(
        &'a self,
        s: &'a MetricsSnapshot,
    ) -> BoxFuture<'a, Result<(), ExportError>> {
        Box::pin(async move {
            match *self.behavior.lock().unwrap() {
                Behavior::Succeed => {
                    self.metrics.lock().unwrap().push(s.clone());
                    Ok(())
                }
                _ => Err(ExportError::Failed("refused".into())),
            }
        })
    }

    fn export_logs<'a>(
        &'a self,
        _logs: &'a [rustev_otel::LogRecord],
    ) -> BoxFuture<'a, Result<(), ExportError>> {
        Box::pin(async move {
            match *self.behavior.lock().unwrap() {
                Behavior::Succeed => Ok(()),
                _ => Err(ExportError::Failed("refused".into())),
            }
        })
    }

    fn takes_logs(&self) -> bool {
        true
    }

    fn takes_metrics(&self) -> bool {
        true
    }
}

/// A manual clock for the tables' time to live.
#[derive(Default)]
struct Clock {
    ms: AtomicU64,
}

impl SinkClock for Clock {
    fn now_unix_nanos(&self) -> u64 {
        ANCHOR_NANOS + self.ms.load(Ordering::SeqCst) * 1_000_000
    }

    fn monotonic_ms(&self) -> u64 {
        self.ms.load(Ordering::SeqCst)
    }
}

fn config() -> SinkConfig {
    SinkConfig {
        key: Some(test_key()),
        export_timeout_ms: 200,
        ..SinkConfig::default()
    }
}

fn sink(c: SinkConfig, ex: Arc<TestExporter>) -> OtelSink {
    OtelSink::with_parts(
        c,
        ex,
        Arc::new(Clock::default()),
        Box::new(SeededIds::new(b"t")),
    )
    .unwrap()
}

fn sink_with_clock(c: SinkConfig, ex: Arc<TestExporter>, clock: Arc<Clock>) -> OtelSink {
    OtelSink::with_parts(c, ex, clock, Box::new(SeededIds::new(b"t"))).unwrap()
}

/// Wait until the gated exporter holds `n` exports.
async fn entered(ex: &TestExporter, n: u64) {
    for _ in 0..1000 {
        if ex.entered.load(Ordering::SeqCst) >= n {
            return;
        }
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    panic!("the exporter was never entered");
}

async fn settle(s: &OtelSink) {
    for _ in 0..1000 {
        let st = s.stats();
        if st.spans.in_flight == 0 && st.logs.in_flight == 0 {
            return;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("telemetry still in flight: {:?}", s.stats());
}

fn conserved(s: &OtelSink) {
    let st = s.stats();
    assert!(st.spans.conserved(), "{st:?}");
    assert!(st.logs.conserved(), "{st:?}");
    assert!(st.metric_exports.conserved(), "{st:?}");
}

fn digest(r: &RunRecord) -> String {
    r.record_digest().unwrap().to_string()
}

fn unresolved(mut r: RunRecord) -> RunRecord {
    if let CoreEvidence::Recorded(e) = &mut r.core {
        e.judgment.outcome = Outcome::Unresolved(Unresolved::missing(["ticket.message".into()]));
    }
    r
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn accepted_mode_receipts_name_the_record_digest_and_export() {
    let ex = TestExporter::new(Behavior::Succeed);
    let s = sink(config(), ex.clone());
    let rec = record("support");
    let receipt = s.deliver(&rec).await.unwrap();
    assert_eq!(receipt, format!("otel:accepted:{}", digest(&rec)));
    settle(&s).await;
    let st = s.stats();
    assert_eq!(st.spans.accepted, 12);
    assert_eq!(st.spans.exported, 12);
    assert_eq!(st.plan_unregistered, 1);
    conserved(&s);
    assert_eq!(ex.trees().len(), 1);
    assert!(ex.trees()[0].sampled);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn exported_mode_resolves_after_export_and_errors_on_failure() {
    let ex = TestExporter::new(Behavior::Succeed);
    let c = SinkConfig {
        ack: AckMode::Exported,
        ..config()
    };
    let s = sink(c, ex.clone());
    let rec = record("lodging");
    assert_eq!(
        s.deliver(&rec).await.unwrap(),
        format!("otel:exported:{}", digest(&rec))
    );
    assert_eq!(ex.trees().len(), 1);
    ex.set(Behavior::Fail);
    let e = s.deliver(&rec).await.unwrap_err();
    assert!(e.contains(loss::EXPORT_FAILED), "{e}");
    let st = s.stats();
    assert_eq!(st.spans.lost[loss::EXPORT_FAILED], 27);
    assert_eq!(st.decisions_lost[loss::EXPORT_FAILED], 1);
    conserved(&s);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn failing_hanging_and_panicking_exporters_are_counted_and_conserved() {
    // Only the hanging exporter needs the deadline to expire. A failing or
    // panicking export returns at once, but on a loaded runner unwinding
    // can outlast a short deadline and be counted as `export_timeout`
    // (#363), so those two run under a deadline no runner reaches.
    for (b, reason, timeout_ms) in [
        (Behavior::Fail, loss::EXPORT_FAILED, 10_000),
        (Behavior::Hang, loss::EXPORT_TIMEOUT, 200),
        (Behavior::Panic, loss::EXPORTER_PANICKED, 10_000),
    ] {
        let ex = TestExporter::new(b);
        let c = SinkConfig {
            export_timeout_ms: timeout_ms,
            ..config()
        };
        let s = sink(c, ex.clone());
        let rec = record("support");
        for _ in 0..3 {
            s.deliver(&rec).await.unwrap();
        }
        settle(&s).await;
        let st = s.stats();
        assert_eq!(st.spans.accepted, 36);
        assert_eq!(st.spans.exported, 0);
        assert_eq!(st.spans.lost.get(reason), Some(&36), "{reason}: {st:?}");
        assert_eq!(st.spans.lost.len(), 1);
        conserved(&s);
        // The worker survives: a succeeding export afterwards is counted.
        ex.set(Behavior::Succeed);
        s.deliver(&rec).await.unwrap();
        settle(&s).await;
        assert_eq!(s.stats().spans.exported, 12, "{reason}");
        conserved(&s);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_full_queue_refuses_under_accepted_and_counts_queue_full() {
    let ex = TestExporter::gated();
    let c = SinkConfig {
        max_queued_spans: 30,
        export_timeout_ms: 10_000,
        ..config()
    };
    let s = sink(c, ex.clone());
    let rec = record("support");
    // The first tree goes to the (gated) exporter; two more fill 24 of 30.
    s.deliver(&rec).await.unwrap();
    entered(&ex, 1).await;
    s.deliver(&rec).await.unwrap();
    s.deliver(&rec).await.unwrap();
    let e = s.deliver(&rec).await.unwrap_err();
    assert!(e.contains(loss::QUEUE_FULL), "{e}");
    let st = s.stats();
    assert_eq!(st.spans.lost[loss::QUEUE_FULL], 12);
    assert_eq!(st.spans.in_flight, 36);
    conserved(&s);
    ex.gate.add_permits(10);
    settle(&s).await;
    assert_eq!(s.stats().spans.exported, 36);
    conserved(&s);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn shutdown_counts_what_it_could_not_flush() {
    let ex = TestExporter::gated();
    let c = SinkConfig {
        export_timeout_ms: 10_000,
        ..config()
    };
    let s = sink(c, ex.clone());
    let rec = record("support");
    // The exporter holds the first tree before the others are queued: queued
    // together, the worker may put two in its first batch.
    s.deliver(&rec).await.unwrap();
    entered(&ex, 1).await;
    for _ in 0..2 {
        s.deliver(&rec).await.unwrap();
    }
    s.shutdown(50).await;
    let st = s.stats();
    // One tree is in the exporter; two were still queued.
    assert_eq!(st.spans.lost[loss::SHUTDOWN_UNFLUSHED], 24);
    ex.gate.add_permits(10);
    settle(&s).await;
    assert_eq!(s.stats().spans.exported, 12);
    assert!(s.deliver(&rec).await.is_err());
    conserved(&s);
}

/// Spec 003's sink policies apply unchanged (3.8.3): both modes under
/// fail_decision, backpressure and drop_counted, through the runtime.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn both_modes_under_every_runtime_sink_policy() {
    for ack in [AckMode::Accepted, AckMode::Exported] {
        for policy in [
            SinkPolicy::FailDecision { timeout_ms: 2_000 },
            SinkPolicy::Backpressure {
                max_pending: 4,
                enqueue_timeout_ms: 1_000,
                delivery_timeout_ms: 2_000,
            },
            SinkPolicy::DropCounted {
                max_pending: 4,
                delivery_timeout_ms: 2_000,
            },
        ] {
            let ex = TestExporter::new(Behavior::Succeed);
            let s = Arc::new(sink(SinkConfig { ack, ..config() }, ex.clone()));
            s.register_plan(&plan("support"));
            let (rt, prepared) = runtime("support", s.clone(), policy);
            let d = decide(&rt, &prepared, "support", "rt-1").await.unwrap();
            let receipt = match d.delivery {
                Delivery::Acknowledged { receipt } => receipt,
                Delivery::Queued(t) => t.wait().await.unwrap(),
                Delivery::Dropped { .. } => panic!("dropped with room"),
            };
            let mode = match ack {
                AckMode::Accepted => "accepted",
                AckMode::Exported => "exported",
            };
            assert_eq!(receipt, format!("otel:{mode}:{}", digest(&d.record)));
            settle(&s).await;
            assert_eq!(s.stats().plan_unregistered, 0);
            assert_eq!(ex.trees().len(), 1);
            conserved(&s);

            // A collector outage: under fail_decision in exported mode the
            // decision is evidence_not_delivered, the host's explicit choice.
            ex.set(Behavior::Fail);
            let r = decide(&rt, &prepared, "support", "rt-2").await;
            match (&policy, ack) {
                (SinkPolicy::FailDecision { .. }, AckMode::Exported) => {
                    assert!(matches!(r, Err(DecideError::EvidenceNotDelivered { .. })))
                }
                (SinkPolicy::FailDecision { .. }, AckMode::Accepted) => assert!(r.is_ok()),
                _ => {
                    let d = r.unwrap();
                    if let Delivery::Queued(t) = d.delivery {
                        assert_eq!(t.wait().await.is_ok(), ack == AckMode::Accepted);
                    }
                }
            }
            settle(&s).await;
            assert_eq!(s.stats().spans.lost[loss::EXPORT_FAILED], 12);
            conserved(&s);
        }
    }
}

/// A file sink as spec 006's: the record canonical bytes, receipt
/// `file:<digest>`.
struct FileSink {
    bytes: Mutex<Vec<Vec<u8>>>,
}

impl EvidenceSink for FileSink {
    fn deliver<'a>(&'a self, record: &'a RunRecord) -> BoxFuture<'a, Result<String, String>> {
        let r = record
            .record_canonical()
            .map_err(|e| e.to_string())
            .map(|b| self.bytes.lock().unwrap().push(b))
            .and_then(|()| {
                record
                    .record_digest()
                    .map(|d| format!("file:{d}"))
                    .map_err(|e| e.to_string())
            });
        Box::pin(async move { r })
    }
}

fn file_sink() -> Arc<FileSink> {
    Arc::new(FileSink {
        bytes: Mutex::new(vec![]),
    })
}

/// 3.8.6: telemetry attached versus not, identical run record and judgment
/// bytes for both reference decisions.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn attaching_the_sink_changes_no_record_or_judgment_byte() {
    for task in ["support", "lodging"] {
        let alone = file_sink();
        let (rt, prepared) = runtime(
            task,
            alone.clone(),
            SinkPolicy::FailDecision { timeout_ms: 2_000 },
        );
        let a = decide(&rt, &prepared, task, "eq-1").await.unwrap();

        let teed = file_sink();
        let ex = TestExporter::new(Behavior::Succeed);
        let otel = Arc::new(sink(config(), ex.clone()));
        otel.register_plan(&plan(task));
        let tee = Arc::new(TeeSink {
            primary: teed.clone(),
            telemetry: otel.clone(),
            require_telemetry: false,
            telemetry_timeout_ms: 1_000,
        });
        let (rt, prepared) = runtime(task, tee, SinkPolicy::FailDecision { timeout_ms: 2_000 });
        let b = decide(&rt, &prepared, task, "eq-1").await.unwrap();
        settle(&otel).await;
        assert_eq!(ex.trees().len(), 1, "{task}");

        let norm = |r: &RunRecord| {
            let mut r = r.clone();
            r.timing.queued_ms = 0;
            r.timing.elapsed_ms = 0;
            for q in &mut r.requests {
                for a in &mut q.attempts {
                    a.dispatched_ms = 0;
                    a.ended_ms = 0;
                }
            }
            r.record_canonical().unwrap()
        };
        assert_eq!(norm(&a.record), norm(&b.record), "{task}");
        let (rustev_runtime::Completion::Judged(ja), rustev_runtime::Completion::Judged(jb)) =
            (&a.completion, &b.completion)
        else {
            panic!("judged")
        };
        assert_eq!(
            ja.record_canonical().unwrap(),
            jb.record_canonical().unwrap(),
            "{task}"
        );
        // The bytes each file sink received are the delivered records.
        assert_eq!(
            alone.bytes.lock().unwrap()[0],
            a.record.record_canonical().unwrap()
        );
        assert_eq!(
            teed.bytes.lock().unwrap()[0],
            b.record.record_canonical().unwrap()
        );
        assert!(
            matches!(&b.delivery, Delivery::Acknowledged { receipt } if receipt.starts_with("file:"))
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_tee_keeps_the_primary_receipt_and_counts_or_fails_telemetry() {
    let rec = record("support");
    for require in [false, true] {
        let primary = file_sink();
        let ex = TestExporter::new(Behavior::Fail);
        let otel = Arc::new(sink(
            SinkConfig {
                ack: AckMode::Exported,
                ..config()
            },
            ex,
        ));
        let tee = TeeSink {
            primary: primary.clone(),
            telemetry: otel.clone(),
            require_telemetry: require,
            telemetry_timeout_ms: 1_000,
        };
        let r = tee.deliver(&rec).await;
        if require {
            assert!(r.unwrap_err().contains(loss::EXPORT_FAILED));
        } else {
            assert_eq!(r.unwrap(), format!("file:{}", digest(&rec)));
        }
        settle(&otel).await;
        let st = otel.stats();
        // Counted once, under the reason that lost it.
        assert_eq!(st.decisions_lost.get(loss::EXPORT_FAILED), Some(&1));
        assert_eq!(st.decisions_lost.get(loss::TEE_FAILED), None);
        conserved(&otel);
    }
    // A projection failure is counted as `projection_unknown`, so the tee
    // does not count it again.
    let primary = file_sink();
    let otel = Arc::new(sink(config(), TestExporter::new(Behavior::Succeed)));
    let tee = TeeSink {
        primary,
        telemetry: otel.clone(),
        require_telemetry: false,
        telemetry_timeout_ms: 1_000,
    };
    let mut bad = record("support");
    bad.schema = "rustev.run/4".into();
    assert!(tee.deliver(&bad).await.is_ok());
    assert_eq!(
        otel.stats().decisions_lost.get(loss::PROJECTION_UNKNOWN),
        Some(&1)
    );
    assert_eq!(otel.stats().decisions_lost.get(loss::TEE_FAILED), None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn trace_context_parenting_expiry_abandon_and_a_full_table() {
    let clock = Arc::new(Clock::default());
    let ex = TestExporter::new(Behavior::Succeed);
    let c = SinkConfig {
        max_pending_contexts: 2,
        context_ttl_ms: 1_000,
        ..config()
    };
    let s = sink_with_clock(c, ex.clone(), clock.clone());
    let parent = "00-0af7651916cd43dd8448eb211c80319c-b7ad6b7169203331-01";
    let mut rec = record("support");
    rec.decision_id = "d-valid".into();
    let begun = s.begin("d-valid", Some(parent), Some("vendor=x")).unwrap();
    assert_eq!(begun.trace_id, "0af7651916cd43dd8448eb211c80319c");
    s.deliver(&rec).await.unwrap();
    settle(&s).await;
    let t = &ex.trees()[0];
    let root = &t.lines[0];
    assert_eq!(root.trace_id, begun.trace_id);
    assert_eq!(root.span_id, begun.root_span_id);
    assert_eq!(root.parent_span_id.as_deref(), Some("b7ad6b7169203331"));
    assert_eq!(t.tracestate.as_deref(), Some("vendor=x"));

    // Malformed: a new trace, counted, the decision unaffected.
    let b = s
        .begin("d-bad", Some("00-zz-01"), Some("vendor=y"))
        .unwrap();
    assert_ne!(b.trace_id, begun.trace_id);
    assert_eq!(s.stats().invalid_traceparent, 1);
    // Full table (d-bad and d-other), then abandon frees a slot.
    s.begin("d-other", None, None).unwrap();
    assert_eq!(s.begin("d-third", None, None), Err(BeginError::TableFull));
    assert_eq!(s.stats().table_full, 1);
    assert!(s.abandon("d-other"));
    assert!(!s.abandon("d-other"));
    s.begin("d-third", None, None).unwrap();
    // Expiry by the monotonic clock.
    clock.ms.store(1_000, Ordering::SeqCst);
    let mut rec = record("support");
    rec.decision_id = "d-bad".into();
    s.deliver(&rec).await.unwrap();
    settle(&s).await;
    assert_eq!(s.stats().context_expired, 2);
    let t = &ex.trees()[1];
    assert_ne!(t.lines[0].trace_id, b.trace_id);
    assert!(t.tracestate.is_none());
    assert!(t.lines[0].parent_span_id.is_none());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn exchange_records_join_once_and_late_ones_are_unjoined() {
    let ex = TestExporter::new(Behavior::Succeed);
    let c = SinkConfig {
        bindings: remote_bindings(),
        join_buffer: 2,
        ..config()
    };
    let s = sink(c, ex.clone());
    s.register_plan(&plan("support"));
    let xs: Vec<_> = exchanges().into_values().collect();
    let mut seen = BTreeSet::new();
    let distinct: Vec<_> = xs
        .into_iter()
        .filter(|x| seen.insert(x.members[0].attempt_id.clone()))
        .collect();
    s.record_exchange(&distinct[0]);
    s.record_exchange(&distinct[1]);
    // The buffer holds two records; a third is refused.
    s.record_exchange(&distinct[2]);
    assert_eq!(s.stats().exchange_unjoined, 1);
    s.deliver(&record("support")).await.unwrap();
    settle(&s).await;
    let t = &ex.trees()[0];
    let joined = t
        .lines
        .iter()
        .filter(|l| l.attributes.contains_key("rustev.served.disclosure"))
        .filter(|l| l.attributes.contains_key("rustev.exchange.status"))
        .count();
    assert_eq!(joined, 2);
    // After its decision was exported, a record is unjoined at once.
    s.record_exchange(&distinct[2]);
    assert_eq!(s.stats().exchange_unjoined, 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sampling_modes_and_triggers_with_metrics_for_sampled_out_decisions() {
    let rec = record("support");
    let run = |c: SinkConfig, rec: RunRecord, parent: Option<&'static str>| async move {
        let ex = TestExporter::new(Behavior::Succeed);
        let s = sink(c, ex.clone());
        if let Some(p) = parent {
            s.begin(&rec.decision_id, Some(p), None).unwrap();
        }
        let receipt = s.deliver(&rec).await.unwrap();
        settle(&s).await;
        (receipt, s.metrics(), s.stats(), ex.trees().len())
    };
    let never = |on: &[AlwaysSampleOn]| SinkConfig {
        sampling: rustev_otel::Sampling {
            parent: ParentSampling::Honor,
            root: RootSampling::Never,
            always_sample_on: on.iter().copied().collect(),
        },
        ..config()
    };
    // Root never: sampled out, acknowledged, metrics still recorded.
    let (receipt, m, st, n) = run(never(&[]), rec.clone(), None).await;
    assert_eq!(receipt, format!("otel:sampled_out:{}", digest(&rec)));
    assert_eq!((st.sampled_out, n), (1, 0));
    assert_eq!(m.counter_total(name::DECISIONS), 1);
    assert_eq!(m.counter_total(name::SAMPLED_OUT), 1);
    // Root always, the default.
    let (_, _, st, n) = run(config(), rec.clone(), None).await;
    assert_eq!((st.sampled_out, n), (0, 1));
    // Parent honored: an unsampled parent decides; ignored, the root rule.
    let unsampled = "00-0af7651916cd43dd8448eb211c80319c-b7ad6b7169203331-00";
    let (_, _, st, _) = run(config(), rec.clone(), Some(unsampled)).await;
    assert_eq!(st.sampled_out, 1);
    let mut ignore = config();
    ignore.sampling.parent = ParentSampling::Ignore;
    let (_, _, st, _) = run(ignore, rec.clone(), Some(unsampled)).await;
    assert_eq!(st.sampled_out, 0);
    let sampled = "00-0af7651916cd43dd8448eb211c80319c-b7ad6b7169203331-01";
    let (_, _, st, _) = run(never(&[]), rec.clone(), Some(sampled)).await;
    assert_eq!(st.sampled_out, 0);
    // Ratio: consistent with the trace id.
    let mut ratio = config();
    ratio.sampling.root = RootSampling::Ratio {
        per_million: 500_000,
    };
    let low = "00-0af7651916cd43dd0000000000000001-b7ad6b7169203331-00";
    let high = "00-0af7651916cd43ddffffffffffffffff-b7ad6b7169203331-00";
    ratio.sampling.parent = ParentSampling::Ignore;
    let (_, _, st, _) = run(ratio.clone(), rec.clone(), Some(low)).await;
    assert_eq!(st.sampled_out, 0);
    let (_, _, st, _) = run(ratio, rec.clone(), Some(high)).await;
    assert_eq!(st.sampled_out, 1);
    assert!(ratio_sampled(&[0; 16], 1));
    assert!(!ratio_sampled(&[0xff; 16], 999_999));
    assert!(!ratio_sampled(&[0; 16], 0));

    // Each always_sample_on trigger overrides a negative decision.
    let mut escalate = rec.clone();
    // Spec 033's refusal, which 028 3.9.4 puts under the same trigger.
    let mut refused = rec.clone();
    if let CoreEvidence::Recorded(e) = &mut refused.core {
        e.judgment.outcome = actionable_outcome("refused");
        e.judgment.schema = rustev_contract::schema::JUDGMENT_V2.into();
    }
    let mut cancelled = rec.clone();
    let mut fallback = rec.clone();
    let mut step_unresolved = rec.clone();
    if let CoreEvidence::Recorded(e) = &mut escalate.core {
        e.judgment.outcome = Outcome::Escalate {
            reason: "billing_review".into(),
        };
    }
    cancelled.termination = Termination::Cancelled;
    cancelled.core = CoreEvidence::NotProduced;
    fallback.requests[0].transitions.push(Transition::Fallback {
        after: 1,
        class: FailureClass::Overloaded,
        to: 1,
    });
    // A backfilled selection (spec 081, 3.6), under the same trigger.
    let mut backfill = rec.clone();
    if let CoreEvidence::Recorded(e) = &mut backfill.core {
        e.schema = rustev_contract::schema::EVIDENCE_V2.into();
        e.steps[4].selection = serde_json::from_value(serde_json::json!({
            "k": 1, "shortfall": 0, "model": {"ranked": {"entries": 0, "partial": true}},
            "backfill": {"used": {"taken": 1, "skipped_selected": 0, "skipped_outside_pool": 0}},
            "entries": [{"position": 1, "id": "a", "origin": "backfill", "source_position": 1,
                "derivation": "exact-derived", "lineage": {"inputs": [], "steps": []}}]
        }))
        .unwrap();
    }
    if let CoreEvidence::Recorded(e) = &mut step_unresolved.core {
        e.steps[4].status =
            rustev_contract::evidence::StepStatus::Unresolved(Unresolved::BackendUnavailable {
                detail: "x".into(),
            });
    }
    for (trigger, r) in [
        (AlwaysSampleOn::Unresolved, unresolved(rec.clone())),
        (AlwaysSampleOn::Unresolved, step_unresolved),
        (AlwaysSampleOn::Refusal, escalate),
        (AlwaysSampleOn::Refusal, refused),
        (AlwaysSampleOn::Fallback, fallback),
        (AlwaysSampleOn::Fallback, backfill),
        (AlwaysSampleOn::Cancelled, cancelled),
    ] {
        let (_, _, st, n) = run(never(&[trigger]), r.clone(), None).await;
        assert_eq!((st.sampled_out, n), (0, 1), "{trigger:?}");
        // And another trigger does not.
        let other = if trigger == AlwaysSampleOn::Cancelled {
            AlwaysSampleOn::Refusal
        } else {
            AlwaysSampleOn::Cancelled
        };
        let (_, _, st, _) = run(never(&[other]), r, None).await;
        assert_eq!(st.sampled_out, 1, "{trigger:?} vs {other:?}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn metrics_carry_only_allowed_enum_and_plan_metadata_dimensions() {
    let ex = TestExporter::new(Behavior::Succeed);
    let mut c = config();
    c.bindings = remote_bindings();
    let s = sink(c, ex.clone());
    s.register_plan(&plan("support"));
    for x in exchanges().values() {
        s.record_exchange(x);
    }
    s.deliver(&unresolved(record("support"))).await.unwrap();
    settle(&s).await;
    let m = s.metrics();
    let plan_id = record("support").plan_id.to_string();
    assert_eq!(
        m.counter(
            name::DECISIONS,
            &[
                ("rustev.outcome", "unresolved"),
                ("rustev.plan.id", &plan_id),
                ("rustev.termination", "judged"),
            ]
        ),
        1
    );
    assert_eq!(
        m.counter(
            name::UNRESOLVED,
            &[
                ("rustev.outcome.unresolved_reason", "missing_evidence"),
                ("rustev.plan.id", &plan_id),
                ("scope", "outcome"),
            ]
        ),
        1
    );
    assert!(m.instruments.contains_key(name::ATTEMPT_DURATION));
    assert!(m.instruments.contains_key(name::TOKEN_USAGE));
    assert!(m.instruments.contains_key(name::OPERATION_DURATION));
    // No id, digest or text is ever a dimension.
    let text = format!("{m:?}");
    assert!(!text.contains("hmac-sha256") && !text.contains("support-1"));

    // A policy that drops the plan id drops the dimension.
    let mut p = RedactionPolicy::default();
    p.fields.push(FieldOverride {
        field: "rustev.plan.id".into(),
        action: rustev_contract::redaction::Action::Digest,
    });
    let s = sink(
        SinkConfig {
            policy: p,
            ..config()
        },
        TestExporter::new(Behavior::Succeed),
    );
    s.deliver(&record("support")).await.unwrap();
    let m = s.metrics();
    assert_eq!(
        m.counter(
            name::DECISIONS,
            &[
                ("rustev.outcome", "propose"),
                ("rustev.termination", "judged")
            ]
        ),
        1
    );

    // Runtime gauges, read through the host's callback.
    s.observe_runtime(|| rustev_runtime::Gauges {
        in_flight: 0,
        queued: 0,
        rejected: 7,
        abandoned: 0,
        backend_in_flight: Default::default(),
        sink: rustev_runtime::SinkStats {
            acknowledged: 3,
            failed: 1,
            timed_out: 0,
            dropped: 2,
            queued: 0,
            in_delivery: 0,
        },
    });
    let m = s.metrics();
    assert_eq!(m.counter_total(name::ADMISSION_REJECTED), 7);
    assert_eq!(m.counter(name::EVIDENCE_SINK, &[("result", "dropped")]), 2);

    // Metric exports are conserved like spans.
    let ex = TestExporter::new(Behavior::Succeed);
    let s = sink(config(), ex.clone());
    s.flush_metrics().await.unwrap();
    ex.set(Behavior::Fail);
    assert!(s.flush_metrics().await.is_err());
    let st = s.stats();
    assert_eq!(
        (st.metric_exports.accepted, st.metric_exports.exported),
        (2, 1)
    );
    conserved(&s);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn logs_are_off_by_default_and_fixed_templates_when_on() {
    let ex = TestExporter::new(Behavior::Succeed);
    let s = sink(config(), ex.clone());
    s.deliver(&unresolved(record("support"))).await.unwrap();
    settle(&s).await;
    assert!(ex.trees()[0].logs.is_empty());

    let ex = TestExporter::new(Behavior::Succeed);
    let s = sink(
        SinkConfig {
            logs: true,
            ..config()
        },
        ex.clone(),
    );
    let mut rec = unresolved(record("support"));
    rec.requests[0].attempts[0].end = rustev_contract::run::AttemptEnd::Failed {
        class: FailureClass::Transient,
        detail: "CANARY-detail".into(),
    };
    s.deliver(&rec).await.unwrap();
    settle(&s).await;
    let logs = &ex.trees()[0].logs;
    let bodies: Vec<&str> = logs.iter().map(|l| l.body.as_str()).collect();
    assert_eq!(
        bodies,
        vec![
            "decision unresolved: missing_evidence",
            "attempt failed: transient"
        ]
    );
    assert!(logs.iter().all(|l| l.severity_text == "WARN"));
    assert_eq!(logs[0].span_id, ex.trees()[0].lines[0].span_id);
    assert!(!format!("{logs:?}").contains("CANARY"));
    let st = s.stats();
    assert_eq!((st.logs.accepted, st.logs.exported), (2, 2));
    conserved(&s);

    // A propose decision logs nothing; a sampled-out one is not logged.
    let ex = TestExporter::new(Behavior::Succeed);
    let s = sink(
        SinkConfig {
            logs: true,
            ..config()
        },
        ex.clone(),
    );
    s.deliver(&record("support")).await.unwrap();
    settle(&s).await;
    assert!(ex.trees()[0].logs.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn construction_refuses_bad_configurations() {
    let ex = || TestExporter::new(Behavior::Succeed);
    let refuse = |c: SinkConfig| {
        OtelSink::with_parts(
            c,
            ex(),
            Arc::new(Clock::default()),
            Box::new(SeededIds::new(b"x")),
        )
        .unwrap_err()
    };
    for (c, setting) in [
        (
            SinkConfig {
                max_queued_spans: 0,
                ..config()
            },
            "max_queued_spans",
        ),
        (
            SinkConfig {
                batch_size: 0,
                ..config()
            },
            "batch_size",
        ),
        (
            SinkConfig {
                export_timeout_ms: 0,
                ..config()
            },
            "export_timeout_ms",
        ),
        (
            SinkConfig {
                value_bound: 4097,
                ..config()
            },
            "value_bound",
        ),
        (
            SinkConfig {
                max_pending_contexts: 0,
                ..config()
            },
            "max_pending_contexts",
        ),
        (
            SinkConfig {
                context_ttl_ms: 0,
                ..config()
            },
            "context_ttl_ms",
        ),
        (
            SinkConfig {
                join_buffer: 0,
                ..config()
            },
            "join_buffer",
        ),
    ] {
        assert!(
            matches!(refuse(c), ConfigError::OutOfRange { setting: s, .. } if s == setting),
            "{setting}"
        );
    }
    let mut c = config();
    c.sampling.root = RootSampling::Ratio {
        per_million: 1_000_001,
    };
    assert!(matches!(refuse(c), ConfigError::OutOfRange { .. }));
    assert_eq!(
        refuse(SinkConfig {
            schema: 2,
            ..config()
        }),
        ConfigError::UnknownSchema { schema: 2 }
    );
    // The default policy digests ids: no key, no sink.
    assert!(matches!(
        refuse(SinkConfig {
            key: None,
            ..config()
        }),
        ConfigError::Redaction(_)
    ));
    // The JSONL exporter takes no logs.
    let dir = std::env::temp_dir().join(format!("rustev-otel-sinkcfg-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let jsonl = Arc::new(rustev_otel::JsonlExporter::open(&dir.join("t.jsonl"), 1 << 20).unwrap());
    assert_eq!(
        OtelSink::new(
            SinkConfig {
                logs: true,
                ..config()
            },
            jsonl.clone()
        )
        .unwrap_err(),
        ConfigError::LogsUnsupported
    );
    // The JSONL exporter as a sink's exporter writes the decision's lines.
    let s = OtelSink::new(config(), jsonl).unwrap();
    s.deliver(&record("support")).await.unwrap();
    settle(&s).await;
    let text = std::fs::read_to_string(dir.join("t.jsonl")).unwrap();
    assert_eq!(text.lines().count(), 12);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn construction_outside_a_runtime_is_refused() {
    assert_eq!(
        OtelSink::new(config(), TestExporter::new(Behavior::Succeed)).unwrap_err(),
        ConfigError::NoRuntime
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn screening_metrics_count_values_and_charged_units_without_content() {
    use rustev_contract::redaction::{Action, FieldClass};
    use rustev_contract::screening::*;
    use rustev_otel::metrics::Points;

    const CANARY: &str = "SCREENED-PRIVATE-TEXT";
    let digest = screen_text_digest(CANARY);
    let mut rec = record("support");
    rec.schema = rustev_contract::schema::RUN_V3.into();
    let CoreEvidence::Recorded(e) = &mut rec.core else {
        panic!()
    };
    e.schema = rustev_contract::schema::EVIDENCE_V2.into();
    e.judgment.schema = rustev_contract::schema::JUDGMENT_V2.into();
    e.judgment.outcome = Outcome::Refused {
        refusals: vec![],
        addressed_to: rustev_contract::actionability::Party::Upstream,
    };
    e.screening = Some(
        [
            ScreenVerdict::Pass,
            ScreenVerdict::Blocked,
            ScreenVerdict::Unavailable {
                reason: Unresolved::InvalidBackendOutput {
                    detail: CANARY.into(),
                },
            },
            ScreenVerdict::Empty,
            ScreenVerdict::Pass,
        ]
        .into_iter()
        .map(|verdict| ScreeningEvidence {
            entry: "catalogue".into(),
            field: "input:candidates[]/description".into(),
            item: Some(CANARY.into()),
            text_digest: digest.clone(),
            verdict,
            categories: vec!["blocked-category".into()],
            consequence: ScreenConsequence::None,
            backend_id: "screener".into(),
            artifact: serde_json::from_value(serde_json::json!(format!(
                "sha256:{}",
                "b".repeat(64)
            )))
            .unwrap(),
            descriptor: serde_json::from_value(serde_json::json!(format!(
                "sha256:{}",
                "c".repeat(64)
            )))
            .unwrap(),
            step: "screen:catalogue:0".into(),
        })
        .collect(),
    );
    assert!(rec.requests.len() >= 3);
    for (r, (charged, basis)) in rec.requests.iter_mut().zip([
        (7, ScreenUnitBasis::Reported),
        (3, ScreenUnitBasis::Computed),
        (0, ScreenUnitBasis::CacheHit),
    ]) {
        r.screen = Some(ScreenRequest {
            cache: ScreenCache::Disabled,
            units: ScreenChargedUnits {
                computed: Some(3),
                reported: None,
                charged,
                basis,
                bound_violation: None,
            },
        });
    }
    for redact in [false, true] {
        let mut c = config();
        c.sampling.root = RootSampling::Never;
        // Even an allow-all policy must not expose content or digests as dimensions.
        if !redact {
            c.policy = allow_all(&[]);
        }
        if redact {
            c.policy.classes.insert(FieldClass::Enum, Action::Drop);
            c.policy
                .classes
                .insert(FieldClass::PlanMetadata, Action::Digest);
        }
        let s = sink(c, TestExporter::new(Behavior::Succeed));
        s.deliver(&rec).await.unwrap();
        let m = s.metrics();
        assert_eq!(m.counter_total(name::SCREENING), 5);
        if redact {
            assert_eq!(m.counter(name::SCREENING, &[]), 5);
        } else {
            for (verdict, count) in [
                ("pass", 2),
                ("blocked", 1),
                ("unavailable", 1),
                ("empty", 1),
            ] {
                assert_eq!(
                    m.counter(
                        name::SCREENING,
                        &[
                            ("rustev.plan.id", rec.plan_id.as_str()),
                            ("rustev.screening.entry", "catalogue"),
                            ("rustev.screening.verdict", verdict),
                        ]
                    ),
                    count
                );
            }
        }
        let Points::Histogram(points) = &m.instruments[name::SCREENING_UNITS] else {
            panic!()
        };
        assert_eq!(points.len(), 1);
        let (attrs, h) = points.first_key_value().unwrap();
        assert_eq!(attrs.len(), usize::from(!redact));
        assert_eq!((h.count, h.sum, h.min, h.max), (1, 10.0, 10.0, 10.0));
        let text = format!("{m:?}");
        for forbidden in [
            CANARY,
            digest.as_str(),
            "hmac-sha256",
            "blocked-category",
            "screener",
        ] {
            assert!(!text.contains(forbidden), "{forbidden}: {text}");
        }
        // A screening decision with no dispatched requests still records zero units.
        let mut empty = rec.clone();
        empty.requests.clear();
        s.deliver(&empty).await.unwrap();
        let m = s.metrics();
        let Points::Histogram(points) = &m.instruments[name::SCREENING_UNITS] else {
            panic!()
        };
        let h = points.values().next().unwrap();
        assert_eq!((h.count, h.sum, h.min), (2, 10.0, 0.0));
    }
    let s = sink(config(), TestExporter::new(Behavior::Succeed));
    s.deliver(&record("support")).await.unwrap();
    assert!(!s.metrics().instruments.contains_key(name::SCREENING_UNITS));
}

/// A primary sink that accepts and selects `rustev.run/2` only.
struct RunV2Only(Mutex<Vec<String>>);

impl EvidenceSink for RunV2Only {
    fn deliver<'a>(&'a self, record: &'a RunRecord) -> BoxFuture<'a, Result<String, String>> {
        self.0.lock().unwrap().push(record.schema.clone());
        Box::pin(async { Ok("v2".to_string()) })
    }
    fn accepts(&self, schema: &str) -> bool {
        schema == rustev_contract::schema::RUN_V2
    }
    fn run_schema(&self) -> &'static str {
        rustev_contract::schema::RUN_V2
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_tee_forwards_the_primary_sinks_selected_run_schema() {
    let policy = || SinkPolicy::FailDecision { timeout_ms: 2_000 };
    let alone = Arc::new(RunV2Only(Mutex::new(vec![])));
    let (rt, prepared) = runtime("support", alone.clone(), policy());
    decide(&rt, &prepared, "support", "s-1").await.unwrap();
    assert_eq!(*alone.0.lock().unwrap(), ["rustev.run/2"]);

    let teed = Arc::new(RunV2Only(Mutex::new(vec![])));
    let ex = TestExporter::new(Behavior::Succeed);
    let otel = Arc::new(sink(config(), ex.clone()));
    otel.register_plan(&plan("support"));
    let tee = Arc::new(TeeSink {
        primary: teed.clone(),
        telemetry: otel.clone(),
        require_telemetry: true,
        telemetry_timeout_ms: 1_000,
    });
    let (rt, prepared) = runtime("support", tee, policy());
    decide(&rt, &prepared, "support", "s-1").await.unwrap();
    assert_eq!(*teed.0.lock().unwrap(), ["rustev.run/2"]);
    // The version 2 record still projects to one tree.
    settle(&otel).await;
    assert_eq!(ex.trees().len(), 1);
    conserved(&otel);
}

/// 3.8.2: a batch holds whole trees up to `batch_size` spans, and one larger
/// tree goes alone.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_batch_holds_whole_trees_up_to_its_size() {
    // The first tree of 12 spans is exported alone while four more queue.
    for (batch_size, exports) in [(48, 2), (24, 3), (23, 5), (1, 5)] {
        let ex = TestExporter::gated();
        let s = sink(
            SinkConfig {
                batch_size,
                export_timeout_ms: 10_000,
                ..config()
            },
            ex.clone(),
        );
        let rec = record("support");
        s.deliver(&rec).await.unwrap();
        entered(&ex, 1).await;
        for _ in 0..4 {
            s.deliver(&rec).await.unwrap();
        }
        ex.gate.add_permits(10);
        settle(&s).await;
        assert_eq!(ex.entered.load(Ordering::SeqCst), exports, "{batch_size}");
        assert_eq!(s.stats().spans.exported, 60);
    }
}

/// 3.8 and 3.9.4: the stated defaults, and each range's last admitted value.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn configuration_defaults_and_upper_limits() {
    let d = SinkConfig::default();
    assert_eq!((d.schema, d.ack, d.logs), (1, AckMode::Accepted, false));
    assert_eq!((d.max_queued_spans, d.batch_size), (65_536, 512));
    assert_eq!((d.export_timeout_ms, d.context_ttl_ms), (10_000, 600_000));
    assert_eq!(
        (d.value_bound, d.max_pending_contexts, d.join_buffer),
        (4096, 4096, 4096)
    );
    assert_eq!(
        (d.sampling.parent, d.sampling.root),
        (ParentSampling::Honor, RootSampling::Always)
    );
    assert!(d.sampling.always_sample_on.is_empty() && d.key.is_none());

    type Set = fn(&mut SinkConfig, u64);
    let rows: [(&str, Set, u64); 8] = [
        (
            "max_queued_spans",
            |c, n| c.max_queued_spans = n as usize,
            1_048_576,
        ),
        ("batch_size", |c, n| c.batch_size = n as usize, 8192),
        ("export_timeout_ms", |c, n| c.export_timeout_ms = n, 600_000),
        ("value_bound", |c, n| c.value_bound = n as usize, 4096),
        (
            "max_pending_contexts",
            |c, n| c.max_pending_contexts = n as usize,
            65_536,
        ),
        ("context_ttl_ms", |c, n| c.context_ttl_ms = n, 86_400_000),
        ("join_buffer", |c, n| c.join_buffer = n as usize, 65_536),
        (
            "ratio",
            |c, n| {
                c.sampling.root = RootSampling::Ratio {
                    per_million: n as u32,
                }
            },
            1_000_000,
        ),
    ];
    let build = |set: Set, n: u64| {
        let mut c = config();
        set(&mut c, n);
        OtelSink::with_parts(
            c,
            TestExporter::new(Behavior::Succeed),
            Arc::new(Clock::default()),
            Box::new(SeededIds::new(b"x")),
        )
    };
    for (name, set, max) in rows {
        assert!(build(set, max).is_ok(), "{name}");
        let e = build(set, max + 1).unwrap_err();
        assert!(
            matches!(e, ConfigError::OutOfRange { value, .. } if value == max + 1),
            "{name}: {e}"
        );
    }
    assert!(build(|c, n| c.value_bound = n as usize, 16).is_ok());
    assert!(build(|c, n| c.value_bound = n as usize, 15).is_err());
}

/// 3.4.4 and 3.7: the anchor is `begin`'s wall time, or delivery's less the
/// elapsed time; `tracestate` needs a valid parent; an exchange record not
/// joined within the time to live is counted.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn anchors_trace_state_and_the_join_time_to_live() {
    let clock = Arc::new(Clock::default());
    let ex = TestExporter::new(Behavior::Succeed);
    let c = SinkConfig {
        context_ttl_ms: 1_000,
        ..config()
    };
    let s = sink_with_clock(c, ex.clone(), clock.clone());
    let mut rec = record("support");
    (rec.timing.queued_ms, rec.timing.elapsed_ms) = (0, 40);
    clock.ms.store(10, Ordering::SeqCst);
    let mut begun = vec![];
    for (id, parent) in [("bad", Some("00-zz-01")), ("none", None)] {
        begun.push(s.begin(id, parent, Some("vendor=y")).unwrap());
    }
    clock.ms.store(100, Ordering::SeqCst);
    for id in ["bad", "none", "unregistered"] {
        rec.decision_id = id.into();
        s.deliver(&rec).await.unwrap();
        settle(&s).await;
    }
    let trees = ex.trees();
    for (t, b) in trees.iter().zip(&begun) {
        assert_eq!(t.lines[0].trace_id, b.trace_id);
        assert!(t.tracestate.is_none() && t.lines[0].parent_span_id.is_none());
    }
    let ms = 1_000_000;
    let starts: Vec<u64> = trees
        .iter()
        .map(|t| (t.lines[0].start_unix_nanos - ANCHOR_NANOS) / ms)
        .collect();
    assert_eq!(starts, [10, 10, 60]);

    let ex = TestExporter::new(Behavior::Succeed);
    let c = SinkConfig {
        context_ttl_ms: 1_000,
        ..config()
    };
    let s = sink_with_clock(c, ex.clone(), clock.clone());
    s.record_exchange(exchanges().values().next().unwrap());
    clock.ms.store(1_100, Ordering::SeqCst);
    s.deliver(&record("support")).await.unwrap();
    settle(&s).await;
    assert_eq!(s.stats().exchange_unjoined, 1);
    let joined = |l: &rustev_contract::trace::TraceLine| {
        l.attributes.contains_key("rustev.served.disclosure")
    };
    assert!(!ex.trees()[0].lines.iter().any(joined));
}

/// 3.6.1: the points of steps, fallbacks, cost and GenAI calls, and the loss
/// counter by reason.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn metrics_count_steps_fallbacks_cost_calls_and_losses() {
    use rustev_otel::metrics::Points;
    let mut c = config();
    c.bindings = remote_bindings();
    c.max_queued_spans = 1;
    let s = sink(c, TestExporter::new(Behavior::Succeed));
    let xs = exchanges();
    for x in xs.values() {
        s.record_exchange(x);
    }
    let mut rec = record("support");
    rec.timing.elapsed_ms = 900;
    for a in rec.requests.iter_mut().flat_map(|r| &mut r.attempts) {
        (a.dispatched_ms, a.ended_ms) = (100, 350);
    }
    rec.requests[0].transitions.push(Transition::Fallback {
        after: 1,
        class: FailureClass::Overloaded,
        to: 1,
    });
    if let CoreEvidence::Recorded(e) = &mut rec.core {
        e.steps[4].status =
            rustev_contract::evidence::StepStatus::Unresolved(Unresolved::DeadlineExceeded);
    }
    // One span of room: the tree is lost, its metrics are not (3.6.2).
    s.deliver(&rec).await.unwrap_err();
    let m = s.metrics();
    for reason in loss::ALL {
        let n = u64::from(reason == loss::QUEUE_FULL);
        assert_eq!(
            m.counter(name::TELEMETRY_LOST, &[("reason", reason)]),
            n,
            "{reason}"
        );
    }
    let plan_id = rec.plan_id.to_string();
    let step = [
        ("rustev.plan.id", plan_id.as_str()),
        ("rustev.step.unresolved_reason", "deadline_exceeded"),
        ("scope", "step"),
    ];
    assert_eq!(m.counter(name::UNRESOLVED, &step), 1);
    assert_eq!(
        m.counter(name::FALLBACKS, &[("kind", "runtime_fallback")]),
        1
    );
    // The count and sum of an instrument's points with the value `v`.
    let sum = |instrument: &str, v: Option<&str>| {
        let Points::Histogram(points) = &m.instruments[instrument] else {
            panic!("{instrument}")
        };
        points
            .iter()
            .filter(|(attrs, _)| v.is_none_or(|v| attrs.iter().any(|(_, x)| x == v)))
            .fold((0, 0.0), |(n, t), (_, h)| (n + h.count, t + h.sum))
    };
    assert_eq!(sum(name::DECISION_DURATION, None), (1, 900.0));
    assert_eq!(
        sum(name::DECISION_COST, None),
        (1, rec.cost.observed as f64)
    );
    assert_eq!(sum(name::ATTEMPT_DURATION, None), (3, 750.0));
    // Seconds, as the GenAI conventions state, for the two calls that
    // reported a mapped count.
    assert_eq!(sum(name::OPERATION_DURATION, None), (2, 0.5));
    for (kind, key) in [("input", "input_units"), ("output", "output_units")] {
        let reported: Vec<u64> = xs
            .values()
            .filter_map(|x| x.usage.get(key).copied())
            .collect();
        let want = (reported.len() as u64, reported.iter().sum::<u64>() as f64);
        assert_eq!(sum(name::TOKEN_USAGE, Some(kind)), want, "{kind}");
    }
}

/// 3.6.3: the templates of an escalation, a cancellation and a deadline.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn log_templates_for_escalation_cancellation_and_deadline() {
    let mut escalated = record("support");
    if let CoreEvidence::Recorded(e) = &mut escalated.core {
        e.judgment.outcome = Outcome::Escalate {
            reason: "billing_review".into(),
        };
    }
    escalated.requests[0].attempts[0].end = rustev_contract::run::AttemptEnd::Deadline;
    let mut cancelled = record("support");
    cancelled.termination = Termination::Cancelled;
    cancelled.core = CoreEvidence::NotProduced;
    for (rec, want) in [
        (escalated, &["decision escalated", "attempt deadline"][..]),
        (cancelled, &["decision cancelled"]),
    ] {
        let ex = TestExporter::new(Behavior::Succeed);
        let s = sink(
            SinkConfig {
                logs: true,
                ..config()
            },
            ex.clone(),
        );
        s.deliver(&rec).await.unwrap();
        settle(&s).await;
        let logs = &ex.trees()[0].logs;
        let bodies: Vec<&str> = logs.iter().map(|l| l.body.as_str()).collect();
        assert_eq!(bodies, want);
        assert!(logs.iter().all(|l| l.severity_number == 13));
    }
}

/// 3.9.1: the primary sink's failure is the delivery's, and nothing is sent
/// for a record it did not take.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_tee_returns_the_primary_failure_and_sends_no_telemetry() {
    struct Refusing;
    impl EvidenceSink for Refusing {
        fn deliver<'a>(&'a self, _: &'a RunRecord) -> BoxFuture<'a, Result<String, String>> {
            Box::pin(async { Err("primary refused".into()) })
        }
    }
    let ex = TestExporter::new(Behavior::Succeed);
    let otel = Arc::new(sink(config(), ex.clone()));
    let tee = TeeSink {
        primary: Arc::new(Refusing),
        telemetry: otel.clone(),
        require_telemetry: false,
        telemetry_timeout_ms: 1_000,
    };
    assert_eq!(
        tee.deliver(&record("support")).await,
        Err("primary refused".into())
    );
    assert_eq!(otel.stats(), Default::default());
    assert!(ex.trees().is_empty());
}
