//! Spec 081: the step spans of the kinds 080 left unknown, and the negative
//! cases of its section 5. SYNTHETIC only.

mod common;

use std::collections::BTreeMap;
use std::sync::Arc;

use common::host::*;
use common::*;
use rustev_contract::definition::{Definition, Determinism, Operation, StepBody};
use rustev_contract::descriptor::{
    BackendDescriptor, InputExcess, InputLimit, OperationSupport, OutputKind, ScreenProfile,
    ScreenScope,
};
use rustev_contract::evidence::EvidenceRecord;
use rustev_contract::output::{RankingScores, RawOutput, ScreenUnits};
use rustev_contract::plan::Plan;
use rustev_contract::redaction::{Action, FieldClass, FieldOverride, RedactionPolicy};
use rustev_contract::run::{
    Charge, CoreEvidence, CostBound, CostModel, RequestResult, RunRecord, Termination,
};
use rustev_contract::snapshot::Snapshot;
use rustev_contract::time::Timestamp;
use rustev_contract::trace::{TraceEvent, TraceLine, TraceValue};
use rustev_contract::{Document, Identified, schema, trace_fields};
use rustev_core::seams::{
    AdapterFailure, AttemptCall, AttemptReport, BoxFuture, CancelAck, CancelSignal,
    DecisionBackend, EvidenceSink, RemoteEnd,
};
use rustev_core::{Compiled, compile};
use rustev_otel::jsonl::encode;
use rustev_otel::metrics::name;
use rustev_otel::{Bindings, Projected};
use rustev_runtime::{Decided, DecisionRequest, ManualClock, Runtime, RuntimeConfig, SinkPolicy};
use serde_json::{Value, json};

const CANARY: &str = "CANARY-081";
const CORE: &str = "../../crates/rustev-core/tests/golden";
const LODGING: &str = "../../packages/rustev-pkg-lodging/tests/evidence_quality";

fn s(v: &str) -> TraceValue {
    TraceValue::Str(v.into())
}

fn n(v: i64) -> TraceValue {
    TraceValue::Int(v)
}

fn attr<'a>(l: &'a TraceLine, k: &str) -> Option<&'a TraceValue> {
    l.attributes.get(k).map(|a| &a.v)
}

fn read(path: &str) -> Vec<u8> {
    let mut b = std::fs::read(here(path)).unwrap_or_else(|e| panic!("{path}: {e}"));
    while b.last() == Some(&b'\n') {
        b.pop();
    }
    b
}

fn show(rec: &RunRecord, plan: Option<&Plan>, policy: RedactionPolicy) -> Projected {
    project_golden(rec, plan, &BTreeMap::new(), &Bindings::default(), policy)
}

/// The default policy.
fn plain(rec: &RunRecord, plan: Option<&Plan>) -> Projected {
    show(rec, plan, RedactionPolicy::default())
}

/// A policy that allows every field of the catalogue by name.
fn everything() -> RedactionPolicy {
    allowing(&["rustev."])
}

/// The same for what spec 081 added under `prefixes`, and all it did not add.
fn allowing(prefixes: &[&str]) -> RedactionPolicy {
    let names: Vec<&str> = trace_fields::CATALOGUE
        .iter()
        .map(|e| e.name)
        .filter(|n| added_by_080(n) || added_by_081(n))
        .filter(|n| !added_by_081(n) || prefixes.iter().any(|p| n.starts_with(p)))
        .collect();
    allow_all(&names)
}

fn step<'a>(p: &'a Projected, id: &str) -> &'a TraceLine {
    let found: Vec<_> = p
        .lines
        .iter()
        .filter(|l| l.name == "rustev.step" && attr(l, "rustev.step.id") == Some(&s(id)))
        .collect();
    assert_eq!(found.len(), 1, "one span for {id}");
    found[0]
}

fn attempts<'a>(p: &'a Projected, step: &TraceLine) -> Vec<&'a TraceLine> {
    p.lines
        .iter()
        .filter(|l| l.name == "rustev.attempt" && l.parent_span_id.as_ref() == Some(&step.span_id))
        .collect()
}

fn text(lines: &[TraceLine]) -> String {
    String::from_utf8(encode(lines).unwrap()).unwrap()
}

fn evidence(rec: &mut RunRecord) -> &mut EvidenceRecord {
    match &mut rec.core {
        CoreEvidence::Recorded(e) => e,
        CoreEvidence::NotProduced => panic!("no evidence"),
    }
}

/// A committed evidence record in the committed minimal `rustev.run/3`.
fn run_of(evidence: &str) -> RunRecord {
    let mut rec = RunRecord::parse(&read(&format!("{LODGING}/minimal/run.json"))).unwrap();
    let ev = EvidenceRecord::parse(&read(evidence)).unwrap();
    rec.decision_id = ev.decision_id.clone();
    rec.plan_id = ev.plan_id.clone();
    rec.core = CoreEvidence::Recorded(Box::new(ev));
    RunRecord::parse(&rec.record_canonical().unwrap()).unwrap()
}

// `screen` (3.2).

/// A screener that blocks a text holding `BLOCK`, fails on one holding
/// `FAIL` and passes the rest.
struct Screener(BackendDescriptor);

impl DecisionBackend for Screener {
    fn descriptor(&self) -> &BackendDescriptor {
        &self.0
    }
    fn cost_model(&self) -> CostModel {
        CostModel::Bounded
    }
    fn cost_bound(&self, _: &[u8]) -> CostBound {
        CostBound::Bounded { max_units: 1 }
    }
    fn infer<'a>(&'a self, call: AttemptCall<'a>) -> BoxFuture<'a, AttemptReport> {
        let request = String::from_utf8(call.projection.to_vec()).unwrap();
        Box::pin(async move {
            let blocked = request.contains("BLOCK");
            AttemptReport {
                result: if request.contains("FAIL") {
                    Err((AdapterFailure::Permanent, format!("{CANARY}-failure")))
                } else {
                    Ok(RawOutput::Screen {
                        blocked,
                        categories: if blocked {
                            vec!["injection".into()]
                        } else {
                            vec![]
                        },
                        units: ScreenUnits::NotReported,
                    })
                },
                charge: Charge::Observed { units: 1 },
                cancel: CancelAck::NotRequested,
                remote: RemoteEnd::Finished,
            }
        })
    }
}

fn screener() -> BackendDescriptor {
    BackendDescriptor {
        ranking: None,
        schema: schema::BACKEND.into(),
        backend_id: "screen".into(),
        artifact: serde_json::from_value(json!(format!("sha256:{}", "b".repeat(64)))).unwrap(),
        operations: vec![OperationSupport {
            operation: Operation::Proposition,
            output: OutputKind::Screen,
            max_options: 2,
            isolation: None,
            screen: Some(ScreenProfile {
                policy_version: "synthetic/1".into(),
                categories: vec!["injection".into()],
                max_text_bytes: 48,
                text_unit_bytes: 16,
                scope: ScreenScope::Value,
            }),
        }],
        input_limit: InputLimit {
            max_bytes: 65_536,
            on_excess: InputExcess::Refuse,
        },
        determinism: Determinism::Bitwise,
    }
}

fn screening_plan() -> Compiled {
    let d = Definition::parse(&read(&format!("{CORE}/screening.definition.json"))).unwrap();
    compile(&d, &[screener()], &[]).unwrap()
}

async fn screened(request: &str, sink: Arc<dyn EvidenceSink>) -> Decided {
    let provenance = |p: &str, field: &str, value: serde_json::Value| {
        json!({"field": field, "value": value, "provenance": p,
            "as_of_ms": 1_790_164_800_000_i64, "source": "synthetic"})
    };
    let snapshot = json!({"schema": "rustev.snapshot/1", "entries": [
        provenance("user-supplied", "request", json!({"text": request, "behaviour_text": ""})),
        provenance("third-party", "candidates", json!([
            {"id": "a", "description": format!("BLOCK {CANARY}")},
            {"id": "b", "description": format!("FAIL {CANARY}")},
        ])),
    ]});
    decide(
        Arc::new(Screener(screener())),
        screening_plan(),
        snapshot,
        sink,
    )
    .await
}

async fn decide(
    backend: Arc<dyn DecisionBackend>,
    plan: Compiled,
    snapshot: Value,
    sink: Arc<dyn EvidenceSink>,
) -> Decided {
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
    .backend(backend, 1)
    .build()
    .unwrap();
    let prepared = rt.prepare(plan).unwrap();
    rt.decide(
        &prepared,
        DecisionRequest {
            decision_id: "d-081".into(),
            snapshot: Snapshot::parse(&serde_json::to_vec(&snapshot).unwrap()).unwrap(),
            evaluation_time: Timestamp::from_ms(1_790_164_800_000).unwrap(),
            deadline_ms: None,
            principal_handle: vec![],
        },
        &CancelSignal::new(),
    )
    .await
    .unwrap()
}

/// A decision whose screens pass, find an empty text, block and fail.
async fn screened_run() -> (RunRecord, Plan) {
    let d = screened(&format!("Hello {CANARY}"), Primary::new(ALL)).await;
    ((*d.record).clone(), screening_plan().plan)
}

fn results(l: &TraceLine) -> Vec<(TraceValue, TraceValue, TraceValue)> {
    l.events
        .iter()
        .filter(|e| e.name == trace_fields::event::SCREENING_RESULT)
        .map(|e: &TraceEvent| {
            assert_eq!(e.attributes.len(), 3, "{e:?}");
            let v = |k: &str| e.attributes[k].v.clone();
            (v("field"), v("verdict"), v("consequence"))
        })
        .collect()
}

fn counts(l: &TraceLine) -> [Option<&TraceValue>; 4] {
    ["pass", "blocked", "unavailable", "empty"]
        .map(|v| attr(l, &format!("rustev.screening.count.{v}")))
}

/// Section 1's second row: the core's committed evidence with its plan.
#[test]
fn a_plan_that_screens_inputs_projects() {
    let plan = Plan::parse(&read(&format!("{CORE}/screening.plan.json"))).unwrap();
    let rec = run_of(&format!("{CORE}/screening.eval.pass.json"));
    let p = plain(&rec, Some(&plan));
    let kinds: Vec<_> = p
        .lines
        .iter()
        .filter(|l| l.name == "rustev.step")
        .map(|l| (attr(l, "rustev.step.id"), attr(l, "rustev.step.kind")))
        .collect();
    let row = |id: &str, kind: &str| (s(id), s(kind));
    let want = [
        row("screen:caller_text:0", "screen"),
        row("screen:behaviour:0", "screen"),
        row("screen:catalogue:0:items", "exact"),
        row("screen:catalogue:0", "screen"),
    ];
    assert_eq!(
        kinds,
        want.iter()
            .map(|(i, k)| (Some(i), Some(k)))
            .collect::<Vec<_>>()
    );
    // A step the plan does not hold is still unknown, however it is named.
    let redactor =
        rustev_contract::redaction::Redactor::new(RedactionPolicy::default(), Some(test_key()))
            .unwrap();
    for id in ["screen:catalogue:9", "screen:catalogue:9:items", "x:items"] {
        let mut rec = rec.clone();
        evidence(&mut rec).steps[2].step = id.into();
        let r = rustev_otel::project(
            &rustev_otel::ProjectionInput {
                record: &rec,
                plan: Some(&plan),
                exchanges: &BTreeMap::new(),
                bindings: &Bindings::default(),
                anchor: rustev_otel::Anchor {
                    unix_nanos: ANCHOR_NANOS,
                    kind: rustev_otel::AnchorKind::Begin,
                },
                root: rustev_otel::RootIds {
                    trace_id: [1; 16],
                    span_id: [2; 8],
                    parent_span_id: None,
                },
                value_bound: 4096,
            },
            &redactor,
            &mut rustev_otel::SeededIds::new(b"x"),
        );
        assert!(r.is_err(), "{id}");
    }
}

#[tokio::test]
async fn a_screen_step_states_its_verdicts_and_one_span_holds_a_list() {
    let (rec, plan) = screened_run().await;
    let p = plain(&rec, Some(&plan));

    let caller = step(&p, "screen:caller_text:0");
    assert_eq!(attr(caller, "rustev.step.kind"), Some(&s("screen")));
    assert_eq!(attr(caller, "rustev.step.backend_id"), Some(&s("screen")));
    assert_eq!(attr(caller, "rustev.step.status"), Some(&s("resolved")));
    assert_eq!(attr(caller, "rustev.step.result"), Some(&s("output")));
    assert_eq!(
        attr(caller, "rustev.screening.entry"),
        Some(&s("caller_text"))
    );
    assert_eq!(
        counts(caller),
        [Some(&n(1)), Some(&n(0)), Some(&n(0)), Some(&n(0))]
    );
    assert_eq!(
        results(caller),
        [(s("input:request/text"), s("pass"), s("none"))]
    );
    let a = attempts(&p, caller);
    assert_eq!(a.len(), 1);
    assert!(attr(a[0], "rustev.attempt.id").is_some());

    // An empty text needs no request.
    let behaviour = step(&p, "screen:behaviour:0");
    assert_eq!(
        counts(behaviour),
        [Some(&n(0)), Some(&n(0)), Some(&n(0)), Some(&n(1))]
    );
    assert!(attempts(&p, behaviour).is_empty());

    // Two items, one span; what the items do not share is not stated.
    let list = step(&p, "screen:catalogue:0");
    assert_eq!(
        counts(list),
        [Some(&n(0)), Some(&n(1)), Some(&n(1)), Some(&n(0))]
    );
    let field = s("input:candidates[]/description");
    assert_eq!(
        results(list),
        [
            (field.clone(), s("blocked"), s("drop_text")),
            (field, s("unavailable"), s("skip_generation")),
        ]
    );
    for k in [
        "status",
        "unresolved_reason",
        "result",
        "target",
        "instance",
    ] {
        assert!(attr(list, &format!("rustev.step.{k}")).is_none(), "{k}");
    }
    assert_eq!(p.facts.step_unresolved_reasons.len(), 1);
    assert_eq!(attempts(&p, list).len(), 2);
    assert!(p.facts.attempts.iter().all(|a| a.step_kind == "screen"));
}

/// Section 5, row 2, and I-1 under a policy that allows every field.
#[tokio::test]
async fn no_text_digest_item_id_or_category_of_a_screen_is_exported() {
    let (rec, plan) = screened_run().await;
    let mut rec = rec;
    // Item ids that no other exported value holds, wherever the record has
    // them.
    let bytes = String::from_utf8(rec.record_canonical().unwrap()).unwrap();
    assert!(bytes.contains("d-081/screen:catalogue:0/a/1"), "{bytes}");
    let bytes = bytes
        .replace("\"a\"", "\"zqitem-a\"")
        .replace(
            "d-081/screen:catalogue:0/a/",
            "d-081/screen:catalogue:0/zqitem-a/",
        )
        .replace("\"b\"", "\"zqitem-b\"")
        .replace(
            "d-081/screen:catalogue:0/b/",
            "d-081/screen:catalogue:0/zqitem-b/",
        );
    assert!(bytes.matches("zqitem-").count() >= 8);
    rec = RunRecord::parse(bytes.as_bytes()).unwrap();
    let screening = evidence(&mut rec).screening.clone().unwrap();
    assert_eq!(screening.len(), 4);
    for plan in [Some(&plan), None] {
        for policy in [everything(), RedactionPolicy::default()] {
            let p = show(&rec, plan, policy);
            assert_eq!(attempts(&p, step(&p, "screen:catalogue:0")).len(), 2);
            let out = format!("{}{:?}", text(&p.lines), p.facts);
            for forbidden in ["zqitem", "injection"] {
                assert!(!out.contains(forbidden), "{forbidden}: {out}");
            }
            for e in &screening {
                let d = e.text_digest.as_str().trim_start_matches("sha256:");
                assert!(!out.contains(d), "{d}");
            }
        }
    }
    // The failure detail is 028's, withheld unless the host names it.
    assert!(!text(&plain(&rec, Some(&plan)).lines).contains(CANARY));
}

/// 3.1.4 and 3.1.5.
#[tokio::test]
async fn a_screen_without_evidence_or_without_a_plan() {
    let (rec, plan) = screened_run().await;
    // The record's own evidence names the kind.
    let bare = plain(&rec, None);
    let list = step(&bare, "screen:catalogue:0");
    assert_eq!(attr(list, "rustev.step.kind"), Some(&s("screen")));
    assert_eq!(results(list).len(), 2);
    let items = step(&bare, "screen:catalogue:0:items");
    assert_eq!(attr(items, "rustev.step.kind"), Some(&s("unknown")));

    // A cancelled decision keeps the span, kind and attempts, and has no
    // counts rather than zeros.
    let mut gone = rec.clone();
    gone.termination = Termination::Cancelled;
    gone.core = CoreEvidence::NotProduced;
    let p = plain(&gone, Some(&plan));
    let list = step(&p, "screen:catalogue:0");
    assert_eq!(attr(list, "rustev.step.kind"), Some(&s("screen")));
    assert_eq!(attempts(&p, list).len(), 2);
    assert!(attr(list, "rustev.screening.entry").is_none());
    assert_eq!(counts(list), [None; 4]);
}

/// A refusal ends the decision: the screens it withdrew keep a span without
/// counts.
#[tokio::test]
async fn a_blocked_text_that_refuses_states_its_consequence() {
    let d = screened(&format!("BLOCK {CANARY}"), Primary::new(ALL)).await;
    let plan = screening_plan().plan;
    let p = plain(&d.record, Some(&plan));
    assert_eq!(attr(&p.lines[0], "rustev.outcome"), Some(&s("refused")));
    assert_eq!(
        results(step(&p, "screen:caller_text:0")),
        [(s("input:request/text"), s("blocked"), s("refuse"))]
    );
    assert!(
        d.record
            .requests
            .iter()
            .any(|r| r.result == RequestResult::Withdrawn)
    );
    let list = step(&p, "screen:catalogue:0");
    assert_eq!(counts(list), [None; 4]);
    assert!(!text(&p.lines).contains(CANARY));
}

/// Section 5, row 1.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_plan_that_screens_inputs_keeps_its_required_telemetry() {
    let plan = screening_plan().plan;
    let request = format!("Hello {CANARY}");
    let alone = Primary::new(ALL);
    screened(&request, alone.clone()).await;
    let (otel, ex) = telemetry(&plan);
    let primary = Primary::new(ALL);
    screened(&request, tee(primary.clone(), otel.clone(), true)).await;
    settle(&otel).await;
    // I-2: telemetry changes no record byte.
    assert_eq!(*alone.got.lock().unwrap(), *primary.got.lock().unwrap());
    assert!(otel.stats().decisions_lost.is_empty());
    let trees = ex.0.lock().unwrap();
    assert_eq!(trees.len(), 1);
    let out = text(&trees[0].lines);
    assert!(out.contains("\"screen\"") && !out.contains(CANARY), "{out}");
    let m = otel.metrics();
    assert_eq!(m.counter_total(name::SCREENING), 4);
    assert!(m.instruments.contains_key(name::SCREENING_UNITS));
}

// `corroborate` (3.7).

fn lodging_plan() -> Plan {
    Plan::parse(&read(&format!("{LODGING}/plan.json"))).unwrap()
}

#[test]
fn a_corroborate_step_states_its_outcome_grades_and_checks() {
    let plan = lodging_plan();
    for (file, outcome, after, checks) in [
        ("corroborated", "corroborated", "cached", [1, 0, 0]),
        ("contradicted", "contradicted", "hint", [0, 1, 0]),
    ] {
        let mut rec = run_of(&format!("{LODGING}/evidence/{file}.json"));
        for plan in [Some(&plan), None] {
            let p = plain(&rec, plan);
            let l = step(&p, "district_ok");
            assert_eq!(attr(l, "rustev.step.kind"), Some(&s("corroborate")));
            let a = |k: &str| attr(l, &format!("rustev.corroboration.{k}"));
            assert_eq!(a("outcome"), Some(&s(outcome)));
            assert_eq!(a("grade_before"), Some(&s("hint")));
            assert_eq!(a("grade_after"), Some(&s(after)));
            for (k, want) in ["supports", "contradicts", "no_evidence"]
                .iter()
                .zip(checks)
            {
                assert_eq!(a(&format!("count.{k}")), Some(&n(want)), "{file} {k}");
            }
        }
        // I-1: neither the claim's digest nor a read's, under any policy.
        let digests: Vec<String> = evidence(&mut rec)
            .steps
            .iter()
            .filter_map(|s| s.corroboration.as_ref())
            .flat_map(|c| {
                c.checks
                    .iter()
                    .flat_map(|x| x.reads.iter().filter_map(|r| r.digest.clone()))
                    .chain([c.claim_digest.clone()])
            })
            .collect();
        assert_eq!(digests.len(), 3);
        let out = text(&show(&rec, Some(&plan), everything()).lines);
        for d in digests {
            assert!(!out.contains(d.trim_start_matches("sha256:")), "{d}");
        }
    }
}

// `extract` (3.4) and `accept_model_derived` (3.5).

const CONFORMANCE: &str = "../../tools/rustev-conformance";

fn extraction_plan() -> Plan {
    let path = format!("{CONFORMANCE}/fixtures/capture/capture-rules-first.plan.json");
    Plan::parse(&read(&path)).unwrap()
}

/// The conformance suite's rules-first decision, `partial` or `skipped`.
fn extracted(case: &str) -> RunRecord {
    let path =
        format!("{CONFORMANCE}/expected/runtime/runtime.rules-first-{case}/embedded.record.json");
    let rec = RunRecord::parse(&read(&path)).unwrap();
    assert_eq!(rec.plan_id, extraction_plan().id().unwrap());
    rec
}

/// `rec` with its extraction and acceptance evidence changed; the changed
/// record still has to parse.
fn changed(rec: &RunRecord, change: impl Fn(&mut Value, &mut Value)) -> RunRecord {
    let mut v: Value = serde_json::from_slice(&rec.record_canonical().unwrap()).unwrap();
    let core = &mut v["core"]["recorded"];
    let (mut e, mut a) = (core["extraction"][0].take(), core["acceptance"][0].take());
    change(&mut e, &mut a);
    core["extraction"][0] = e;
    core["acceptance"][0] = a;
    let rec: RunRecord = serde_json::from_value(v).unwrap();
    RunRecord::parse(&rec.record_canonical().unwrap()).unwrap()
}

fn extraction<'a>(l: &'a TraceLine, k: &str) -> Option<&'a TraceValue> {
    attr(l, &format!("rustev.extraction.{k}"))
}

fn origins(l: &TraceLine) -> [Option<&TraceValue>; 3] {
    ["extracted", "fallback", "absent"].map(|o| extraction(l, &format!("count.{o}")))
}

/// Each field event as `field origin reason derivation rejected`.
fn fields(l: &TraceLine) -> Vec<String> {
    l.events
        .iter()
        .filter(|e| e.name == trace_fields::event::EXTRACTION_FIELD)
        .map(|e| {
            let v = |k: &str| match e.attributes.get(k).map(|a| &a.v) {
                Some(TraceValue::Str(s)) => s.clone(),
                Some(TraceValue::Int(n)) => n.to_string(),
                None => "-".into(),
                other => panic!("{other:?}"),
            };
            ["field", "origin", "reason", "derivation", "rejected"]
                .map(v)
                .join(" ")
        })
        .collect()
}

/// Section 5, row 6, and the counterpart whose request ran.
#[test]
fn an_extract_step_states_its_request_and_every_field() {
    let plan = extraction_plan();
    for plan in [Some(&plan), None] {
        let p = plain(&extracted("partial"), plan);
        let l = step(&p, "request_filters");
        assert_eq!(attr(l, "rustev.step.kind"), Some(&s("extract")));
        assert_eq!(extraction(l, "request_outcome"), Some(&s("succeeded")));
        assert_eq!(extraction(l, "request_reason"), None);
        assert_eq!(extraction(l, "fallback"), Some(&s("bound")));
        assert_eq!(origins(l), [Some(&n(4)), Some(&n(1)), Some(&n(0))]);
        assert_eq!(
            fields(l),
            [
                "window extracted - model-derived 0",
                "party_size extracted - model-derived 0",
                "features extracted - model-derived 0",
                "area_name fallback - exact-derived 0",
                "insufficient extracted - model-derived 0",
            ]
        );
        assert_eq!(attempts(&p, l).len(), 1);
        assert_eq!(p.facts.attempts[0].step_kind, "extract");

        let p = plain(&extracted("skipped"), plan);
        let l = step(&p, "request_filters");
        assert_eq!(attr(l, "rustev.step.kind"), Some(&s("extract")));
        assert_eq!(extraction(l, "request_outcome"), Some(&s("skipped")));
        assert_eq!(extraction(l, "request_reason"), Some(&s("rules_filled")));
        assert_eq!(origins(l), [Some(&n(0)), Some(&n(2)), Some(&n(3))]);
        assert_eq!(fields(l)[0], "window absent fallback_no_match - 0");
        assert!(attempts(&p, l).is_empty());
    }
}

/// Section 5, row 5, a failed request, and a step without a fallback.
#[test]
fn an_extract_request_that_gave_nothing_says_why_once() {
    let plan = extraction_plan();
    let absent = |e: &mut Value, reason: Value| {
        e["fallback"] = json!("none");
        for f in e["fields"].as_array_mut().unwrap() {
            *f = json!({"name": f["name"], "origin": {"absent": {"reason": reason}},
                "rejected": [], "items": [], "calibration": "none",
                "distribution": {"absent": {"reason": "not_returned"}}});
        }
    };
    let failed = json!({"request_failed": {"reason": "deadline_exceeded"}});
    for (outcome, reason, want, field) in [
        (
            json!({"withheld": {"reason": "screen_blocked"}}),
            json!("screen_blocked"),
            ["withheld", "screen_blocked"],
            "screen_blocked",
        ),
        (
            json!({"withheld": {"reason": failed}}),
            failed.clone(),
            ["withheld", "request_failed"],
            "request_failed",
        ),
        (
            json!({"failed": {"reason": "deadline_exceeded"}}),
            failed.clone(),
            ["failed", "deadline_exceeded"],
            "request_failed",
        ),
    ] {
        let rec = changed(&extracted("skipped"), |e, _| {
            e["request_outcome"] = outcome.clone();
            absent(e, reason.clone());
        });
        let p = plain(&rec, Some(&plan));
        let l = step(&p, "request_filters");
        assert_eq!(extraction(l, "request_outcome"), Some(&s(want[0])));
        assert_eq!(extraction(l, "request_reason"), Some(&s(want[1])));
        assert_eq!(extraction(l, "fallback"), Some(&s("none")));
        assert_eq!(origins(l), [Some(&n(0)), Some(&n(0)), Some(&n(5))]);
        let all = fields(l);
        assert_eq!(all.len(), 5);
        for f in all {
            assert!(f.ends_with(&format!(" absent {field} - 0")), "{f}");
        }
    }
}

#[test]
fn an_accept_step_states_its_outcome_cause_validation_and_origin() {
    let plan = extraction_plan();
    let fault = json!({"fault": {"backend_unavailable": {"detail": CANARY}}});
    let host = json!({"host_extracted": {}});
    for (outcome, validation, origin, want) in [
        (
            json!("accepted"),
            json!("passed"),
            json!("extracted"),
            ["accepted", "-", "passed", "extracted"],
        ),
        (
            json!("passed_through"),
            json!("not_applied"),
            json!("supplied"),
            ["passed_through", "-", "not_applied", "supplied"],
        ),
        (
            json!({"dropped": {"cause": {"absence": "too_long"}}}),
            json!("not_applied"),
            Value::Null,
            ["dropped", "absence", "not_applied", "-"],
        ),
        (
            json!({"dropped": {"cause": "validation_failed"}}),
            json!("failed"),
            json!("fallback"),
            ["dropped", "validation_failed", "failed", "fallback"],
        ),
        (
            json!("unresolved"),
            fault,
            host,
            ["unresolved", "-", "fault", "host_extracted"],
        ),
    ] {
        let rec = changed(&extracted("partial"), |_, a| {
            a["outcome"] = outcome.clone();
            a["validation"] = validation.clone();
            a.as_object_mut().unwrap().remove("origin");
            if !origin.is_null() {
                a["origin"] = origin.clone();
            }
        });
        for plan in [Some(&plan), None] {
            let p = plain(&rec, plan);
            let l = step(&p, "window_ok");
            let kind = s("accept_model_derived");
            assert_eq!(attr(l, "rustev.step.kind"), Some(&kind));
            let a = |k: &str| attr(l, &format!("rustev.acceptance.{k}"));
            assert_eq!(a("field"), Some(&s("step:request_filters/window")));
            for (k, want) in ["outcome", "cause", "validation", "origin"]
                .iter()
                .zip(want)
            {
                assert_eq!(a(k), (want != "-").then_some(&s(want)), "{k}");
            }
            assert!(!text(&p.lines).contains(CANARY));
        }
    }
}

/// Section 5, row 7 (I-1).
#[test]
fn no_retained_value_mass_digest_or_provider_text_is_exported() {
    let digest = |c: char| format!("sha256:{}", c.to_string().repeat(64));
    let rec = changed(&extracted("partial"), |e, a| {
        e["fallback"]["identity"] = json!(digest('1'));
        for f in e["fields"].as_array_mut().unwrap() {
            f["value"] = json!(CANARY);
            f["value_digest"] = json!(digest('2'));
            f["subfield"] = json!(CANARY);
            f["provider_reported"] = json!(CANARY);
            f["distribution"] = json!({"masses": [0.123454321]});
            f["items"] = json!([{"index": 0, "value": CANARY, "value_digest": digest('3'),
                "calibration": "none", "distribution": {"masses": [0.123454321]}}]);
            f["rejected"] =
                json!([{"index": 1, "reason": "too_long", "value_digest": digest('4')}]);
        }
        a["value_read"] = json!({"value": CANARY, "value_digest": digest('5')});
        a["origin"] = json!({"host_extracted": {"producer":
            {"artifact_id": digest('6'), "template_digest": digest('7'), "produced_at_ms": 987654321}}});
    });
    for policy in [everything(), RedactionPolicy::default()] {
        let p = show(&rec, Some(&extraction_plan()), policy);
        assert!(fields(step(&p, "request_filters"))[0].ends_with(" 1"));
        let out = format!("{}{:?}", text(&p.lines), p.facts);
        for c in ['1', '2', '3', '4', '5', '6', '7'] {
            assert!(!out.contains(&c.to_string().repeat(64)), "{c}");
        }
        for forbidden in [CANARY, "123454321", "987654321"] {
            assert!(!out.contains(forbidden), "{forbidden}: {out}");
        }
    }
}

/// 3.1.4, and the operation name of 3.4.
#[test]
fn an_extract_step_without_evidence_keeps_its_attempt() {
    let plan = extraction_plan();
    let mut rec = extracted("partial");
    let backend = rec.requests[0].attempts[0].backend_id.clone();
    let mut bindings = Bindings::default();
    bindings.providers.insert(backend, "synthetic".into());
    for gone in [false, true] {
        if gone {
            rec.termination = Termination::Cancelled;
            rec.core = CoreEvidence::NotProduced;
        }
        let policy = RedactionPolicy::default();
        let p = project_golden(&rec, Some(&plan), &BTreeMap::new(), &bindings, policy);
        let l = step(&p, "request_filters");
        assert_eq!(attr(l, "rustev.step.kind"), Some(&s("extract")));
        assert_eq!(extraction(l, "request_outcome").is_none(), gone);
        assert_eq!(origins(l)[0].is_none(), gone);
        let a = attempts(&p, l);
        assert_eq!(a.len(), 1);
        assert_eq!(attr(a[0], "gen_ai.operation.name"), Some(&s("extract")));
    }
}

// `rank` and `select` (3.6).

/// Answers each request with `answer` of its projection.
struct Ranker(BackendDescriptor, fn(&Value) -> Option<RawOutput>);

impl DecisionBackend for Ranker {
    fn descriptor(&self) -> &BackendDescriptor {
        &self.0
    }
    fn cost_model(&self) -> CostModel {
        CostModel::Bounded
    }
    fn cost_bound(&self, _: &[u8]) -> CostBound {
        CostBound::Bounded { max_units: 1 }
    }
    fn infer<'a>(&'a self, call: AttemptCall<'a>) -> BoxFuture<'a, AttemptReport> {
        let answer = (self.1)(&serde_json::from_slice(call.projection).unwrap());
        Box::pin(async move {
            AttemptReport {
                result: answer.ok_or((AdapterFailure::Permanent, format!("{CANARY}-failure"))),
                charge: Charge::Observed { units: 1 },
                cancel: CancelAck::NotRequested,
                remote: RemoteEnd::Finished,
            }
        })
    }
}

fn ranker() -> BackendDescriptor {
    let mut d = screener();
    d.backend_id = "ranker".into();
    d.ranking = serde_json::from_value(json!({
        "modes": ["listwise", "pointwise", "pairwise"], "max_candidates": 32,
        "listwise_scores": "optional", "listwise_partial": "possible"
    }))
    .unwrap();
    d
}

/// The core's ranking definition in `mode`: a filter, the model ranking of
/// its pool, and a selection of 3 with a backfill.
fn ranking_plan(mode: Value) -> Compiled {
    let path = format!("{CORE}/ranking.listwise.plan.json");
    let mut d = Plan::parse(&read(&path)).unwrap().definition;
    let StepBody::Rank(r) = &mut d.steps[1].body else {
        panic!("a rank step");
    };
    r.mode = serde_json::from_value(mode).unwrap();
    compile(&d, &[ranker()], &[]).unwrap()
}

/// Candidate ids that no other exported value holds.
const IDS: [&str; 3] = ["zqc-a", "zqc-b", "zqc-c"];

async fn ranked(
    mode: Value,
    ids: &[&str],
    answer: fn(&Value) -> Option<RawOutput>,
    sink: Arc<dyn EvidenceSink>,
) -> (RunRecord, Plan) {
    let items: Vec<Value> = ids.iter().map(|id| json!({"id": id})).collect();
    let snapshot = json!({"schema": "rustev.snapshot/1", "entries": [
        {"field": "items", "value": items, "provenance": "system-of-record",
            "as_of_ms": 1_790_164_800_000_i64, "source": "synthetic"}
    ]});
    let plan = ranking_plan(mode);
    let backend = Arc::new(Ranker(ranker(), answer));
    let d = decide(backend, plan.clone(), snapshot, sink).await;
    ((*d.record).clone(), plan.plan)
}

/// The backend ranks only the second candidate.
fn second_only(_: &Value) -> Option<RawOutput> {
    Some(RawOutput::Ranking {
        ids: vec![IDS[1].into()],
        scores: RankingScores::None,
    })
}

fn listwise() -> Value {
    json!({"listwise": {"scores": "optional"}})
}

/// `rustev.<prefix>.<key>` for each of `keys`, `-` where absent.
fn stated(l: &TraceLine, prefix: &str, keys: &[&str]) -> Vec<String> {
    keys.iter()
        .map(|k| match attr(l, &format!("rustev.{prefix}.{k}")) {
            None => "-".into(),
            Some(TraceValue::Str(s)) => s.clone(),
            Some(TraceValue::Int(n)) => n.to_string(),
            Some(TraceValue::Bool(b)) => b.to_string(),
            Some(other) => panic!("{k}: {other:?}"),
        })
        .collect()
}

const RANKING: &[&str] = &[
    "mode",
    "count.pool",
    "count.ranked",
    "count.unranked",
    "count.dropped",
    "partial",
    "score_disagreements",
    "comparisons",
    "inconsistent_pairs",
    "cyclic_triples",
];
const SELECTION: &[&str] = &[
    "k",
    "shortfall",
    "count.model",
    "count.backfill",
    "model",
    "backfill",
];

/// Section 5, row 8, 3.1.2, and I-1 for every mode.
#[tokio::test]
async fn a_rank_step_states_its_mode_and_counts_in_one_span() {
    let pairwise = |s: &str| json!({"pairwise": {"schedule": s, "max_comparisons": 64}});
    let scores = |p: &Value| {
        let id = p["candidates"][0].as_str().unwrap();
        Some(RawOutput::Scores([(id.to_string(), 0.123454321)].into()))
    };
    let first = |_: &Value| Some(RawOutput::Label("first".into()));
    type Answer = fn(&Value) -> Option<RawOutput>;
    let cases: [(Value, Answer, usize, [&str; 10]); 4] = [
        (
            listwise(),
            second_only,
            1,
            ["listwise", "3", "1", "2", "0", "true", "0", "-", "-", "-"],
        ),
        (
            json!("pointwise"),
            scores,
            3,
            ["pointwise", "3", "3", "0", "0", "false", "0", "-", "-", "-"],
        ),
        (
            pairwise("round_robin@1"),
            first,
            3,
            ["pairwise", "3", "3", "0", "0", "false", "0", "3", "0", "0"],
        ),
        (
            pairwise("merge_sort@1"),
            first,
            3,
            ["pairwise", "3", "3", "0", "0", "false", "0", "3", "0", "-"],
        ),
    ];
    for (mode, answer, requests, want) in cases {
        let (rec, plan) = ranked(mode.clone(), &IDS, answer, Primary::new(ALL)).await;
        assert_eq!(rec.requests.len(), requests, "{mode}");
        for plan in [Some(&plan), None] {
            let p = plain(&rec, plan);
            let l = step(&p, "ranked");
            assert_eq!(attr(l, "rustev.step.kind"), Some(&s("rank")));
            assert_eq!(stated(l, "ranking", RANKING), want, "{mode}");
            // One request is the step's; of several, none is.
            assert_eq!(attr(l, "rustev.step.result").is_some(), requests == 1);
            let a = attempts(&p, l);
            assert_eq!(a.len(), requests);
            assert!(p.facts.attempts.iter().all(|a| a.step_kind == "rank"));
            for a in a {
                let id = attr(a, "rustev.attempt.id");
                assert_eq!(id.is_none(), mode == json!("pointwise"), "{mode}");
            }
            let chosen = step(&p, "chosen");
            assert_eq!(attr(chosen, "rustev.step.kind"), Some(&s("select")));

            let everything = show(&rec, plan, everything());
            for p in [p, everything] {
                let out = format!("{}{:?}", text(&p.lines), p.facts);
                assert!(!out.contains("zqc-"), "{mode}: {out}");
                assert!(!out.contains("123454321"), "{mode}: {out}");
            }
        }
    }
}

/// Section 5, row 9, and each source of a selection.
#[tokio::test]
async fn a_select_step_states_its_origins_and_shortfall() {
    for (ids, answer, want) in [
        (
            &IDS[..],
            second_only as fn(&Value) -> Option<RawOutput>,
            ["3", "0", "1", "2", "ranked", "used"],
        ),
        (
            &IDS[..2],
            second_only,
            ["3", "1", "1", "1", "ranked", "used"],
        ),
        (&IDS[..], |_| None, ["3", "0", "0", "3", "failed", "used"]),
        (
            &IDS[..],
            |_| {
                Some(RawOutput::Ranking {
                    ids: IDS.map(String::from).into(),
                    scores: RankingScores::None,
                })
            },
            ["3", "0", "3", "0", "ranked", "not_needed"],
        ),
    ] {
        let (rec, plan) = ranked(listwise(), ids, answer, Primary::new(ALL)).await;
        let p = plain(&rec, Some(&plan));
        let l = step(&p, "chosen");
        assert_eq!(stated(l, "selection", SELECTION), want);
        let out = format!("{}{:?}", text(&p.lines), p.facts);
        assert!(!out.contains("zqc-") && !out.contains(CANARY), "{out}");
        // A failed ranking has no counts rather than zeros.
        if want[4] == "failed" {
            let l = step(&p, "ranked");
            assert_eq!(attr(l, "rustev.step.status"), Some(&s("unresolved")));
            assert_eq!(attr(l, "rustev.step.result"), Some(&s("failed")));
            assert_eq!(stated(l, "ranking", RANKING), ["-"; 10]);
        }
    }
}

/// The one `member` among the record's step evidence.
fn recorded<'a>(rec: &'a mut Value, member: &str) -> &'a mut Value {
    let steps = rec["core"]["recorded"]["steps"].as_array_mut().unwrap();
    let found = steps.iter_mut().find(|s| s.get(member).is_some()).unwrap();
    &mut found[member]
}

/// 3.6: each count is its own, over evidence where they all differ.
#[tokio::test]
async fn every_ranking_count_states_its_own_number() {
    let first = |_: &Value| Some(RawOutput::Label("first".into()));
    let mode = json!({"pairwise": {"schedule": "round_robin@1", "max_comparisons": 64}});
    let (rec, plan) = ranked(mode, &IDS, first, Primary::new(ALL)).await;
    let mut v: Value = serde_json::from_slice(&rec.record_canonical().unwrap()).unwrap();
    let ranking = &mut recorded(&mut v, "ranking")["ranking"];
    let mut dropped: Vec<Value> = vec![];
    for i in 0..5 {
        dropped.push(json!({"id": format!("gone-{i}"), "reason": "unknown_id"}));
    }
    ranking["dropped"] = dropped.into();
    ranking["score_disagreements"] = json!(7);
    ranking["pairwise"]["inconsistent_pairs"] = json!(11);
    ranking["pairwise"]["cyclic_triples"] = json!(13);
    let rec: RunRecord = serde_json::from_value(v).unwrap();
    let p = plain(&rec, Some(&plan));
    assert_eq!(
        stated(step(&p, "ranked"), "ranking", RANKING),
        [
            "pairwise", "3", "3", "0", "5", "false", "7", "3", "11", "13"
        ]
    );
}

/// 3.6: the backfill names no other test reaches.
#[tokio::test]
async fn a_selection_states_no_backfill_and_an_unresolved_one() {
    let (rec, plan) = ranked(listwise(), &IDS, second_only, Primary::new(ALL)).await;
    let detail = json!({"backend_unavailable": {"detail": CANARY}});
    for (backfill, want) in [
        (json!("none"), "none"),
        (json!({"unresolved": {"reason": detail}}), "unresolved"),
    ] {
        let mut v: Value = serde_json::from_slice(&rec.record_canonical().unwrap()).unwrap();
        recorded(&mut v, "selection")["backfill"] = backfill;
        let rec: RunRecord = serde_json::from_value(v).unwrap();
        let p = plain(&rec, Some(&plan));
        assert_eq!(
            stated(step(&p, "chosen"), "selection", &["backfill"]),
            [want]
        );
        assert!(!text(&p.lines).contains(CANARY));
    }
}

/// 3.6: one `backfill` a decision, however many entries it took.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_backfilled_decision_adds_one_to_the_fallbacks_counter() {
    let all = |_: &Value| {
        Some(RawOutput::Ranking {
            ids: IDS.map(String::from).into(),
            scores: RankingScores::None,
        })
    };
    for (answer, want) in [
        (second_only as fn(&Value) -> Option<RawOutput>, 1),
        (all, 0),
    ] {
        let (otel, ex) = telemetry(&ranking_plan(listwise()).plan);
        let sink = tee(Primary::new(ALL), otel.clone(), true);
        ranked(listwise(), &IDS, answer, sink).await;
        settle(&otel).await;
        assert!(otel.stats().decisions_lost.is_empty());
        assert_eq!(ex.0.lock().unwrap().len(), 1);
        let m = otel.metrics();
        assert_eq!(m.counter_total(name::FALLBACKS), want);
        assert_eq!(format!("{m:?}").contains("\"backfill\""), want == 1);
    }
}

/// 3.1.4: the requests of a decision without evidence keep one span.
#[tokio::test]
async fn a_rank_step_without_evidence_keeps_its_attempts() {
    let first = |_: &Value| Some(RawOutput::Label("first".into()));
    let mode = json!({"pairwise": {"schedule": "round_robin@1", "max_comparisons": 64}});
    let (mut rec, plan) = ranked(mode, &IDS, first, Primary::new(ALL)).await;
    rec.termination = Termination::Cancelled;
    rec.core = CoreEvidence::NotProduced;
    let p = plain(&rec, Some(&plan));
    let l = step(&p, "ranked");
    assert_eq!(attr(l, "rustev.step.kind"), Some(&s("rank")));
    assert_eq!(attempts(&p, l).len(), 3);
    assert!(attr(l, "rustev.step.instance").is_none());
    assert_eq!(stated(l, "ranking", RANKING), ["-"; 10]);
}

fn attribute_values(p: &Projected, k: &str) -> Vec<TraceValue> {
    p.lines.iter().filter_map(|l| attr(l, k).cloned()).collect()
}

/// 3.8.3 holds of a request by what the request itself says: with neither a
/// registered plan nor evidence, a screened item's id is on no span.
#[tokio::test]
async fn an_item_id_needs_no_plan_or_evidence_to_be_withheld() {
    let (rec, plan) = screened_run().await;
    let bytes = String::from_utf8(rec.record_canonical().unwrap()).unwrap();
    let bytes = bytes
        .replace("\"a\"", "\"zqitem-a\"")
        .replace(":0/a/", ":0/zqitem-a/")
        .replace("\"b\"", "\"zqitem-b\"")
        .replace(":0/b/", ":0/zqitem-b/");
    let mut rec = RunRecord::parse(bytes.as_bytes()).unwrap();
    rec.termination = Termination::Cancelled;
    rec.core = CoreEvidence::NotProduced;
    let left = String::from_utf8(rec.record_canonical().unwrap()).unwrap();
    assert!(left.contains("zqitem-a") && left.contains("zqitem-b"));

    for plan in [Some(&plan), None] {
        for policy in [everything(), RedactionPolicy::default()] {
            let p = show(&rec, plan, policy);
            let out = format!("{}{:?}", text(&p.lines), p.facts);
            assert!(!out.contains("zqitem"), "{out}");
            assert!(attribute_values(&p, "rustev.step.instance").is_empty());
        }
    }
    let p = show(&rec, None, everything());
    let of = |id: &str| -> Vec<&TraceLine> {
        p.lines
            .iter()
            .filter(|l| l.name == "rustev.step" && attr(l, "rustev.step.id") == Some(&s(id)))
            .flat_map(|l| attempts(&p, l))
            .collect()
    };
    let items = of("screen:catalogue:0");
    assert_eq!(items.len(), 2);
    assert!(items.iter().all(|a| attr(a, "rustev.attempt.id").is_none()));
    // A step that screens one value has no item, and keeps its attempt's id.
    let one = of("screen:caller_text:0");
    assert_eq!(one.len(), 1);
    assert!(attr(one[0], "rustev.attempt.id").is_some());
}

/// The same of a ranking's candidates, in each mode, and of evidence that
/// holds no ranking.
#[tokio::test]
async fn a_candidate_id_needs_no_plan_or_evidence_to_be_withheld() {
    type Answer = fn(&Value) -> Option<RawOutput>;
    let pairwise = json!({"pairwise": {"schedule": "round_robin@1", "max_comparisons": 64}});
    let first: Answer = |_| Some(RawOutput::Label("first".into()));
    let none: Answer = |_| None;
    let modes: [(Value, Answer, bool); 4] = [
        (json!("pointwise"), none, false),
        (json!("pointwise"), first, false),
        (pairwise, first, true),
        (listwise(), second_only, true),
    ];
    for (mode, answer, keeps) in modes {
        let (rec, plan) = ranked(mode.clone(), &IDS, answer, Primary::new(ALL)).await;
        let mut gone = rec.clone();
        gone.termination = Termination::Cancelled;
        gone.core = CoreEvidence::NotProduced;
        for rec in [&rec, &gone] {
            for (plan, policy) in [
                (None, everything()),
                (None, RedactionPolicy::default()),
                (Some(&plan), everything()),
            ] {
                let p = show(rec, plan, policy);
                let steps: Vec<_> = p
                    .lines
                    .iter()
                    .filter(|l| attr(l, "rustev.step.id") == Some(&s("ranked")))
                    .collect();
                assert!(!steps.is_empty());
                if rec.core == CoreEvidence::NotProduced {
                    let out = format!("{}{:?}", text(&p.lines), p.facts);
                    assert!(!out.contains("zqc-"), "{mode}: {out}");
                }
                for l in steps {
                    assert!(attr(l, "rustev.step.instance").is_none(), "{mode}: {l:?}");
                    for a in attempts(&p, l) {
                        // Only a pointwise attempt's id holds a candidate's.
                        assert_eq!(attr(a, "rustev.attempt.id").is_some(), keeps, "{mode}");
                        let out = text(std::slice::from_ref(a));
                        assert!(!out.contains("zqc-"), "{out}");
                    }
                }
            }
        }
    }
}

/// A reused output's origin is an attempt id, and follows the same rule.
#[tokio::test]
async fn a_reused_candidate_answer_names_no_candidate() {
    let first = |_: &Value| Some(RawOutput::Label("first".into()));
    let (mut rec, _) = ranked(json!("pointwise"), &IDS, first, Primary::new(ALL)).await;
    rec.termination = Termination::Cancelled;
    rec.core = CoreEvidence::NotProduced;
    let mut v: Value = serde_json::from_slice(&rec.record_canonical().unwrap()).unwrap();
    for r in v["requests"].as_array_mut().unwrap() {
        let from = r["attempts"][0]["attempt_id"].clone();
        r["attempts"] = json!([]);
        r["transitions"] = json!([]);
        r["result"] = json!({"output": {"target": 0}});
        r["optimization"] = json!({"mechanism": "memory_cache", "outcome": "hit",
            "key_schema_version": 1, "source_attempt_id": from, "age_ms": 1,
            "invalidation_generation": 0, "charge_owner": false,
            "allocated_charge_units": 0, "shared_liability_units": 0});
    }
    let rec = RunRecord::parse(&serde_json::to_vec(&v).unwrap()).unwrap();
    assert!(rec.requests.iter().all(|r| {
        r.supplied_from()
            .is_some_and(|f| f.reused_from.is_some_and(|id| id.contains("zqc-")))
    }));
    let p = show(&rec, None, everything());
    let out = text(&p.lines);
    assert!(!out.contains("zqc-"), "{out}");
    assert!(attribute_values(&p, "rustev.step.reused_from").is_empty());
}

// `acquire` and `widen` (3.3).

fn acquisition_plan(name: &str) -> Plan {
    let path = format!("{CONFORMANCE}/fixtures/acquire/acquire-{name}.plan.json");
    Plan::parse(&read(&path)).unwrap()
}

/// The conformance suite's `runtime.acquire-<case>/<record>` decision.
fn acquired(record: &str) -> RunRecord {
    let path = format!("{CONFORMANCE}/expected/runtime/runtime.acquire-{record}.record.json");
    RunRecord::parse(&read(&path)).unwrap()
}

/// `rec` with its page records and its first acquisition evidence changed.
fn reacquired(rec: &RunRecord, change: impl Fn(&mut Value, &mut Value)) -> RunRecord {
    let mut v: Value = serde_json::from_slice(&rec.record_canonical().unwrap()).unwrap();
    let mut pages = v["acquisitions"].take();
    change(&mut pages, &mut v["core"]["recorded"]["acquisitions"][0]);
    v["acquisitions"] = pages;
    let rec: RunRecord = serde_json::from_value(v).unwrap();
    RunRecord::parse(&rec.record_canonical().unwrap()).unwrap()
}

/// The page request spans of `step`.
fn pages<'a>(p: &'a Projected, step: &TraceLine) -> Vec<&'a TraceLine> {
    p.lines
        .iter()
        .filter(|l| l.name == "rustev.acquire" && l.parent_span_id.as_ref() == Some(&step.span_id))
        .collect()
}

/// The events `name` of a span, each as `keys` joined by a space.
fn events(l: &TraceLine, name: &str, keys: &[&str]) -> Vec<String> {
    l.events
        .iter()
        .filter(|e| e.name == name)
        .map(|e| {
            assert!(e.attributes.keys().all(|k| keys.contains(&k.as_str())));
            keys.iter()
                .map(|k| match e.attributes.get(*k).map(|a| &a.v) {
                    None => "-".into(),
                    Some(TraceValue::Str(s)) => s.clone(),
                    Some(TraceValue::Int(n)) => n.to_string(),
                    Some(other) => panic!("{k}: {other:?}"),
                })
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect()
}

fn tiers(l: &TraceLine) -> Vec<String> {
    events(
        l,
        trace_fields::event::WIDEN_TIER,
        &[
            "tier",
            "outcome",
            "source",
            "operation",
            "relaxation",
            "items_received",
            "unique_items_added",
            "duplicates",
            "pages",
        ],
    )
}

fn page_attempts(l: &TraceLine) -> Vec<String> {
    events(
        l,
        trace_fields::event::ACQUISITION_ATTEMPT,
        &[
            "end",
            "remote_state",
            "cancellation",
            "charge_kind",
            "charge_units",
        ],
    )
}

const STEP: &[&str] = &["outcome", "stopped_by", "guard", "truncated", "items"];
const PAGE: &[&str] = &[
    "tier_index",
    "page",
    "result",
    "cache",
    "cache.age_ms",
    "attempts",
];

#[test]
fn a_widen_step_states_its_tiers_and_one_span_per_page_request() {
    let plan = acquisition_plan("widen");
    for plan in [Some(&plan), None] {
        let p = plain(&acquired("widen/widen"), plan);
        let l = step(&p, "pool");
        assert_eq!(attr(l, "rustev.step.kind"), Some(&s("widen")));
        assert_eq!(
            stated(l, "acquisition", STEP),
            ["resolved", "stop_condition", "-", "0", "3"]
        );
        assert_eq!(
            tiers(l),
            [
                "specific ok catalog search 0 2 2 0 1",
                "broad ok other search 1 2 1 1 1",
            ]
        );
        let found = pages(&p, l);
        assert_eq!(found.len(), 2);
        for (i, page) in found.into_iter().enumerate() {
            assert_eq!(
                stated(page, "acquisition", PAGE),
                [&i.to_string(), "0", "page", "none", "-", "1"]
            );
            assert_eq!(
                page_attempts(page),
                ["page finished not_requested observed 1"]
            );
        }
        // A page request is not a model attempt.
        assert!(p.facts.attempts.is_empty());
    }
}

#[test]
fn an_acquire_step_states_its_pages_and_retries() {
    let plan = acquisition_plan("retry");
    for plan in [Some(&plan), None] {
        let p = plain(&acquired("page/transient"), plan);
        let l = step(&p, "lookup");
        assert_eq!(attr(l, "rustev.step.kind"), Some(&s("acquire")));
        assert_eq!(
            stated(l, "acquisition", STEP),
            ["resolved", "exhausted", "-", "0", "2"]
        );
        assert!(tiers(l).is_empty());
        let found = pages(&p, l);
        assert_eq!(
            stated(found[0], "acquisition", PAGE),
            ["0", "0", "page", "none", "-", "2"]
        );
        assert_eq!(
            stated(found[1], "acquisition", PAGE),
            ["0", "1", "page", "none", "-", "1"]
        );
        let ends: Vec<_> = page_attempts(found[0])
            .iter()
            .map(|a| a.split(' ').next().unwrap().to_string())
            .collect();
        assert_eq!(ends, ["transient", "page"]);
    }
}

/// A page request that ran out of time has its own window; one that was
/// never sent has none.
#[test]
fn a_page_request_spans_its_attempts() {
    let p = plain(
        &acquired("window/expiry"),
        Some(&acquisition_plan("window")),
    );
    let ms = |n: u64| ANCHOR_NANOS + n * 1_000_000;
    let l = step(&p, "lookup");
    let page = pages(&p, l)[0];
    for l in [l, page] {
        assert_eq!((l.start_unix_nanos, l.end_unix_nanos), (ms(0), ms(20)));
        assert_eq!(attr(l, "rustev.timing"), None);
    }
    assert_eq!(attr(page, "rustev.acquisition.result"), Some(&s("failed")));
    assert_eq!(page.events[0].time_unix_nanos, ms(20));
    let l = step(&p, "other");
    let page = pages(&p, l)[0];
    assert_eq!(page.start_unix_nanos, l.start_unix_nanos);
    assert_eq!(page.end_unix_nanos, l.start_unix_nanos);
    assert_eq!(attr(page, "rustev.timing"), Some(&s("not_recorded")));
    assert_eq!(
        attr(l, "rustev.step.unresolved_reason"),
        Some(&s("deadline_exceeded"))
    );
}

/// Section 5, rows 3 and 4, a skipped step and a page a capture withheld.
#[test]
fn failed_tiers_cached_pages_and_skipped_steps() {
    let plan = acquisition_plan("widen");
    let rec = reacquired(&acquired("widen/widen"), |pages, e| {
        let detail = json!({"backend_unavailable": {"detail": CANARY}});
        pages[0]["result"] = json!({"failed": detail});
        e["tiers"][0]["outcome"] = json!({"failed": {"reason": detail}});
        pages[1]["attempts"] = json!([]);
        pages[1]["cache"] = json!({"hit": {"age_ms": 7}});
        e["truncated"] = json!(4);
    });
    let p = show(&rec, Some(&plan), everything());
    let l = step(&p, "pool");
    assert!(tiers(l)[0].starts_with("specific failed "));
    assert_eq!(attr(l, "rustev.acquisition.truncated"), Some(&n(4)));
    let found = pages(&p, l);
    assert_eq!(
        stated(found[1], "acquisition", PAGE),
        ["1", "0", "page", "hit", "7", "0"]
    );
    assert!(found[1].events.is_empty());
    assert_eq!(found[1].start_unix_nanos, l.start_unix_nanos);
    assert!(!text(&p.lines).contains(CANARY));

    let rec = reacquired(&acquired("widen/widen"), |pages, e| {
        pages[0]["result"] = json!("not_supplied");
        e["outcome"] = json!({"skipped": {"guard": "input:wanted"}});
    });
    let p = plain(&rec, Some(&plan));
    let l = step(&p, "pool");
    assert_eq!(
        stated(l, "acquisition", &["outcome", "guard"]),
        ["skipped", "input:wanted"]
    );
    assert_eq!(
        attr(pages(&p, l)[0], "rustev.acquisition.result"),
        Some(&s("not_supplied"))
    );
}

/// 3.3: the tier, cache and charge names no other test reaches.
#[test]
fn every_tier_cache_and_charge_name_is_stated() {
    let plan = acquisition_plan("widen");
    let rec = acquired("widen/widen");
    let outcomes = ["empty", "skipped", "not_needed"];
    for outcome in outcomes {
        let rec = reacquired(&rec, |_, e| e["tiers"][0]["outcome"] = json!(outcome));
        let p = plain(&rec, Some(&plan));
        let found = tiers(step(&p, "pool"));
        assert!(
            found[0].starts_with(&format!("specific {outcome} ")),
            "{found:?}"
        );
    }
    for (charge, want) in [
        (json!({"estimated": {"units": 9}}), "estimated 9"),
        (json!("unknown"), "unknown -"),
    ] {
        let rec = reacquired(&rec, |pages, _| {
            pages[0]["cache"] = json!("stored");
            pages[0]["attempts"][0]["cost"]["charge"] = charge.clone();
        });
        let p = plain(&rec, Some(&plan));
        let page = pages(&p, step(&p, "pool"))[0];
        assert_eq!(attr(page, "rustev.acquisition.cache"), Some(&s("stored")));
        let attempt = &page_attempts(page)[0];
        assert!(attempt.ends_with(want), "{attempt}");
    }
}

/// I-1: no digest of an item, a page or a request, under any policy.
#[test]
fn no_digest_of_an_acquisition_is_exported() {
    let rec = acquired("widen/widen");
    let v: Value = serde_json::from_slice(&rec.record_canonical().unwrap()).unwrap();
    let mut digests = vec![];
    for part in [&v["acquisitions"], &v["core"]["recorded"]["acquisitions"]] {
        let part = part.to_string();
        digests.extend(part.split("sha256:").skip(1).map(|d| d[..64].to_string()));
    }
    digests.sort();
    digests.dedup();
    assert_eq!(digests.len(), 7);
    for plan in [Some(&acquisition_plan("widen")), None] {
        let out = text(&show(&rec, plan, everything()).lines);
        for d in &digests {
            assert!(!out.contains(d), "{d}");
        }
    }
}

/// 3.1.4.
#[test]
fn an_acquisition_without_evidence_keeps_its_page_requests() {
    let plan = acquisition_plan("widen");
    let mut rec = acquired("widen/widen");
    rec.termination = Termination::Cancelled;
    rec.core = CoreEvidence::NotProduced;
    let p = plain(&rec, Some(&plan));
    let l = step(&p, "pool");
    assert_eq!(attr(l, "rustev.step.kind"), Some(&s("widen")));
    assert_eq!(stated(l, "acquisition", STEP), ["-"; 5]);
    assert!(tiers(l).is_empty());
    assert_eq!(pages(&p, l).len(), 2);
    let p = plain(&rec, None);
    let l = step(&p, "pool");
    assert_eq!(attr(l, "rustev.step.kind"), Some(&s("unknown")));
    assert_eq!(pages(&p, l).len(), 2);
}

/// 3.10.
#[tokio::test]
async fn the_step_kinds_reproduce_their_golden_span_trees() {
    let (screening, screening_plan) = screened_run().await;
    let corroboration = run_of(&format!("{LODGING}/evidence/corroborated.json"));
    let first = SCREENING_AND_CORROBORATION_081;
    for (name, rec, plan, names) in [
        ("screening", screening, screening_plan, first),
        ("corroboration", corroboration, lodging_plan(), first),
        (
            "ranking",
            run_of(&format!("{CORE}/ranking.listwise.evidence.json")),
            Plan::parse(&read(&format!("{CORE}/ranking.listwise.plan.json"))).unwrap(),
            RANKING_081,
        ),
        (
            "acquisition",
            acquired("widen/widen"),
            acquisition_plan("widen"),
            ACQUISITION_081,
        ),
        (
            "extraction",
            extracted("partial"),
            extraction_plan(),
            EXTRACTION_081,
        ),
    ] {
        let p = plain(&rec, Some(&plan));
        golden(&format!("{name}.trace.jsonl"), text(&p.lines).as_bytes());
        let params = instances(&rec, &BTreeMap::new());
        let mut policy = allowing(names);
        policy.fields.extend(params.into_iter().map(|field| {
            rustev_contract::redaction::FieldOverride {
                field,
                action: Action::Allow,
            }
        }));
        let p = show(&rec, Some(&plan), policy);
        for l in &p.lines {
            assert_eq!(
                attr(l, trace_fields::fixed::WITHHELD),
                Some(&TraceValue::StrArray(vec![])),
                "{name} {}",
                l.name
            );
        }
        golden(
            &format!("{name}.allow.trace.jsonl"),
            text(&p.lines).as_bytes(),
        );
    }
}

// The options of an extracted enum (spec 028, 3.3.2).

const TIER: &str = "SYNTHETIC-TIER";

/// The extraction plan with enum fields whose vocabularies are written in
/// the plan, are an enum input's, or are the text of the input `tiers`, and
/// a proposal of each.
fn vocabulary_plan() -> Plan {
    let path = format!("{CONFORMANCE}/fixtures/capture/capture-rules-first.plan.json");
    let mut v: Value = serde_json::from_slice(&read(&path)).unwrap();
    let def = &mut v["definition"];
    for (name, ty) in [
        (
            "tiers",
            json!({"list": {"item": {"text": {"max_bytes": 64}}, "max_items": 4}}),
        ),
        ("known", json!({"enum": {"options": [TIER]}})),
    ] {
        let mut input = def["inputs"][0].clone();
        input["name"] = json!(name);
        input["type"] = ty;
        def["inputs"].as_array_mut().unwrap().push(input);
    }
    let extract = &mut def["steps"][0]["body"]["extract"];
    extract["vocabularies"]["tiers"] = json!({"input": "input:tiers"});
    extract["vocabularies"]["known"] = json!({"input": "input:known"});
    let one = |name: &str, vocabulary: &str| {
        json!({"name": name,
        "type": {"enum": {"vocabulary": vocabulary}}})
    };
    let fields = extract["output"]["fields"].as_array_mut().unwrap();
    fields.push(one("tier", "tiers"));
    fields.push(json!({"name": "tier_list", "type": {"list": {
        "item": {"enum": {"vocabulary": "tiers"}}, "max_items": 4}}}));
    fields.push(json!({"name": "stay", "type": {"record": {"fields": [
        one("tier", "tiers"), one("feature", "feature_vocabulary")]}}}));
    fields.push(one("feature", "feature_vocabulary"));
    fields.push(one("known", "known"));
    let mut accept = def["steps"][1].clone();
    accept["id"] = json!("tier_ok");
    accept["body"]["accept_model_derived"]["field"] = json!("step:request_filters/tier");
    accept["body"]["accept_model_derived"]["validate"] = json!("none");
    def["steps"].as_array_mut().unwrap().push(accept);
    let refs = [
        ("tier", "request_filters/tier"),
        ("accepted", "tier_ok"),
        ("tier_list", "request_filters/tier_list"),
        ("stay", "request_filters/stay"),
        ("stay_tier", "request_filters/stay/tier"),
        ("stay_feature", "request_filters/stay/feature"),
        ("feature", "request_filters/feature"),
        ("known", "request_filters/known"),
    ];
    let mut params: Vec<Value> = refs
        .iter()
        .map(|(n, r)| json!({"name": n, "value": {"ref": format!("step:{r}")}}))
        .collect();
    params.push(json!({"name": "written", "value": {"lit": {"enum": TIER}}}));
    let rule = &mut def["policy"]["rules"];
    rule[0]["then"]["propose"]["params"] = json!(params);
    // A rule that did not fire writes `tier` itself.
    let mut other = rule[0].clone();
    other["id"] = json!("other");
    other["then"]["propose"]["params"] =
        json!([{"name": "tier", "value": {"lit": {"enum": TIER}}}]);
    rule.as_array_mut().unwrap().insert(0, other);
    serde_json::from_value(v).unwrap()
}

/// The record proposing `TIER` in each parameter; `tiers` was `provenance`.
fn proposed(provenance: &str, steps: &[&str]) -> RunRecord {
    let mut v: Value =
        serde_json::from_slice(&extracted("partial").record_canonical().unwrap()).unwrap();
    let core = &mut v["core"]["recorded"];
    for (name, provenance) in [("tiers", provenance), ("known", "system-of-record")] {
        let mut input = core["inputs"][0].clone();
        input["field"] = json!(name);
        input["meta"]["provenance"] = json!([provenance]);
        input["status"]["resolved"]["provenance"] = json!(provenance);
        core["inputs"].as_array_mut().unwrap().push(input);
    }
    let mut row = core["steps"][1].clone();
    row["step"] = json!("tier_ok");
    core["steps"].as_array_mut().unwrap().push(row);
    // The record names what the model read, never the vocabulary.
    core["judgment"]["lineage"] = json!({"inputs": ["message"], "steps": steps});
    let one = json!({"enum": TIER});
    core["judgment"]["outcome"]["propose"]["params"] = json!({
        "tier": one, "accepted": one, "tier_list": {"list": [one]},
        "stay": {"record": {"tier": one, "feature": one}}, "stay_tier": one,
        "stay_feature": one, "feature": one, "known": one, "written": one});
    serde_json::from_value(v).unwrap()
}

/// The parameters exported with their value.
fn shown(rec: &RunRecord, plan: Option<&Plan>, policy: RedactionPolicy) -> Vec<String> {
    let p = show(rec, plan, policy);
    p.lines[0]
        .attributes
        .iter()
        .filter(|(_, a)| a.v.as_str().is_some_and(|v| v.contains(TIER)))
        .filter_map(|(k, _)| k.strip_prefix(trace_fields::PARAM_PREFIX))
        .map(String::from)
        .collect()
}

/// Every class a policy can allow as a whole.
fn classes_allowed() -> RedactionPolicy {
    let mut p = RedactionPolicy::default();
    for c in FieldClass::ALL.into_iter().filter(|c| !c.is_deny()) {
        p.classes.insert(c, Action::Allow);
    }
    p
}

#[test]
fn an_option_an_input_supplied_takes_the_class_of_that_input() {
    let plan = vocabulary_plan();
    let steps = ["request_filters", "tier_ok"];
    let declared = ["feature", "known", "stay_feature", "written"];
    for provenance in ["user-supplied", "third-party", "attributed-claim"] {
        let rec = proposed(provenance, &steps);
        assert_eq!(shown(&rec, Some(&plan), classes_allowed()), declared);
    }
    // An input whose class the policy allows is shown; by default it is not,
    // while an option the plan declares is.
    let rec = proposed("system-of-record", &steps);
    assert_eq!(
        shown(&rec, Some(&plan), classes_allowed()),
        [
            "accepted",
            "feature",
            "known",
            "stay",
            "stay_feature",
            "stay_tier",
            "tier",
            "tier_list",
            "written"
        ]
    );
    assert_eq!(
        shown(&rec, Some(&plan), RedactionPolicy::default()),
        declared
    );
}

/// Withheld by name, and shown when the policy names the field.
#[test]
fn a_withheld_option_is_named_and_can_be_allowed_by_name() {
    let plan = vocabulary_plan();
    let rec = proposed("user-supplied", &["request_filters"]);
    let field = format!("{}tier", trace_fields::PARAM_PREFIX);
    let p = show(&rec, Some(&plan), classes_allowed());
    let withheld = attr(&p.lines[0], "rustev.redaction.withheld");
    assert!(format!("{withheld:?}").contains(&field), "{withheld:?}");
    let mut policy = classes_allowed();
    policy.fields.push(FieldOverride {
        field,
        action: Action::Allow,
    });
    assert!(shown(&rec, Some(&plan), policy).contains(&"tier".into()));
}

#[test]
fn without_the_plan_the_source_of_an_option_is_unknown() {
    // Lineage with an extraction, or with a step the record does not hold.
    for steps in [&["request_filters"][..], &["tier_ok", "not_recorded"]] {
        let rec = proposed("system-of-record", steps);
        assert!(shown(&rec, None, classes_allowed()).is_empty());
    }
    // No extraction: the plan declared every option it could propose.
    let mut rec = proposed("system-of-record", &[]);
    let CoreEvidence::Recorded(ev) = &mut rec.core else {
        panic!("recorded")
    };
    let rustev_contract::judgment::Outcome::Propose { params, .. } = &mut ev.judgment.outcome
    else {
        panic!("a proposal")
    };
    params.retain(|name, _| name == "written");
    assert_eq!(shown(&rec, None, RedactionPolicy::default()), ["written"]);
    // An action the plan does not propose says nothing about its options.
    let rec = {
        let mut v: Value = serde_json::from_slice(
            &proposed("system-of-record", &["request_filters"])
                .record_canonical()
                .unwrap(),
        )
        .unwrap();
        v["core"]["recorded"]["judgment"]["outcome"]["propose"]["action"] = json!("another");
        serde_json::from_value::<RunRecord>(v).unwrap()
    };
    assert!(shown(&rec, Some(&vocabulary_plan()), classes_allowed()).is_empty());
}
