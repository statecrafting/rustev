//! Spec 080: what the sink accepts, the generate step's span, attributes
//! and events, and the negative cases of section 5. SYNTHETIC only.

mod common;
#[path = "../../../crates/rustev-core/tests/common/output_screening.rs"]
mod output_screening;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::*;
use rustev_contract::descriptor::BackendDescriptor;
use rustev_contract::evidence::EvidenceRecord;
use rustev_contract::execution::FailureClass;
use rustev_contract::generation_result::{
    FieldOrigin, GenerationEvidence, GenerationSkipReason, GenerationState, TextNotice,
    TextNoticeKind, TextOrigin, TextReason, TextSource,
};
use rustev_contract::output::{RawOutput, ScreenUnits, TextValue};
use rustev_contract::plan::{Plan, PlanStepDetail};
use rustev_contract::redaction::{Action, FieldOverride, RedactionPolicy};
use rustev_contract::run::{
    Charge, CoreEvidence, CostBound, CostModel, RunRecord, Termination, Transition,
};
use rustev_contract::snapshot::Snapshot;
use rustev_contract::time::Timestamp;
use rustev_contract::trace::{TraceEvent, TraceLine, TraceValue};
use rustev_contract::{Document, schema, trace_fields};
use rustev_core::seams::{
    AdapterFailure, AttemptCall, AttemptReport, BoxFuture, CancelAck, CancelSignal,
    DecisionBackend, EvidenceSink, RemoteEnd,
};
use rustev_core::{Compiled, compile_with_templates};
use rustev_otel::jsonl::encode;
use rustev_otel::sink::loss;
use rustev_otel::{
    Bindings, DecisionTelemetry, ExportError, OtelSink, Projected, SeededIds, SinkConfig, TeeSink,
    TelemetryExporter,
};
use rustev_runtime::{
    DecideError, Decided, DecisionRequest, ManualClock, PrepareError, Runtime, RuntimeConfig,
    SinkPolicy,
};

const STEP: &str = "item_text";

fn s(v: &str) -> TraceValue {
    TraceValue::Str(v.into())
}

fn attr<'a>(l: &'a TraceLine, k: &str) -> Option<&'a TraceValue> {
    l.attributes.get(k).map(|a| &a.v)
}

fn evidence(rec: &mut RunRecord) -> &mut EvidenceRecord {
    match &mut rec.core {
        CoreEvidence::Recorded(e) => e,
        CoreEvidence::NotProduced => panic!("no evidence"),
    }
}

fn entry(rec: &mut RunRecord) -> &mut GenerationEvidence {
    &mut evidence(rec).generation.as_mut().unwrap()[0]
}

/// The record with `field` ending `origin`, its counts and origin kept
/// consistent; the record still reads back as a `rustev.run/3`.
fn with_origin(field: &str, origin: FieldOrigin) -> RunRecord {
    let (mut rec, _) = generation();
    let g = entry(&mut rec);
    let f = g.items[0].generated.get_mut(field).unwrap();
    f.origin = origin;
    recount(g);
    let bytes = rec.record_canonical().unwrap();
    RunRecord::parse(&bytes).unwrap()
}

fn recount(g: &mut GenerationEvidence) {
    let mut c = rustev_contract::generation_result::TextCounts::default();
    for f in g.items.iter().flat_map(|i| i.generated.values()) {
        match f.origin {
            FieldOrigin::Generated => c.generated += 1,
            FieldOrigin::Repaired => c.repaired += 1,
            FieldOrigin::Backstop { reason } => {
                c.backstop += 1;
                *c.reasons.entry(reason).or_default() += 1;
            }
            FieldOrigin::Absent { reason } => {
                c.absent += 1;
                *c.reasons.entry(reason).or_default() += 1;
            }
        }
    }
    g.text_origin = match (c.generated + c.repaired, c.backstop, c.absent) {
        (0, 0, _) => TextOrigin::None,
        (_, 0, 0) => TextOrigin::Generated,
        (0, _, _) => TextOrigin::Backstop,
        _ => TextOrigin::Partial,
    };
    g.counts = c;
}

fn show(rec: &RunRecord, with_plan: bool) -> Projected {
    let (_, plan) = generation();
    // Ids are digested by default; the tests read them.
    let mut p = RedactionPolicy::default();
    p.fields.push(FieldOverride {
        field: "rustev.text.field.item".into(),
        action: Action::Allow,
    });
    project_golden(
        rec,
        with_plan.then_some(&plan),
        &BTreeMap::new(),
        &Bindings::default(),
        p,
    )
}

fn steps(p: &Projected) -> Vec<&TraceLine> {
    p.lines.iter().filter(|l| l.name == "rustev.step").collect()
}

fn fields(l: &TraceLine) -> BTreeMap<String, &TraceEvent> {
    l.events
        .iter()
        .filter(|e| e.name == trace_fields::event::TEXT_FIELD)
        .map(|e| {
            let TraceValue::Str(f) = &e.attributes["field"].v else {
                panic!("{e:?}")
            };
            (f.clone(), e)
        })
        .collect()
}

fn ev<'a>(e: &'a TraceEvent, k: &str) -> Option<&'a TraceValue> {
    e.attributes.get(k).map(|a| &a.v)
}

/// Every `value_digest` and context digest the record holds.
fn digests(rec: &mut RunRecord) -> Vec<String> {
    let mut out = vec![];
    for i in &entry(rec).items {
        out.extend(i.context.values().map(ToString::to_string));
        out.extend(
            i.generated
                .values()
                .filter_map(|f| f.value_digest.as_ref())
                .map(ToString::to_string),
        );
    }
    out
}

#[test]
fn one_step_span_holds_every_request_of_the_generate_step() {
    let (rec, _) = generation();
    assert_eq!(rec.requests.len(), 2, "a first round and a repair round");
    let p = show(&rec, true);
    let steps = steps(&p);
    assert_eq!(steps.len(), 1);
    let step = steps[0];
    assert_eq!(attr(step, "rustev.step.id"), Some(&s(STEP)));
    assert_eq!(attr(step, "rustev.step.kind"), Some(&s("generate")));
    assert!(attr(step, "rustev.step.result").is_none());
    assert!(attr(step, "rustev.step.instance").is_none());
    let attempts: Vec<_> = p
        .lines
        .iter()
        .filter(|l| l.name == "rustev.attempt")
        .collect();
    assert_eq!(attempts.len(), 2);
    for a in attempts {
        assert_eq!(a.parent_span_id.as_deref(), Some(step.span_id.as_str()));
    }
    for (k, n) in [
        ("rustev.generation.items", 1),
        ("rustev.generation.notices", 0),
        ("rustev.generation.count.generated", 2),
        ("rustev.generation.count.repaired", 0),
        ("rustev.generation.count.backstop", 0),
        ("rustev.generation.count.absent", 1),
        ("rustev.generation.count.reason.invalid_output", 1),
    ] {
        assert_eq!(attr(step, k), Some(&TraceValue::Int(n)), "{k}");
    }
    assert_eq!(attr(step, "rustev.generation.state"), Some(&s("ran")));
    assert!(attr(step, "rustev.generation.skip_reason").is_none());
    // The repair round's transition comes before the field events.
    let names: Vec<_> = step.events.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names[0], "rustev.transition");
    assert_eq!(names[1..], ["rustev.text.field"; 3]);
    assert!(p.facts.attempts.iter().all(|a| a.step_kind == "generate"));
    // The record's own evidence names the step without a registered plan.
    let bare = show(&rec, false);
    let kinds: Vec<_> = steps_kinds(&bare);
    assert_eq!(kinds, ["generate"]);
}

fn steps_kinds(p: &Projected) -> Vec<String> {
    steps(p)
        .iter()
        .map(|l| match attr(l, "rustev.step.kind") {
            Some(TraceValue::Str(k)) => k.clone(),
            other => panic!("{other:?}"),
        })
        .collect()
}

/// Spec 080, 3.2: the two origins, and the root's rule.
#[test]
fn the_root_states_the_contracts_origin_of_every_field_together() {
    let (rec, _) = generation();
    let text: serde_json::Value = serde_json::from_slice(
        &std::fs::read(here(
            "../../tools/rustev-conformance/expected/runtime/runtime.text-result/text.text.json",
        ))
        .unwrap(),
    )
    .unwrap();
    let p = show(&rec, true);
    let root = attr(&p.lines[0], "rustev.text_origin");
    assert_eq!(root, Some(&s(text["text_origin"].as_str().unwrap())));
    assert_eq!(root, Some(&s("partial")));

    let origin = |entries: Vec<GenerationEvidence>| {
        let (mut rec, _) = generation();
        evidence(&mut rec).generation = Some(entries);
        let rec = RunRecord::parse(&rec.record_canonical().unwrap()).unwrap();
        let p = show(&rec, false);
        match attr(&p.lines[0], "rustev.text_origin") {
            Some(TraceValue::Str(o)) => o.clone(),
            other => panic!("{other:?}"),
        }
    };
    let of = |step: &str, o: FieldOrigin| {
        let mut r = with_origin(
            "tags",
            FieldOrigin::Absent {
                reason: TextReason::Deadline,
            },
        );
        let mut g = entry(&mut r).clone();
        g.step = step.into();
        // One field, `headline`, with this origin.
        g.items[0].generated.retain(|k, _| k == "headline");
        let f = g.items[0].generated.get_mut("headline").unwrap();
        if matches!(o, FieldOrigin::Absent { .. }) {
            f.byte_length = None;
            f.value_digest = None;
        }
        f.origin = o;
        recount(&mut g);
        g
    };
    let skipped = |step: &str| {
        let mut g = of(step, FieldOrigin::Generated);
        g.state = GenerationState::Skipped {
            reason: GenerationSkipReason::OutcomeNotMatched,
        };
        g.items.clear();
        recount(&mut g);
        g
    };
    let reason = TextReason::Deadline;
    let made = || of("a", FieldOrigin::Generated);
    let back = |s: &str| of(s, FieldOrigin::Backstop { reason });
    let gone = |s: &str| of(s, FieldOrigin::Absent { reason });
    assert_eq!(origin(vec![made(), skipped("b")]), "generated");
    assert_eq!(
        origin(vec![made(), of("b", FieldOrigin::Repaired)]),
        "generated"
    );
    assert_eq!(origin(vec![made(), back("b")]), "partial");
    assert_eq!(origin(vec![made(), gone("b")]), "partial");
    assert_eq!(origin(vec![back("a"), gone("b")]), "backstop");
    assert_eq!(origin(vec![gone("a"), skipped("b")]), "none");

    // No generation entry, no attribute.
    let bare = project_golden(
        &record("support"),
        Some(&plan("support")),
        &BTreeMap::new(),
        &Bindings::default(),
        RedactionPolicy::default(),
    );
    assert!(attr(&bare.lines[0], "rustev.text_origin").is_none());
}

/// Section 5: `absent{invalid_output}` and `backstop{screen_blocked}`.
#[test]
fn a_field_event_carries_its_origin_and_reason_and_no_length_when_absent() {
    let (rec, _) = generation();
    let p = show(&rec, true);
    let f = fields(steps(&p)[0]);
    assert_eq!(f.len(), 3);
    let tags = f["tags"];
    assert_eq!(ev(tags, "origin"), Some(&s("absent")));
    assert_eq!(ev(tags, "reason"), Some(&s("invalid_output")));
    assert!(ev(tags, "byte_length").is_none());
    let headline = f["headline"];
    assert_eq!(ev(headline, "origin"), Some(&s("generated")));
    assert!(ev(headline, "reason").is_none());
    assert_eq!(ev(headline, "byte_length"), Some(&TraceValue::Int(22)));
    assert_eq!(ev(headline, "source"), Some(&s("fresh")));
    assert_eq!(ev(headline, "truncated"), Some(&TraceValue::Bool(false)));
    assert_eq!(
        ev(headline, "item"),
        Some(&TraceValue::StrArray(vec![])),
        "the single record's item has an empty id"
    );

    let rec = with_origin(
        "headline",
        FieldOrigin::Backstop {
            reason: TextReason::ScreenBlocked,
        },
    );
    let p = show(&rec, true);
    let step = steps(&p)[0];
    let headline = fields(step)["headline"];
    assert_eq!(ev(headline, "origin"), Some(&s("backstop")));
    assert_eq!(ev(headline, "reason"), Some(&s("screen_blocked")));
    assert_eq!(
        attr(step, "rustev.generation.count.reason.screen_blocked"),
        Some(&TraceValue::Int(1))
    );
}

#[test]
fn a_skipped_step_a_cached_field_and_a_notice_are_stated() {
    let (mut rec, _) = generation();
    rec.requests.clear();
    let g = entry(&mut rec);
    g.state = GenerationState::Skipped {
        reason: GenerationSkipReason::SourceUnresolved(
            rustev_contract::judgment::Unresolved::BackendUnavailable {
                detail: "CANARY-skip-detail".into(),
            },
        ),
    };
    g.items.clear();
    recount(g);
    let p = show(&rec, true);
    let step = steps(&p)[0];
    assert_eq!(attr(step, "rustev.generation.state"), Some(&s("skipped")));
    assert_eq!(
        attr(step, "rustev.generation.skip_reason"),
        Some(&s("source_unresolved"))
    );
    assert_eq!(attr(step, "rustev.timing"), Some(&s("not_recorded")));
    assert!(fields(step).is_empty());
    assert!(!text(&p.lines).contains("CANARY"));

    let (mut rec, _) = generation();
    let g = entry(&mut rec);
    g.items[0].generated.get_mut("why").unwrap().source = TextSource::ServedFromCache {
        original_decision_id: "CANARY-original".into(),
    };
    g.notices.push(TextNotice {
        kind: TextNoticeKind::OwnershipViolation,
        step: STEP.into(),
        instance: vec![],
        field: "why".into(),
    });
    let p = show(&rec, true);
    let step = steps(&p)[0];
    assert_eq!(
        ev(fields(step)["why"], "source"),
        Some(&s("served_from_cache"))
    );
    assert_eq!(
        attr(step, "rustev.generation.notices"),
        Some(&TraceValue::Int(1))
    );
    let n = step.events.last().unwrap();
    assert_eq!(n.name, "rustev.notice");
    assert_eq!(ev(n, "kind"), Some(&s("ownership_violation")));
    assert_eq!(ev(n, "step"), Some(&s(STEP)));
    assert!(!text(&p.lines).contains("CANARY"));
}

#[test]
fn a_cancelled_generation_keeps_its_requests_under_one_step() {
    let (mut rec, _) = generation();
    rec.termination = Termination::Cancelled;
    rec.core = CoreEvidence::NotProduced;
    let p = show(&rec, true);
    let steps = steps(&p);
    assert_eq!(steps_kinds(&p), ["generate"]);
    assert!(attr(steps[0], "rustev.generation.state").is_none());
    assert_eq!(
        p.lines
            .iter()
            .filter(|l| l.name == "rustev.attempt")
            .count(),
        2
    );
}

/// The generate operation is named on a request that generates, and not on
/// one that screens what was generated.
#[test]
fn generate_attempts_name_their_operation_and_screening_attempts_do_not() {
    use rustev_contract::screening::{
        ScreenCache, ScreenChargedUnits, ScreenRequest, ScreenUnitBasis,
    };
    let (mut rec, plan) = generation();
    rec.requests[1].screen = Some(ScreenRequest {
        cache: ScreenCache::Miss,
        units: ScreenChargedUnits {
            computed: Some(5),
            reported: Some(2),
            charged: 2,
            basis: ScreenUnitBasis::Reported,
            bound_violation: None,
        },
    });
    let mut b = Bindings::default();
    b.providers.insert(
        rec.requests[0].attempts[0].backend_id.clone(),
        "example-provider".into(),
    );
    let p = project_golden(
        &rec,
        Some(&plan),
        &BTreeMap::new(),
        &b,
        RedactionPolicy::default(),
    );
    let ops: Vec<_> = p
        .lines
        .iter()
        .filter(|l| l.name == "rustev.attempt")
        .map(|l| attr(l, "gen_ai.operation.name"))
        .collect();
    assert_eq!(ops, [Some(&s("generate")), None]);
}

/// Screening a generated field is a request of its generate step, whatever
/// step id the request carries (3.2). The record's own evidence settles it
/// without a registered plan, and an id that only looks like one does not.
#[test]
fn an_output_screening_request_is_an_attempt_of_its_generate_step() {
    use rustev_contract::generation::output_screen_step;
    let (mut rec, _) = generation();
    rec.requests[1].step = output_screen_step(STEP, "headline");
    let p = show(&rec, false);
    assert_eq!(steps_kinds(&p), ["generate"]);
    let step = steps(&p)[0];
    assert_eq!(attr(step, "rustev.step.id"), Some(&s(STEP)));
    let parents: Vec<_> = p
        .lines
        .iter()
        .filter(|l| l.name == "rustev.attempt")
        .map(|l| l.parent_span_id.as_deref())
        .collect();
    assert_eq!(parents, [Some(step.span_id.as_str()); 2]);

    rec.requests[1].step = output_screen_step(STEP, "not_a_field");
    assert_eq!(steps(&show(&rec, false)).len(), 2);
}

/// The event bound of 028 3.5.5 on a generate step, whose fields are events.
#[test]
fn field_events_beyond_the_bound_are_counted_and_the_counts_stay_whole() {
    let (mut rec, _) = generation();
    let g = entry(&mut rec);
    let item = g.items[0].clone();
    g.items = vec![item; 50];
    recount(g);
    let p = show(&rec, true);
    let step = steps(&p)[0];
    assert_eq!(step.events.len(), 128);
    // One transition and 150 fields.
    assert_eq!(attr(step, "rustev.events_cut"), Some(&TraceValue::Int(23)));
    assert_eq!(p.events_cut, 23);
    for (k, n) in [("generated", 100), ("absent", 50)] {
        let k = format!("rustev.generation.count.{k}");
        assert_eq!(attr(step, &k), Some(&TraceValue::Int(n)), "{k}");
    }
}

/// I-1, under a policy that allows every field of the catalogue by name.
#[test]
fn no_digest_of_a_generated_or_context_value_is_exported_under_any_policy() {
    let (mut rec, plan) = generation();
    let digest = entry(&mut rec).items[0].generated["why"]
        .value_digest
        .clone()
        .unwrap();
    let canary: rustev_contract::ids::ContentDigest =
        serde_json::from_value(serde_json::json!(format!("sha256:{}", "c".repeat(64)))).unwrap();
    entry(&mut rec).items[0].context =
        BTreeMap::from([("area".to_string(), digest), ("place".to_string(), canary)]);
    let all: BTreeSet<&str> = trace_fields::CATALOGUE
        .iter()
        .map(|e| e.name)
        .filter(|n| added_by_080(n))
        .collect();
    let allow = allow_all(&all.into_iter().collect::<Vec<_>>());
    let found = digests(&mut rec);
    assert_eq!(found.len(), 4);
    for policy in [allow, RedactionPolicy::default()] {
        let p = project_golden(
            &rec,
            Some(&plan),
            &BTreeMap::new(),
            &Bindings::default(),
            policy,
        );
        let out = text(&p.lines);
        for d in &found {
            assert!(!out.contains(d.trim_start_matches("sha256:")), "{d}");
        }
        assert!(!out.contains("digest\":{\"v\":\"sha256"));
    }
}

fn text(lines: &[TraceLine]) -> String {
    String::from_utf8(encode(lines).unwrap()).unwrap()
}

// The sink through the runtime.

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
}

/// A primary sink accepting `accepts` and keeping each record's bytes.
struct Primary {
    accepts: &'static [&'static str],
    got: Mutex<Vec<Vec<u8>>>,
}

impl Primary {
    fn new(accepts: &'static [&'static str]) -> Arc<Self> {
        Arc::new(Primary {
            accepts,
            got: Mutex::new(vec![]),
        })
    }
}

impl EvidenceSink for Primary {
    fn deliver<'a>(&'a self, record: &'a RunRecord) -> BoxFuture<'a, Result<String, String>> {
        self.got
            .lock()
            .unwrap()
            .push(record.record_canonical().unwrap());
        Box::pin(async { Ok("primary".to_string()) })
    }
    fn accepts(&self, schema: &str) -> bool {
        self.accepts.contains(&schema)
    }
}

/// One scripted answer for every call.
struct Backend {
    descriptor: BackendDescriptor,
    answer: Result<RawOutput, (AdapterFailure, String)>,
}

impl DecisionBackend for Backend {
    fn descriptor(&self) -> &BackendDescriptor {
        &self.descriptor
    }
    fn cost_model(&self) -> CostModel {
        CostModel::Bounded
    }
    fn cost_bound(&self, _: &[u8]) -> CostBound {
        CostBound::Bounded { max_units: 1 }
    }
    fn infer<'a>(&'a self, call: AttemptCall<'a>) -> BoxFuture<'a, AttemptReport> {
        let request: serde_json::Value = serde_json::from_slice(call.projection).unwrap();
        let screens = request["task"] == "rustev.screen/1";
        Box::pin(async move {
            AttemptReport {
                result: if screens {
                    Ok(RawOutput::Screen {
                        blocked: false,
                        categories: vec![],
                        units: ScreenUnits::NotReported,
                    })
                } else {
                    self.answer.clone()
                },
                charge: Charge::Observed { units: 1 },
                cancel: CancelAck::NotRequested,
                remote: RemoteEnd::Finished,
            }
        })
    }
}

struct Case {
    plan: Plan,
    descriptor: BackendDescriptor,
    snapshot: Snapshot,
    answer: Result<RawOutput, (AdapterFailure, String)>,
}

fn json_file(path: &str) -> serde_json::Value {
    serde_json::from_slice(&std::fs::read(here(path)).unwrap()).unwrap()
}

const CANARY: &str = "GENERATED-CANARY-080";

fn generate_case() -> Case {
    let dir = "../../tools/rustev-conformance/fixtures/capture/capture-generation";
    Case {
        plan: generation().1,
        descriptor: serde_json::from_value(json_file(&format!("{dir}.descriptor.json"))).unwrap(),
        snapshot: Snapshot::parse(&std::fs::read(here(&format!("{dir}.snapshot.json"))).unwrap())
            .unwrap(),
        answer: Ok(RawOutput::TextRecord(BTreeMap::from([
            (
                "headline".into(),
                TextValue::Text(format!("Hello {CANARY}")),
            ),
            ("why".into(), TextValue::Text("A useful choice".into())),
            ("tags".into(), TextValue::List(vec!["quiet".into()])),
        ]))),
    }
}

/// `generate_case` with each generated text screened by the same backend.
fn screened_output_case() -> Case {
    let mut case = generate_case();
    let mut definition = case.plan.definition.clone();
    let PlanStepDetail::Generate(g) = &case.plan.steps[0].detail else {
        panic!("{:?}", case.plan.steps[0])
    };
    let template = g.template.clone();
    output_screening::configure(&mut definition, &mut case.descriptor);
    case.plan = compile_with_templates(
        &definition,
        std::slice::from_ref(&case.descriptor),
        &[],
        &[],
        None,
        std::slice::from_ref(&template),
    )
    .unwrap()
    .plan;
    case
}

/// The core's extraction plan with a backend that never answers.
fn extract_case() -> Case {
    let mut descriptor = generate_case().descriptor;
    descriptor.operations = serde_json::from_value(serde_json::json!([{
        "operation": "extract", "max_options": 32,
        "output": {"typed_record": {"structure": "json_schema", "max_output_bytes": 65536,
            "max_options": 32, "option_logprobs": false}}
    }]))
    .unwrap();
    Case {
        plan: Plan::parse(
            &std::fs::read(here(
                "../../crates/rustev-core/tests/golden/extraction.plan.json",
            ))
            .unwrap(),
        )
        .unwrap(),
        descriptor,
        snapshot: generate_case().snapshot,
        answer: Err((AdapterFailure::Permanent, "scripted".into())),
    }
}

fn runtime(
    case: &Case,
    sink: Arc<dyn EvidenceSink>,
) -> (Runtime, Result<rustev_runtime::PreparedPlan, PrepareError>) {
    let compiled =
        Compiled::load_checked(&case.plan, std::slice::from_ref(&case.descriptor), &[]).unwrap();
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
    .backend(
        Arc::new(Backend {
            descriptor: case.descriptor.clone(),
            answer: case.answer.clone(),
        }),
        1,
    )
    .build()
    .unwrap();
    let prepared = rt.prepare(compiled);
    (rt, prepared)
}

async fn decide(case: &Case, sink: Arc<dyn EvidenceSink>) -> Result<Decided, DecideError> {
    let (rt, prepared) = runtime(case, sink);
    rt.decide(
        &prepared.unwrap(),
        DecisionRequest {
            decision_id: "d-080".into(),
            snapshot: case.snapshot.clone(),
            evaluation_time: Timestamp::from_ms(1_790_164_800_000).unwrap(),
            deadline_ms: None,
            principal_handle: vec![],
        },
        &CancelSignal::new(),
    )
    .await
}

fn telemetry(case: &Case) -> (Arc<OtelSink>, Arc<Trees>) {
    let ex = Arc::new(Trees::default());
    let otel = OtelSink::with_parts(
        SinkConfig {
            key: Some(test_key()),
            ..SinkConfig::default()
        },
        ex.clone(),
        Arc::new(rustev_otel::SystemClock::default()),
        Box::new(SeededIds::new(b"080")),
    )
    .unwrap();
    otel.register_plan(&case.plan);
    (Arc::new(otel), ex)
}

fn tee(primary: Arc<Primary>, telemetry: Arc<OtelSink>, require_telemetry: bool) -> Arc<TeeSink> {
    Arc::new(TeeSink {
        primary,
        telemetry,
        require_telemetry,
        telemetry_timeout_ms: 5_000,
    })
}

async fn settle(s: &OtelSink) {
    for _ in 0..1000 {
        if s.stats().spans.in_flight == 0 {
            return;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("telemetry still in flight: {:?}", s.stats());
}

const ALL: &[&str] = &[schema::RUN, schema::RUN_V2, schema::RUN_V3];

#[tokio::test]
async fn the_sink_accepts_the_versions_it_projects_and_the_tee_needs_both() {
    let (otel, _) = telemetry(&generate_case());
    for v in ALL {
        assert!(otel.accepts(v), "{v}");
        assert!(tee(Primary::new(ALL), otel.clone(), false).accepts(v));
    }
    assert!(!otel.accepts("rustev.run/4"));
    assert_eq!(otel.run_schema(), schema::RUN);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_generation_plan_decides_with_telemetry_and_exports_no_text() {
    let case = generate_case();
    let alone = Primary::new(ALL);
    let a = decide(&case, alone.clone()).await.unwrap();
    let (otel, ex) = telemetry(&case);
    let primary = Primary::new(ALL);
    let b = decide(&case, tee(primary.clone(), otel.clone(), true))
        .await
        .unwrap();
    settle(&otel).await;
    // I-2: telemetry changes neither the record nor the text result.
    assert_eq!(*alone.got.lock().unwrap(), *primary.got.lock().unwrap());
    assert_eq!(
        a.text_result.unwrap().record_canonical().unwrap(),
        b.text_result.as_ref().unwrap().record_canonical().unwrap()
    );
    let trees = ex.0.lock().unwrap();
    assert_eq!(trees.len(), 1);
    let out = text(&trees[0].lines);
    assert!(out.contains("\"generate\""), "{out}");
    let shown = String::from_utf8(b.text_result.unwrap().record_canonical().unwrap()).unwrap();
    assert!(shown.contains(CANARY));
    let everything = format!("{out}{:?}{:?}", trees[0], otel.metrics());
    assert!(!everything.contains(CANARY));
    assert!(!everything.contains("A useful choice"));
    let mut rec = (*b.record).clone();
    let found = digests(&mut rec);
    assert_eq!(found.len(), 3);
    for d in found {
        assert!(!everything.contains(d.trim_start_matches("sha256:")));
    }
}

/// Screened output end to end: required telemetry is delivered, and every
/// request of the step is an attempt of its one span (3.2).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_generation_plan_that_screens_its_output_keeps_its_telemetry() {
    let case = screened_output_case();
    let (otel, ex) = telemetry(&case);
    let d = decide(&case, tee(Primary::new(ALL), otel.clone(), true))
        .await
        .unwrap();
    settle(&otel).await;
    assert_eq!(d.record.requests.len(), 3, "one round, two screened fields");
    assert!(otel.stats().decisions_lost.is_empty());
    let trees = ex.0.lock().unwrap();
    let named =
        |n: &str| -> Vec<&TraceLine> { trees[0].lines.iter().filter(|l| l.name == n).collect() };
    let step = named("rustev.step");
    assert_eq!(step.len(), 1);
    assert_eq!(attr(step[0], "rustev.step.kind"), Some(&s("generate")));
    let attempts = named("rustev.attempt");
    assert_eq!(attempts.len(), 3);
    for a in attempts {
        assert_eq!(a.parent_span_id.as_ref(), Some(&step[0].span_id));
    }
}

/// A cancelled decision has no evidence; the registered plan's screener
/// binding names the step.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_cancelled_decision_keeps_its_output_screening_under_the_step() {
    let case = screened_output_case();
    let d = decide(&case, Primary::new(ALL)).await.unwrap();
    let mut rec = (*d.record).clone();
    rec.termination = Termination::Cancelled;
    rec.core = CoreEvidence::NotProduced;
    let p = project_golden(
        &rec,
        Some(&case.plan),
        &BTreeMap::new(),
        &Bindings::default(),
        RedactionPolicy::default(),
    );
    assert_eq!(steps_kinds(&p), ["generate"]);
    assert_eq!(p.facts.attempts.len(), 3);
}

/// Every span id comes from the host's source, a skipped step's included.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_generate_step_without_requests_takes_its_span_id_from_the_source() {
    let case = generate_case();
    let (mut rec, _) = generation();
    rec.requests.clear();
    let mut ids = vec![];
    for _ in 0..2 {
        let (otel, ex) = telemetry(&case);
        otel.deliver(&rec).await.unwrap();
        settle(&otel).await;
        let trees = ex.0.lock().unwrap();
        ids.push(
            trees[0]
                .lines
                .iter()
                .map(|l| l.span_id.clone())
                .collect::<Vec<_>>(),
        );
    }
    assert!(ids[0].len() >= 3, "{ids:?}");
    assert_eq!(ids[0], ids[1]);
}

/// Section 5, rows 2 and 3 (R-1).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_step_kind_without_rows_is_one_counted_loss() {
    let case = extract_case();
    let alone = Primary::new(ALL);
    decide(&case, alone.clone()).await.unwrap();

    let (otel, ex) = telemetry(&case);
    let primary = Primary::new(ALL);
    decide(&case, tee(primary.clone(), otel.clone(), false))
        .await
        .unwrap();
    settle(&otel).await;
    assert_eq!(*alone.got.lock().unwrap(), *primary.got.lock().unwrap());
    let lost = otel.stats().decisions_lost;
    assert_eq!(
        lost.into_iter().collect::<Vec<_>>(),
        [(loss::PROJECTION_UNKNOWN, 1)]
    );
    assert!(ex.0.lock().unwrap().is_empty(), "never a guessed span");

    let (otel, _) = telemetry(&case);
    let r = decide(&case, tee(Primary::new(ALL), otel.clone(), true)).await;
    assert!(matches!(r, Err(DecideError::EvidenceNotDelivered { .. })));
    assert_eq!(
        otel.stats().decisions_lost.get(loss::PROJECTION_UNKNOWN),
        Some(&1)
    );
}

/// Section 5, row 4: the primary's own refusal is kept.
#[tokio::test]
async fn a_primary_of_version_1_still_refuses_a_plan_3() {
    let case = generate_case();
    let (otel, _) = telemetry(&case);
    let (_, prepared) = runtime(&case, tee(Primary::new(&[schema::RUN]), otel, false));
    assert!(matches!(
        prepared,
        Err(PrepareError::SinkVersionUnsupported { schema }) if schema == schema::RUN_V3
    ));
}

/// Every transition keeps its event, each at its own request's start.
#[test]
fn transitions_of_every_request_are_kept() {
    let (mut rec, _) = generation();
    rec.requests[0].transitions.push(Transition::Fallback {
        after: 1,
        class: FailureClass::Overloaded,
        to: 1,
    });
    rec.requests[1].attempts[0].dispatched_ms = 7;
    rec.requests[1].attempts[0].ended_ms = 9;
    rec.timing.elapsed_ms = 10;
    let p = show(&rec, true);
    let step = steps(&p)[0];
    let at: Vec<u64> = step.events.iter().map(|e| e.time_unix_nanos).collect();
    let ms = |n: u64| ANCHOR_NANOS + n * 1_000_000;
    assert_eq!(at, [ms(0), ms(7), ms(9), ms(9), ms(9)]);
    assert_eq!((step.start_unix_nanos, step.end_unix_nanos), (ms(0), ms(9)));
    assert_eq!(p.facts.fallbacks, 1);
}
