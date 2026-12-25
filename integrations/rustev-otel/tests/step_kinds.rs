//! Spec 081: the step spans of the kinds 080 left unknown, and the negative
//! cases of its section 5. SYNTHETIC only.

mod common;

use std::collections::BTreeMap;
use std::sync::Arc;

use common::host::*;
use common::*;
use rustev_contract::definition::{Definition, Determinism, Operation};
use rustev_contract::descriptor::{
    BackendDescriptor, InputExcess, InputLimit, OperationSupport, OutputKind, ScreenProfile,
    ScreenScope,
};
use rustev_contract::evidence::EvidenceRecord;
use rustev_contract::output::{RawOutput, ScreenUnits};
use rustev_contract::plan::Plan;
use rustev_contract::redaction::{Action, RedactionPolicy};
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
    .backend(Arc::new(Screener(screener())), 1)
    .build()
    .unwrap();
    let prepared = rt.prepare(screening_plan()).unwrap();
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
