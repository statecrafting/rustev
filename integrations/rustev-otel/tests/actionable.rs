//! Spec 082: the rows of the actionable outcomes (`unresolved` with its
//! action, `needs_input`, `refused`) and the negative cases of its section
//! 5. The conformance suite's `actionable` plan runs over its CLI inputs
//! under a manual clock. SYNTHETIC only.

mod common;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::*;
use rustev_backend_rules::RulesBackend;
use rustev_contract::Document;
use rustev_contract::calibration::CalibrationArtifact;
use rustev_contract::judgment::Outcome;
use rustev_contract::plan::Plan;
use rustev_contract::redaction::{Action, FieldOverride, RedactionPolicy};
use rustev_contract::run::{CoreEvidence, RunRecord};
use rustev_contract::snapshot::Snapshot;
use rustev_contract::time::Timestamp;
use rustev_contract::trace::{TraceLine, TraceValue};
use rustev_contract::trace_fields::{self, fixed};
use rustev_core::Compiled;
use rustev_core::seams::{BoxFuture, CancelSignal, DecisionBackend, EvidenceSink};
use rustev_otel::jsonl::encode;
use rustev_otel::metrics::name;
use rustev_otel::{
    AlwaysSampleOn, Bindings, DecisionTelemetry, ExportError, OtelSink, Projected, RootSampling,
    Sampling, SeededIds, SinkConfig, SystemClock, TeeSink, TelemetryExporter,
};
use rustev_runtime::{DecisionRequest, ManualClock, Runtime, RuntimeConfig, SinkPolicy};
use serde_json::{Value, json};

const CANARY: &str = "ACTION-CANARY-082";
const OUTCOMES: [&str; 3] = ["needs", "unresolved", "refused"];

/// One committed CLI input of `actionable.run-<name>`.
fn input(name: &str, file: &str) -> Vec<u8> {
    std::fs::read(here(&format!(
        "../../tools/rustev-conformance/fixtures/cli/actionable.run-{name}/{file}"
    )))
    .unwrap()
}

fn plan() -> Plan {
    Plan::parse(&input("needs", "actionable.plan.json")).unwrap()
}

/// Keeps the record it is given.
#[derive(Default)]
struct Primary(Mutex<Vec<RunRecord>>);

impl EvidenceSink for Primary {
    fn deliver<'a>(&'a self, record: &'a RunRecord) -> BoxFuture<'a, Result<String, String>> {
        self.0.lock().unwrap().push(record.clone());
        Box::pin(async { Ok("primary".to_string()) })
    }
    fn accepts(&self, _: &str) -> bool {
        true
    }
}

/// `actionable.run-<name>`'s decision, delivered to `sink`; whether the
/// delivery succeeded.
async fn decide(name: &str, sink: Arc<dyn EvidenceSink>) -> bool {
    let backend = RulesBackend::from_bytes(&input(name, "support.rules.json")).unwrap();
    let calibration = CalibrationArtifact::parse(&input(name, "topic.calibration.json")).unwrap();
    let compiled = Compiled::load_checked(
        &plan(),
        std::slice::from_ref(backend.descriptor()),
        &[calibration],
    )
    .unwrap();
    let rt = Runtime::builder(
        Arc::new(ManualClock::new()),
        sink,
        RuntimeConfig {
            max_in_flight: 1,
            max_queued: 0,
            max_parallel_requests: 1,
            sink: SinkPolicy::FailDecision { timeout_ms: 10_000 },
        },
    )
    .backend(Arc::new(backend), 1)
    .build()
    .unwrap();
    let prepared = rt.prepare(compiled).unwrap();
    rt.decide(
        &prepared,
        DecisionRequest {
            decision_id: name.into(),
            snapshot: Snapshot::parse(&input(name, &format!("{name}.snapshot.json"))).unwrap(),
            evaluation_time: Timestamp::from_ms(1_790_164_800_000).unwrap(),
            deadline_ms: None,
            principal_handle: vec![],
        },
        &CancelSignal::new(),
    )
    .await
    .is_ok()
}

/// The record of `actionable.run-<name>`, whose outcome is the CLI golden's.
async fn decided(name: &str) -> RunRecord {
    let primary = Arc::new(Primary::default());
    assert!(decide(name, primary.clone()).await);
    let rec = primary.0.lock().unwrap().remove(0);
    assert_eq!(outcome(&rec), &actionable_outcome(name));
    rec
}

fn outcome(rec: &RunRecord) -> &Outcome {
    match &rec.core {
        CoreEvidence::Recorded(ev) => &ev.judgment.outcome,
        other => panic!("{other:?}"),
    }
}

/// `rec` with its outcome's wire form changed.
fn with(rec: &RunRecord, change: impl FnOnce(&mut Value)) -> RunRecord {
    let mut rec = rec.clone();
    let CoreEvidence::Recorded(ev) = &mut rec.core else {
        panic!("no evidence");
    };
    let mut v = serde_json::to_value(&ev.judgment.outcome).unwrap();
    change(&mut v);
    ev.judgment.outcome = serde_json::from_value(v).unwrap();
    rec
}

/// A second refusal, whose remediation parameter and override reason hold
/// the canary.
fn refused_twice(rec: &RunRecord) -> RunRecord {
    with(rec, |v| {
        let refusals = v["refused"]["refusals"].as_array_mut().unwrap();
        let mut second = refusals[0].clone();
        second["check"] = json!("amount_in_range");
        second["subject"] = json!("ticket.amount");
        second["action"]["addressed_to"] = json!("host");
        second["action"]["transient"] = json!(true);
        second["action"]["remediation"] =
            json!({"code": "lower_the_amount", "params": {"amount": {"text": CANARY}}});
        second["action"]["override"] = json!({"to": "host", "basis": "declared", "reason": CANARY});
        refusals.push(second);
    })
}

/// Every field this spec, or an earlier one, lets a policy allow by name.
fn everything() -> RedactionPolicy {
    let mut p = allow_all(&[]);
    for f in trace_fields::CATALOGUE {
        if added_by_082(f.name) {
            p.fields.push(FieldOverride {
                field: f.name.into(),
                action: Action::Allow,
            });
        }
    }
    p.validate().unwrap();
    p
}

fn show(rec: &RunRecord, policy: RedactionPolicy) -> Projected {
    project_golden(
        rec,
        Some(&plan()),
        &BTreeMap::new(),
        &Bindings::default(),
        policy,
    )
}

fn text(lines: &[TraceLine]) -> String {
    String::from_utf8(encode(lines).unwrap()).unwrap()
}

/// The root's attributes under `rustev.outcome`, as JSON values.
fn stated(p: &Projected) -> Value {
    let mut out = serde_json::Map::new();
    for (k, a) in &p.lines[0].attributes {
        if let Some(k) = k.strip_prefix("rustev.outcome") {
            let k = k.strip_prefix('.').unwrap_or("");
            out.insert(k.into(), plain(&a.v));
        }
    }
    Value::Object(out)
}

fn plain(v: &TraceValue) -> Value {
    match v {
        TraceValue::Str(s) => json!(s),
        TraceValue::Int(n) => json!(n),
        TraceValue::Bool(b) => json!(b),
        TraceValue::StrArray(a) => json!(a),
        other => panic!("{other:?}"),
    }
}

/// The root's refusal events, each as its attributes.
fn refusals(p: &Projected) -> Vec<Value> {
    p.lines[0]
        .events
        .iter()
        .filter(|e| e.name == trace_fields::event::REFUSAL)
        .map(|e| {
            assert_eq!(e.time_unix_nanos, p.lines[0].start_unix_nanos);
            Value::Object(
                e.attributes
                    .iter()
                    .map(|(k, a)| (k.clone(), plain(&a.v)))
                    .collect(),
            )
        })
        .collect()
}

/// 3.7: each outcome under the default and an all-`allow` policy.
#[tokio::test]
async fn the_actionable_outcomes_reproduce_their_goldens() {
    for name in OUTCOMES {
        let mut rec = decided(name).await;
        if name == "refused" {
            rec = refused_twice(&rec);
        }
        let file = if name == "needs" { "needs-input" } else { name };
        for (suffix, policy) in [("", RedactionPolicy::default()), (".allow", everything())] {
            let p = show(&rec, policy);
            let out = text(&p.lines);
            assert!(!out.contains(CANARY), "{name}");
            golden(&format!("{file}{suffix}.trace.jsonl"), out.as_bytes());
            for line in out.lines() {
                TraceLine::parse_line(line.as_bytes()).unwrap();
            }
            if !suffix.is_empty() {
                for l in &p.lines {
                    let kept = &l.attributes[fixed::WITHHELD].v;
                    assert_eq!(kept, &TraceValue::StrArray(vec![]), "{name} {}", l.name);
                }
            }
        }
    }
}

/// 3.1 to 3.4.
#[tokio::test]
async fn each_outcome_states_who_can_act_and_how() {
    let p = show(&decided("needs").await, RedactionPolicy::default());
    assert_eq!(p.facts.outcome, "needs_input");
    assert_eq!(p.facts.outcome_unresolved_reason, None);
    assert_eq!(
        stated(&p),
        json!({
            "": "needs_input", "addressed_to": "caller", "computed_party": "caller",
            "override": "none", "remediation": "provide_fields", "transient": false,
            "causes": ["input"], "needs_input.fields": ["account.tier"],
            "needs_input.questions": ["ask_tier"],
        })
    );
    let unresolved = decided("unresolved").await;
    let p = show(&unresolved, RedactionPolicy::default());
    assert_eq!(
        stated(&p),
        json!({
            "": "unresolved", "unresolved_reason": "missing_evidence",
            "unresolved_fields": ["payments.events"], "addressed_to": "upstream",
            "computed_party": "upstream", "override": "none", "remediation": "provide_fields",
            "transient": false, "causes": ["input"],
        })
    );
    let refused = refused_twice(&decided("refused").await);
    let p = show(&refused, RedactionPolicy::default());
    assert_eq!(
        stated(&p),
        json!({"": "refused", "addressed_to": "caller", "refusals": 2})
    );
    assert_eq!(
        refusals(&p),
        [
            json!({"check": "message_present", "subject": "ticket.message",
                "addressed_to": "caller", "remediation": "write_a_message", "transient": false}),
            json!({"check": "amount_in_range", "subject": "ticket.amount",
                "addressed_to": "host", "remediation": "lower_the_amount", "transient": true}),
        ]
    );
}

/// 3.2: every cause kind once, sorted; no cause's own name.
#[tokio::test]
async fn causes_are_distinct_sorted_kinds() {
    let rec = with(&decided("unresolved").await, |v| {
        let action = &mut v["unresolved"]["action"];
        action["remediation"] = json!("none");
        action["caused_by"] = json!([
            {"policy": {"site": CANARY}},
            {"capability": {"step": CANARY}},
            {"capability": {"name": CANARY}},
            "deadline",
            {"budget": {"resource": CANARY}},
            {"backend": {"step": CANARY, "origin": "host"}},
            {"input": {"field": CANARY, "provenance": {"accepted": {"classes": []}}}},
            {"input": {"field": "b", "provenance": {"accepted": {"classes": []}}}},
        ]);
    });
    let p = show(&rec, everything());
    let stated = stated(&p);
    assert_eq!(
        stated["causes"],
        json!([
            "backend",
            "budget",
            "capability",
            "deadline",
            "input",
            "policy"
        ])
    );
    assert_eq!(stated["remediation"], "none");
    assert!(!text(&p.lines).contains(CANARY));
}

/// I-1 and section 5, rows 3 to 5.
#[tokio::test]
async fn no_parameter_question_reason_or_continuation_is_exported() {
    for name in OUTCOMES {
        let rec = with(&decided(name).await, |v| {
            let action = match name {
                "needs" => {
                    v["needs_input"]["questions"][0]["text"] = json!(CANARY);
                    &mut v["needs_input"]["action"]
                }
                "unresolved" => &mut v["unresolved"]["action"],
                _ => &mut v["refused"]["refusals"][0]["action"],
            };
            action["remediation"]["params"] =
                json!({"a": {"text": CANARY}, "b": {"list": [{"enum": CANARY}]}});
            action["override"] = json!({"to": "host", "basis": "declared", "reason": CANARY});
        });
        for policy in [RedactionPolicy::default(), everything()] {
            let p = show(&rec, policy);
            let out = text(&p.lines);
            assert!(!out.contains(CANARY), "{name}");
            if let Outcome::NeedsInput(n) = outcome(&rec) {
                let digest = n.continuation.to_string();
                assert!(!out.contains(digest.trim_start_matches("sha256:")));
            }
            if name != "refused" {
                assert_eq!(stated(&p)["override"], "declared", "{name}");
            }
        }
        let (s, ex) = sink(None, SinkConfig::default());
        s.deliver(&rec).await.unwrap();
        settle(&s).await;
        assert!(!format!("{:?}{:?}", ex.0.lock().unwrap(), s.metrics()).contains(CANARY));
    }
    // Section 5, row 8: none of them can be named by a policy.
    for f in ["continuation", "needs_input.text", "refusal.params"] {
        let mut p = RedactionPolicy::default();
        p.fields.push(FieldOverride {
            field: format!("rustev.outcome.{f}"),
            action: Action::Allow,
        });
        assert!(p.validate().is_err(), "{f}");
    }
}

/// Section 5, row 2.
#[tokio::test]
async fn an_unresolved_detail_is_withheld_by_default() {
    let rec = with(&decided("unresolved").await, |v| {
        v["unresolved"]["reason"] = json!({"backend_unavailable": {"detail": CANARY}});
    });
    let p = show(&rec, RedactionPolicy::default());
    assert_eq!(stated(&p)["unresolved_reason"], "backend_unavailable");
    let TraceValue::StrArray(kept) = &p.lines[0].attributes[fixed::WITHHELD].v else {
        panic!("no withheld list");
    };
    assert!(kept.contains(&"rustev.outcome.unresolved_detail".to_string()));
    assert!(!text(&p.lines).contains(CANARY));
}

/// Section 5, row 7.
#[tokio::test]
async fn refusals_beyond_the_event_bound_are_counted() {
    let rec = with(&decided("refused").await, |v| {
        let refusals = v["refused"]["refusals"].as_array_mut().unwrap();
        *refusals = vec![refusals[0].clone(); 130];
    });
    let p = show(&rec, RedactionPolicy::default());
    assert_eq!(stated(&p)["refusals"], 130);
    let CoreEvidence::Recorded(ev) = &rec.core else {
        panic!("no evidence");
    };
    let events = 130 + ev.inputs.len() + ev.judgment.notices.len();
    assert_eq!(p.lines[0].events.len(), 128);
    assert_eq!(p.events_cut, (events - 128) as u64);
}

// The sink (3.6).

#[derive(Default)]
struct Trees(Mutex<Vec<DecisionTelemetry>>);

impl TelemetryExporter for Trees {
    fn export<'a>(
        &'a self,
        batch: &'a [DecisionTelemetry],
    ) -> BoxFuture<'a, Result<(), ExportError>> {
        self.0.lock().unwrap().extend(batch.iter().cloned());
        Box::pin(async { Ok(()) })
    }
    fn export_logs<'a>(
        &'a self,
        _: &'a [rustev_otel::LogRecord],
    ) -> BoxFuture<'a, Result<(), ExportError>> {
        Box::pin(async { Ok(()) })
    }
    fn takes_logs(&self) -> bool {
        true
    }
}

/// A sink with logs on that exports every decision, or only `on`.
fn sink(on: Option<AlwaysSampleOn>, config: SinkConfig) -> (Arc<OtelSink>, Arc<Trees>) {
    let ex = Arc::new(Trees::default());
    let mut sampling = Sampling::default();
    if let Some(t) = on {
        sampling.root = RootSampling::Never;
        sampling.always_sample_on = [t].into_iter().collect();
    }
    let s = OtelSink::with_parts(
        SinkConfig {
            key: Some(test_key()),
            logs: true,
            sampling,
            ..config
        },
        ex.clone(),
        Arc::new(SystemClock::default()),
        Box::new(SeededIds::new(b"082")),
    )
    .unwrap();
    s.register_plan(&plan());
    (Arc::new(s), ex)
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

/// Section 5, rows 1 and 3, and 3.6.1, 3.6.2 and 3.6.4: a required
/// telemetry delivery succeeds and is counted under its party.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_required_delivery_succeeds_and_is_counted_and_logged() {
    for (name, outcome, party, unresolved, body) in [
        ("needs", "needs_input", "caller", 0, "decision needs input"),
        (
            "unresolved",
            "unresolved",
            "upstream",
            1,
            "decision unresolved: missing_evidence",
        ),
        (
            "refused",
            "refused",
            "caller",
            0,
            "decision refused: addressed to caller",
        ),
    ] {
        let (s, ex) = sink(None, SinkConfig::default());
        let tee = TeeSink {
            primary: Arc::new(Primary::default()),
            telemetry: s.clone(),
            require_telemetry: true,
            telemetry_timeout_ms: 5_000,
        };
        assert!(decide(name, Arc::new(tee)).await, "{name}");
        settle(&s).await;
        assert!(s.stats().decisions_lost.is_empty(), "{name}");
        let trees = ex.0.lock().unwrap();
        let bodies: Vec<_> = trees[0].logs.iter().map(|l| l.body.as_str()).collect();
        assert_eq!(bodies, [body]);
        assert_eq!(trees[0].logs[0].severity_text, "WARN");
        let m = s.metrics();
        let plan_id = trees[0].lines[0].attributes["rustev.plan.id"].v.clone();
        let count = m.counter(
            name::DECISIONS,
            &[
                ("rustev.addressed_to", party),
                ("rustev.outcome", outcome),
                ("rustev.plan.id", plan_id.as_str().unwrap()),
                ("rustev.termination", "judged"),
            ],
        );
        assert_eq!(count, 1, "{name}");
        let count = m.counter(
            name::UNRESOLVED,
            &[
                ("rustev.outcome.unresolved_reason", "missing_evidence"),
                ("rustev.plan.id", plan_id.as_str().unwrap()),
                ("scope", "outcome"),
            ],
        );
        assert_eq!(count, unresolved, "{name}");
    }
}

/// Section 5, row 6, and 3.6.3. The records' own steps are set aside: an
/// unresolved step alone keeps a trace too.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_sampling_triggers_cover_the_actionable_outcomes() {
    for (name, trigger, other) in [
        ("needs", AlwaysSampleOn::Unresolved, AlwaysSampleOn::Refusal),
        (
            "unresolved",
            AlwaysSampleOn::Unresolved,
            AlwaysSampleOn::Refusal,
        ),
        (
            "refused",
            AlwaysSampleOn::Refusal,
            AlwaysSampleOn::Unresolved,
        ),
    ] {
        let mut rec = decided(name).await;
        let CoreEvidence::Recorded(ev) = &mut rec.core else {
            panic!("no evidence");
        };
        ev.steps.clear();
        for (on, sampled_out) in [(trigger, 0), (other, 1)] {
            let (s, _) = sink(Some(on), SinkConfig::default());
            s.deliver(&rec).await.unwrap();
            assert_eq!(s.stats().sampled_out, sampled_out, "{name} {on:?}");
        }
    }
}
