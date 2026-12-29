//! Synthetic generation acceptance on the injected manual clock (037).
mod common;
use common::*;
use rustev_contract::definition::*;
use rustev_contract::descriptor::{BackendDescriptor, OutputKind, TextStructure};
use rustev_contract::execution::{CostPolicy, Delay, ExecutionPolicy, FailureClass};
use rustev_contract::generation::*;
use rustev_contract::generation_result::*;
use rustev_contract::output::{RawOutput, TextValue};
use rustev_contract::run::{Charge, CostBound, RunRecord};
use rustev_contract::{Document, Identified};
use rustev_core::{compile_with_templates, seams::*};
use rustev_runtime::{Completion, DecisionRequest, GenerationEvent, ManualClock, Runtime};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;
fn fixture() -> (Definition, PromptTemplate, BackendDescriptor) {
    let mut d = common::support_routing();
    d.schema = "rustev.definition/2".into();
    d.inputs.clear();
    d.policy=serde_json::from_value(json!({"on_unresolved":[],"rules":[{"id":"default","when":"always","then":{"propose":{"action":"recommend","params":[]}}}],"adjustments":[]})).unwrap();
    let p:PromptTemplate=serde_json::from_value(json!({"schema":"rustev.prompt-template/1","id":"item-text","version":"1.0.0","instructions":"Describe the item.","params":[]})).unwrap();
    let mut g: Value = serde_json::from_str(include_str!(
        "../../rustev-contract/tests/fixtures/generate-step.json"
    ))
    .unwrap();
    let body = &mut g["body"]["generate"];
    body["for_each"] = json!("none");
    body["template"]["params"] = json!({});
    body["template"]["digest"] = json!(p.id().unwrap());
    body["projection"] = json!([]);
    body["carry"] = json!([]);
    body["backstop"]["fields"] =
        json!({"headline":{"text":"An option"},"why":{"text":"A useful choice."}});
    d.steps = vec![serde_json::from_value(g).unwrap()];
    let mut b = common::linear_head();
    b.operations = vec![common::support(
        Operation::Generate,
        OutputKind::TextRecord {
            structure: TextStructure::JsonSchema,
            max_output_bytes: 4096,
            languages: vec!["en-GB".into()],
            streaming: true,
        },
        32,
    )];
    (d, p, b)
}

struct Sink;
impl EvidenceSink for Sink {
    fn accepts(&self, _: &str) -> bool {
        true
    }
    fn deliver<'a>(&'a self, _: &'a RunRecord) -> BoxFuture<'a, Result<String, String>> {
        Box::pin(async { Ok("receipt".into()) })
    }
}
struct StreamBackend(Handle);
impl DecisionBackend for StreamBackend {
    fn descriptor(&self) -> &BackendDescriptor {
        self.0.descriptor()
    }
    fn cost_model(&self) -> rustev_contract::run::CostModel {
        self.0.cost_model()
    }
    fn cost_bound(&self, p: &[u8]) -> CostBound {
        self.0.cost_bound(p)
    }
    fn infer<'a>(&'a self, c: AttemptCall<'a>) -> BoxFuture<'a, AttemptReport> {
        self.0.infer(c)
    }
    fn infer_generation<'a>(
        &'a self,
        c: AttemptCall<'a>,
        fields: &'a dyn GenerationFields,
    ) -> BoxFuture<'a, AttemptReport> {
        fields.field("headline", TextValue::Text("Provisional".into()));
        fields.field("why", TextValue::Text("BAD\tTEXT".into()));
        fields.field("tags", TextValue::List(vec!["quiet".into()]));
        fields.field("unknown", TextValue::Text("SECRET".into()));
        self.0.infer(c)
    }
}
fn req(id: &str) -> DecisionRequest {
    DecisionRequest {
        decision_id: id.into(),
        snapshot: snapshot(vec![]),
        evaluation_time: ts(0),
        deadline_ms: None,
        principal_handle: b"tenant-a".to_vec(),
    }
}
fn output(headline: &str, why: &str) -> RawOutput {
    RawOutput::TextRecord(BTreeMap::from([
        ("headline".into(), TextValue::Text(headline.into())),
        ("why".into(), TextValue::Text(why.into())),
        ("tags".into(), TextValue::List(vec!["quiet".into()])),
    ]))
}
fn answer() -> Answer {
    Answer::Output(
        output("Hello", "A useful choice"),
        Charge::Observed { units: 1 },
    )
}
type Setup = (
    Arc<Runtime>,
    Arc<rustev_runtime::PreparedPlan>,
    Arc<Scripted>,
    ManualClock,
);
fn setup(
    policy: Option<&ExecutionPolicy>,
    f: impl Fn(&Call) -> Answer + Send + Sync + 'static,
    stream: bool,
) -> Setup {
    setup_with(policy, f, stream, |_| {}, Arc::new(Sink))
}
fn setup_with(
    policy: Option<&ExecutionPolicy>,
    f: impl Fn(&Call) -> Answer + Send + Sync + 'static,
    stream: bool,
    edit: impl FnOnce(&mut Definition),
    sink: Arc<dyn EvidenceSink>,
) -> Setup {
    let (mut d, p, mut b) = fixture();
    edit(&mut d);
    if matches!(&d.steps[0].body, StepBody::Generate(g) if matches!(g.screen.output, ScreenOutput::Screener { .. }))
    {
        output_screening::configure(&mut d, &mut b);
    }
    start_runtime((d, p, b), policy, f, stream, sink, config(4, 4, 4), 1)
}
fn start_runtime(
    (d, p, b): (Definition, PromptTemplate, BackendDescriptor),
    policy: Option<&ExecutionPolicy>,
    f: impl Fn(&Call) -> Answer + Send + Sync + 'static,
    stream: bool,
    sink: Arc<dyn EvidenceSink>,
    config: rustev_runtime::RuntimeConfig,
    permits: usize,
) -> Setup {
    let compiled =
        compile_with_templates(&d, std::slice::from_ref(&b), &[], &[], policy, &[p]).unwrap();
    let backend = Scripted::new(b, f);
    let clock = ManualClock::new();
    let handle: Arc<dyn DecisionBackend> = if stream {
        Arc::new(StreamBackend(Handle(backend.clone())))
    } else {
        Arc::new(Handle(backend.clone()))
    };
    let rt = Arc::new(
        Runtime::builder(Arc::new(clock.clone()), sink, config)
            .backend(handle, permits)
            .build()
            .unwrap(),
    );
    let plan = Arc::new(rt.prepare(compiled).unwrap());
    (rt, plan, backend, clock)
}
#[tokio::test]
async fn success_and_run_record_contain_only_validated_text_or_digests() {
    let (rt, p, b, _) = setup(None, |_| answer(), false);
    let d = rt
        .decide(&p, req("success"), &CancelSignal::new())
        .await
        .unwrap();
    assert_eq!(b.dispatched().len(), 1);
    let t = d.text_result.unwrap();
    assert_eq!(t.text_origin, TextOrigin::Generated);
    assert_eq!(t.counts.generated, 3);
    assert_eq!(d.record.schema, "rustev.run/3");
    let bytes = d.record.record_canonical().unwrap();
    assert!(!String::from_utf8_lossy(&bytes).contains("Hello"));
    assert_eq!(RunRecord::parse(&bytes).unwrap(), *d.record);
}
#[tokio::test]
async fn retries_and_backend_failure_backstop() {
    let policy = execution(
        CostPolicy::Hard { max_units: 10 },
        vec![step_exec(
            "item_text",
            2,
            &[FailureClass::Transient],
            Delay::None,
            &[],
            &[],
        )],
    );
    let (rt, p, b, _) = setup(
        Some(&policy),
        |c| {
            if c.n == 1 {
                Answer::Fail(
                    AdapterFailure::Transient,
                    "again".into(),
                    Charge::Observed { units: 1 },
                )
            } else {
                answer()
            }
        },
        false,
    );
    let d = rt
        .decide(&p, req("retry"), &CancelSignal::new())
        .await
        .unwrap();
    assert_eq!(b.dispatched().len(), 2);
    assert_eq!(d.text_result.unwrap().text_origin, TextOrigin::Generated);
    assert_eq!(d.record.requests[0].attempts.len(), 2);
    let (rt, p, _, _) = setup(
        None,
        |_| {
            Answer::Fail(
                AdapterFailure::Permanent,
                "offline".into(),
                Charge::Observed { units: 1 },
            )
        },
        false,
    );
    let d = rt
        .decide(&p, req("failure"), &CancelSignal::new())
        .await
        .unwrap();
    assert!(matches!(
        d.text_result.unwrap().steps[0].items[0].generated["headline"].origin,
        FieldOrigin::Backstop { .. }
    ));
}
#[tokio::test]
async fn repair_round_trip_preserves_valid_fields() {
    let (rt, p, b, _) = setup(
        None,
        |c| {
            if c.attempt_id.contains("repair:1") {
                assert!(!c.projection.to_string().contains("BAD"));
                Answer::Output(
                    RawOutput::TextRecord(BTreeMap::from([(
                        "why".into(),
                        TextValue::Text("Fixed".into()),
                    )])),
                    Charge::Observed { units: 1 },
                )
            } else {
                Answer::Output(output("Keep", "BAD\tTEXT"), Charge::Observed { units: 1 })
            }
        },
        false,
    );
    let d = rt
        .decide(&p, req("repair"), &CancelSignal::new())
        .await
        .unwrap();
    assert_eq!(b.dispatched().len(), 2);
    let t = d.text_result.unwrap();
    let fields = &t.steps[0].items[0].generated;
    assert_eq!(
        fields["headline"].value,
        Some(TextValue::Text("Keep".into()))
    );
    assert_eq!(fields["headline"].origin, FieldOrigin::Generated);
    assert_eq!(fields["why"].origin, FieldOrigin::Repaired);
}
#[tokio::test]
async fn deadline_and_cancellation_end_generation() {
    for cancel_it in [false, true] {
        let (rt, p, b, clock) = setup(None, |_| Answer::Gate, false);
        let cancel = CancelSignal::new();
        let signal = cancel.clone();
        let h = tokio::spawn(async move { rt.decide(&p, req("wait"), &signal).await });
        until(|| !b.gated().is_empty()).await;
        if cancel_it {
            cancel.raise();
        } else {
            clock.advance(1500);
        }
        let d = done(h).await.unwrap();
        if cancel_it {
            assert!(matches!(d.completion, Completion::Cancelled));
            assert!(d.text_result.is_none());
        } else {
            let text = d.text_result.unwrap();
            assert_eq!(text.text_origin, TextOrigin::Backstop);
            assert_eq!(text.counts.backstop, 2);
            assert_eq!(text.counts.absent, 1);
            assert_eq!(text.counts.reasons[&TextReason::Deadline], 3);
            for (name, f) in &text.steps[0].items[0].generated {
                assert_eq!(
                    f.origin,
                    if name == "tags" {
                        FieldOrigin::Absent {
                            reason: TextReason::Deadline,
                        }
                    } else {
                        FieldOrigin::Backstop {
                            reason: TextReason::Deadline,
                        }
                    }
                );
            }
            assert_eq!(
                d.record.termination,
                rustev_contract::run::Termination::Judged
            );
        }
        assert_eq!(b.dispatched().len(), 1);
    }
}
#[tokio::test]
async fn cancellation_with_an_in_flight_request_stops_pending_dispatch() {
    let (rt, p, b, _) = setup_with(
        None,
        |_| Answer::Gate,
        false,
        |d| {
            d.limits.max_semantic_requests = 10;
            let step = d.steps[0].clone();
            // Four runtime slots, one backend permit, and a fifth pending step.
            d.steps = (0..5)
                .map(|i| {
                    let mut step = step.clone();
                    step.id = format!("text_{i}");
                    step
                })
                .collect();
        },
        Arc::new(Sink),
    );
    *b.on_cancel.lock().unwrap() = OnCancel::Stop(Charge::Observed { units: 1 });
    let cancel = CancelSignal::new();
    let signal = cancel.clone();
    let h = tokio::spawn(async move { rt.decide(&p, req("cancel-pending"), &signal).await });
    until(|| !b.gated().is_empty()).await;
    assert_eq!(b.dispatched().len(), 1);
    cancel.raise();
    let d = done(h).await.unwrap();
    assert!(matches!(d.completion, Completion::Cancelled));
    assert!(d.text_result.is_none());
    assert_eq!(b.dispatched().len(), 1);
    assert_eq!(
        d.record.termination,
        rustev_contract::run::Termination::Cancelled
    );
    assert_eq!(
        d.record.core,
        rustev_contract::run::CoreEvidence::NotProduced
    );
    assert_eq!(d.record.requests.len(), 4);
    assert!(
        d.record
            .requests
            .iter()
            .all(|r| r.result == rustev_contract::run::RequestResult::NotSupplied)
    );
    assert_eq!(
        d.record
            .requests
            .iter()
            .map(|r| r.attempts.len())
            .sum::<usize>(),
        1
    );
    // Pending work must not even enter the request driver after cancellation.
    assert!(d.record.requests.iter().all(|r| r.step != "text_4"));
}
#[tokio::test]
async fn streaming_cancellation_closes_without_complete() {
    for cancel_before_start in [false, true] {
        let (rt, p, b, _) = setup(None, |_| Answer::Gate, true);
        let cancel = CancelSignal::new();
        if cancel_before_start {
            cancel.raise();
        }
        let (future, mut stream) = rt
            .decide_streaming(&p, req("stream-cancel"), &cancel, 8)
            .unwrap();
        let consume = async {
            if !cancel_before_start {
                until(|| !b.gated().is_empty()).await;
                cancel.raise();
            }
            let mut events = vec![];
            while let Some(event) = stream.recv().await {
                events.push(event);
            }
            if cancel_before_start {
                assert!(events.is_empty());
                assert!(b.dispatched().is_empty());
            } else {
                assert_eq!(events.len(), 2);
                for (event, expected) in events.iter().zip(["headline", "tags"]) {
                    assert!(matches!(event, GenerationEvent::Field {
                        field, provisional: true, ..
                    } if field == expected));
                }
            }
            assert!(stream.recv().await.is_none());
        };
        let (decision, ()) = tokio::join!(future, consume);
        let decision = decision.unwrap();
        assert!(matches!(decision.completion, Completion::Cancelled));
        assert!(decision.text_result.is_none());
    }
}

#[tokio::test]
async fn fields_arrive_during_attempt_and_only_valid_fields_are_exposed() {
    let (rt, p, b, _) = setup(None, |_| Answer::Gate, true);
    let cancel = CancelSignal::new();
    let (future, mut stream) = rt.decide_streaming(&p, req("stream"), &cancel, 8).unwrap();
    let consume = async {
        let first = stream.recv().await.unwrap();
        assert!(
            matches!(first,GenerationEvent::Field{ref field,provisional:true,..} if field=="headline")
        );
        assert!(
            matches!(stream.recv().await.unwrap(),GenerationEvent::Field{ref field,..} if field=="tags")
        );
        until(|| !b.gated().is_empty()).await;
        b.release(&b.gated()[0], answer());
        let mut events = vec![];
        while let Some(e) = stream.recv().await {
            events.push(e);
        }
        assert!(
            matches!(events.first(),Some(GenerationEvent::Superseded{field,..}) if field=="headline")
        );
        assert!(matches!(
            events.last(),
            Some(GenerationEvent::Complete { .. })
        ));
        assert_eq!(events.len(), 2);
    };
    let (d, ()) = tokio::join!(future, consume);
    d.unwrap();
}
#[tokio::test]
async fn absent_final_value_supersedes_provisional_before_complete() {
    let (rt, p, _, _) = setup(
        None,
        |_| {
            Answer::Output(
                RawOutput::TextRecord(BTreeMap::new()),
                Charge::Observed { units: 1 },
            )
        },
        true,
    );
    let cancel = CancelSignal::new();
    let (future, mut stream) = rt.decide_streaming(&p, req("absent"), &cancel, 8).unwrap();
    let decided = future.await.unwrap();
    let text = decided.text_result.unwrap();
    let tags = &text.steps[0].items[0].generated["tags"];
    assert_eq!(tags.value, None);
    assert_eq!(
        tags.origin,
        FieldOrigin::Absent {
            reason: TextReason::InvalidOutput
        }
    );
    let mut events = vec![];
    while let Some(event) = stream.recv().await {
        events.push(event);
    }
    // Spec 037 3.13.2: each queued value replaced by a backstop or an
    // absent slot gets exactly one control event, even across repair rounds.
    for (index, event) in events.iter().enumerate() {
        if let GenerationEvent::Field {
            step,
            item,
            field,
            attempt_id,
            ..
        } = event
        {
            let origin = &text.steps[0].items[0].generated[field].origin;
            let expected = GenerationEvent::Superseded {
                step: step.clone(),
                item: item.clone(),
                field: field.clone(),
                attempt_id: attempt_id.clone(),
                origin: origin.clone(),
            };
            assert_eq!(
                events[index + 1..]
                    .iter()
                    .filter(|e| **e == expected)
                    .count(),
                1
            );
        }
    }
    assert!(
        events
            .iter()
            .any(|e| matches!(e, GenerationEvent::Field { field, .. } if field == "tags"))
    );
    assert_eq!(
        events.last(),
        Some(&GenerationEvent::Complete {
            text_origin: text.text_origin
        })
    );
}

#[tokio::test]
async fn slow_consumer_drops_fields_and_reports_lag_without_superseding_dropped_fields() {
    let (rt, p, _, _) = setup(None, |_| answer(), true);
    let cancel = CancelSignal::new();
    let (future, mut stream) = rt.decide_streaming(&p, req("slow"), &cancel, 1).unwrap();
    future.await.unwrap();
    let mut events = vec![];
    while let Some(e) = stream.recv().await {
        events.push(e);
    }
    assert!(matches!(events[0], GenerationEvent::Field { .. }));
    assert!(
        events
            .iter()
            .any(|e| matches!(e, GenerationEvent::Lagged { count: 1 }))
    );
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, GenerationEvent::Superseded { .. }))
            .count(),
        1
    );
    assert!(matches!(
        events.last(),
        Some(GenerationEvent::Complete { .. })
    ));
}
fn cache_policy() -> ExecutionPolicy {
    let mut p = execution(CostPolicy::Hard { max_units: 100 }, vec![]);
    p.optimization=Some(serde_json::from_value(json!({"key_schema_version":1,"cache_namespace_version":1,"admission":"refuse","expiry":"injected_runtime_time","batch":null,"memory_cache":{"max_bytes":100000,"max_entries":100,"max_entry_bytes":10000,"max_scope_bytes":100000,"ttl_ms":10000,"eviction":"fifo"}})).unwrap());
    p
}
#[tokio::test]
async fn cache_hit_preserves_origin_and_cross_scope_misses() {
    let policy = cache_policy();
    let (rt, p, b, _) = setup(Some(&policy), |_| answer(), false);
    let first = rt
        .decide(&p, req("original"), &CancelSignal::new())
        .await
        .unwrap();
    let second = rt
        .decide(&p, req("cached"), &CancelSignal::new())
        .await
        .unwrap();
    assert_eq!(b.dispatched().len(), 1);
    let a = first.text_result.unwrap();
    let t = second.text_result.unwrap();
    let f = &t.steps[0].items[0].generated["headline"];
    assert_eq!(f.origin, a.steps[0].items[0].generated["headline"].origin);
    assert_eq!(
        f.source,
        TextSource::ServedFromCache {
            original_decision_id: "original".into()
        }
    );
    assert!(second.record.requests[0].attempts.is_empty());
    assert_eq!(
        RunRecord::parse(&second.record.record_canonical().unwrap()).unwrap(),
        *second.record
    );
    let mut other = req("other");
    other.principal_handle = b"tenant-b".to_vec();
    rt.decide(&p, other, &CancelSignal::new()).await.unwrap();
    assert_eq!(b.dispatched().len(), 2);
}

#[tokio::test]
async fn invalid_generation_record_preserves_unresolved_reason() {
    let (rt, p, _, _) = setup(
        None,
        |_| {
            Answer::Output(
                RawOutput::TextRecord(BTreeMap::from([(
                    "undeclared".into(),
                    TextValue::Text("SECRET".into()),
                )])),
                Charge::Observed { units: 1 },
            )
        },
        false,
    );
    let d = rt
        .decide(&p, req("invalid-record-reason"), &CancelSignal::new())
        .await
        .unwrap();
    let reason = rustev_contract::judgment::Unresolved::InvalidBackendOutput {
        detail: "undeclared or unrequested member".into(),
    };
    assert_eq!(
        d.record.requests[0].attempts[0].end,
        rustev_contract::run::AttemptEnd::Failed {
            class: FailureClass::InvalidOutput,
            detail: reason.to_string(),
        }
    );
}

#[tokio::test]
async fn invalid_records_fall_back_and_keep_ownership_notices() {
    let (d, template, primary) = fixture();
    let mut fallback = primary.clone();
    fallback.backend_id = "zz-generation-fallback".into();
    let policy = execution(
        CostPolicy::Unlimited,
        vec![step_exec(
            "item_text",
            1,
            &[],
            Delay::None,
            &["zz-generation-fallback"],
            &[FailureClass::InvalidOutput],
        )],
    );
    let compiled = compile_with_templates(
        &d,
        &[primary.clone(), fallback.clone()],
        &[],
        &[],
        Some(&policy),
        &[template],
    )
    .unwrap();
    let b = Scripted::new(primary, |_| {
        Answer::Output(
            RawOutput::TextRecord(BTreeMap::from([(
                "undeclared".into(),
                TextValue::Text("SECRET".into()),
            )])),
            Charge::Observed { units: 1 },
        )
    });
    let other = Scripted::new(fallback, |_| answer());
    let rt = Runtime::builder(
        Arc::new(ManualClock::new()),
        Arc::new(Sink),
        config(4, 4, 4),
    )
    .backend(Arc::new(Handle(b.clone())), 1)
    .backend(Arc::new(Handle(other.clone())), 1)
    .build()
    .unwrap();
    let p = rt.prepare(compiled).unwrap();
    let d = rt
        .decide(&p, req("record"), &CancelSignal::new())
        .await
        .unwrap();
    assert_eq!(b.dispatched().len(), 1);
    assert_eq!(other.dispatched().len(), 1);
    assert!(matches!(
        d.record.requests[0].attempts[0].end,
        rustev_contract::run::AttemptEnd::Failed {
            class: FailureClass::InvalidOutput,
            ..
        }
    ));
    let t = d.text_result.unwrap();
    assert_eq!(t.text_origin, TextOrigin::Generated);
    assert!(
        t.notices
            .iter()
            .any(|n| n.kind == TextNoticeKind::OwnershipViolation && n.field == "undeclared")
    );
}
#[tokio::test]
async fn step_cost_limit_and_retry_exhaustion_have_distinct_backstops() {
    for limited in [false, true] {
        let policy = execution(
            CostPolicy::Hard { max_units: 100 },
            vec![step_exec(
                "item_text",
                2,
                &[FailureClass::Transient],
                Delay::None,
                &[],
                &[],
            )],
        );
        let (rt, p, b, _) = setup_with(
            Some(&policy),
            |_| {
                Answer::Fail(
                    AdapterFailure::Transient,
                    "retry".into(),
                    Charge::Observed { units: 1 },
                )
            },
            false,
            |d| {
                if limited {
                    let StepBody::Generate(g) = &mut d.steps[0].body else {
                        panic!()
                    };
                    g.limits.max_cost_units = CostLimit::Units { n: 1 };
                }
            },
            Arc::new(Sink),
        );
        let d = rt
            .decide(&p, req("cost"), &CancelSignal::new())
            .await
            .unwrap();
        let reason = if limited {
            TextReason::BudgetExhausted
        } else {
            TextReason::RetriesExhausted
        };
        assert_eq!(
            d.text_result.unwrap().steps[0].items[0].generated["headline"].origin,
            FieldOrigin::Backstop { reason }
        );
        assert_eq!(b.dispatched().len(), if limited { 1 } else { 2 });
    }
}
#[tokio::test]
async fn repair_uses_original_item_deadline() {
    let (rt, p, b, clock) = setup_with(
        None,
        |_| Answer::Gate,
        false,
        |d| d.limits.deadline_ms = 10000,
        Arc::new(Sink),
    );
    let h = tokio::spawn(async move {
        rt.decide(&p, req("repair-deadline"), &CancelSignal::new())
            .await
    });
    until(|| b.gated().len() == 1).await;
    clock.advance(1000);
    b.release(
        &b.gated()[0],
        Answer::Output(output("Keep", "BAD\tTEXT"), Charge::Observed { units: 1 }),
    );
    until(|| b.dispatched().len() == 2 && b.gated().len() == 1).await;
    clock.advance(500);
    let d = done(h).await.unwrap();
    let t = d.text_result.unwrap();
    assert_eq!(
        t.steps[0].items[0].generated["headline"].origin,
        FieldOrigin::Generated
    );
    assert_eq!(
        t.steps[0].items[0].generated["why"].origin,
        FieldOrigin::Backstop {
            reason: TextReason::Deadline
        }
    );
}
#[tokio::test]
async fn waiting_for_a_backend_permit_does_not_start_the_item_clock() {
    let (rt, p, b, clock) = setup_with(
        None,
        |_| Answer::Gate,
        false,
        |d| d.limits.deadline_ms = 10000,
        Arc::new(Sink),
    );
    let start = |id| {
        let rt = rt.clone();
        let p = p.clone();
        tokio::spawn(async move { rt.decide(&p, req(id), &CancelSignal::new()).await })
    };
    let first = start("first");
    until(|| b.gated().len() == 1).await;
    let second = start("second");
    settle().await;
    clock.advance(1000);
    b.release(&b.gated()[0], answer());
    done(first).await.unwrap();
    until(|| b.dispatched().len() == 2).await;
    clock.advance(500);
    settle().await;
    assert!(!second.is_finished());
    clock.advance(1000);
    let d = done(second).await.unwrap();
    assert_eq!(d.record.requests[0].attempts[0].dispatched_ms, 1000);
}
#[tokio::test]
async fn cache_revalidates_invalid_fields_and_preserves_cached_repair_origin() {
    let policy = cache_policy();
    let (rt, p, b, _) = setup(
        Some(&policy),
        |c| {
            if c.attempt_id.contains("repair:1") {
                Answer::Output(
                    RawOutput::TextRecord(BTreeMap::from([(
                        "why".into(),
                        TextValue::Text("Fixed".into()),
                    )])),
                    Charge::Observed { units: 1 },
                )
            } else {
                Answer::Output(output("Keep", "BAD\tTEXT"), Charge::Observed { units: 1 })
            }
        },
        true,
    );
    rt.decide(&p, req("source/id%"), &CancelSignal::new())
        .await
        .unwrap();
    let cancel = CancelSignal::new();
    let (f, mut stream) = rt
        .decide_streaming(&p, req("cached-repair"), &cancel, 4)
        .unwrap();
    let d = f.await.unwrap();
    let t = d.text_result.unwrap();
    assert_eq!(b.dispatched().len(), 2);
    assert_eq!(
        t.steps[0].items[0].generated["why"].origin,
        FieldOrigin::Repaired
    );
    for field in t.steps[0].items[0].generated.values() {
        assert_eq!(
            field.source,
            TextSource::ServedFromCache {
                original_decision_id: "source/id%".into()
            }
        );
    }
    assert!(matches!(
        stream.recv().await,
        Some(GenerationEvent::Complete { .. })
    ));
    assert!(stream.recv().await.is_none());
}
struct ToggleSink(std::sync::atomic::AtomicBool);
impl EvidenceSink for ToggleSink {
    fn accepts(&self, _: &str) -> bool {
        true
    }
    fn deliver<'a>(&'a self, _: &'a RunRecord) -> BoxFuture<'a, Result<String, String>> {
        Box::pin(async {
            if self.0.load(std::sync::atomic::Ordering::SeqCst) {
                Err("failed".into())
            } else {
                Ok("ok".into())
            }
        })
    }
}
struct PendingSink {
    entered: tokio::sync::Notify,
    confirm: tokio::sync::Notify,
}
impl EvidenceSink for PendingSink {
    fn accepts(&self, _: &str) -> bool {
        true
    }
    fn deliver<'a>(&'a self, record: &'a RunRecord) -> BoxFuture<'a, Result<String, String>> {
        Box::pin(async move {
            if record.decision_id == "pending" {
                self.entered.notify_one();
                self.confirm.notified().await;
            }
            Ok("receipt".into())
        })
    }
}
#[tokio::test]
async fn generation_cache_waits_for_delivery_confirmation_and_counts_cost_once() {
    let sink = Arc::new(PendingSink {
        entered: tokio::sync::Notify::new(),
        confirm: tokio::sync::Notify::new(),
    });
    let policy = cache_policy();
    let (rt, p, b, _) = setup_with(Some(&policy), |_| answer(), false, |_| {}, sink.clone());
    let cancel = CancelSignal::new();
    let pending = rt.decide(&p, req("pending"), &cancel);
    tokio::pin!(pending);
    tokio::select! {
        _ = sink.entered.notified() => {}
        result = &mut pending => panic!("delivery completed before confirmation: {result:?}"),
    }
    assert_eq!(b.dispatched().len(), 1);
    // The first output exists, but its delivery has not been confirmed.
    let fresh = rt.decide(&p, req("fresh"), &cancel).await.unwrap();
    assert_eq!(b.dispatched().len(), 2);
    assert_eq!(fresh.record.requests[0].attempts.len(), 1);
    sink.confirm.notify_one();
    let first = pending.await.unwrap();
    for decided in [&first, &fresh] {
        let optimization = decided.record.requests[0].optimization.as_ref().unwrap();
        assert_eq!(optimization.allocated_charge_units, 1);
        assert_eq!(optimization.shared_liability_units, 0);
    }
    let cached = rt.decide(&p, req("cached"), &cancel).await.unwrap();
    assert_eq!(b.dispatched().len(), 2);
    assert!(cached.record.requests[0].attempts.is_empty());
    let optimization = cached.record.requests[0].optimization.as_ref().unwrap();
    assert_eq!(optimization.allocated_charge_units, 0);
    assert_eq!(optimization.shared_liability_units, 0);
    assert!(!optimization.charge_owner);
}
#[tokio::test]
async fn sink_failure_prevents_cache_write_and_template_change_misses() {
    let sink = Arc::new(ToggleSink(std::sync::atomic::AtomicBool::new(true)));
    let policy = cache_policy();
    let (rt, p, b, _) = setup_with(Some(&policy), |_| answer(), false, |_| {}, sink.clone());
    assert!(matches!(
        rt.decide(&p, req("failed"), &CancelSignal::new()).await,
        Err(rustev_runtime::DecideError::EvidenceNotDelivered { .. })
    ));
    sink.0.store(false, std::sync::atomic::Ordering::SeqCst);
    rt.decide(&p, req("fresh"), &CancelSignal::new())
        .await
        .unwrap();
    assert_eq!(b.dispatched().len(), 2);
    let (mut d, mut template, descriptor) = fixture();
    template.instructions.push('!');
    let StepBody::Generate(g) = &mut d.steps[0].body else {
        panic!()
    };
    g.template.digest = template.id().unwrap();
    let changed = rt
        .prepare(
            compile_with_templates(&d, &[descriptor], &[], &[], Some(&policy), &[template])
                .unwrap(),
        )
        .unwrap();
    rt.decide(&changed, req("changed"), &CancelSignal::new())
        .await
        .unwrap();
    assert_eq!(b.dispatched().len(), 3);
}

#[tokio::test]
async fn existing_backends_use_the_default_streaming_seam() {
    let (rt, p, b, _) = setup(None, |_| answer(), false);
    let cancel = CancelSignal::new();
    let (future, mut stream) = rt
        .decide_streaming(&p, req("default-stream"), &cancel, 1)
        .unwrap();
    let d = future.await.unwrap();
    assert_eq!(b.dispatched().len(), 1);
    assert_eq!(d.text_result.unwrap().text_origin, TextOrigin::Generated);
    assert!(matches!(
        stream.recv().await,
        Some(GenerationEvent::Complete { .. })
    ));
    assert!(stream.recv().await.is_none());
}

/// Spec 037 3.1.2 and 3.10.4: a repeated item id and a projection over its
/// limit reach no backend, cost nothing and leave a record that parses again.
#[tokio::test]
async fn a_refused_generation_source_or_projection_dispatches_nothing() {
    for (ids, limit) in [(json!(["a", "a"]), 4096), (json!(["a", "b"]), 8)] {
        let (rt, p, b, _) = setup_with(
            None,
            |_| answer(),
            false,
            |d| {
                d.inputs.push(serde_json::from_value(json!({"name":"ids","type":{"list":{"item":{"text":{"max_bytes":8}},"max_items":4}},"provenance":["system-of-record"],"freshness":"not_required"})).unwrap());
                d.policy.on_unresolved.push(serde_json::from_value(json!({"target":"input:ids","reasons":"any","action":{"escalate":{"reason":"missing"}}})).unwrap());
                d.policy.rules[0].then = serde_json::from_value(json!({"propose":{"action":"recommend","params":[{"name":"selected","value":{"ref":"input:ids"}}]}})).unwrap();
                d.limits.max_semantic_requests = 8;
                d.limits.max_projection_bytes = limit;
                d.limits.on_excess = ExcessPolicy::TruncateVisible;
                let StepBody::Generate(g) = &mut d.steps[0].body else {
                    panic!()
                };
                g.for_each = serde_json::from_value(json!({"over":"proposal:selected","bind":"item","items":"none","max_items":{"literal":4}})).unwrap();
                g.projection = vec!["input:ids".into()];
            },
            Arc::new(Sink),
        );
        let mut r = req("refused");
        let source = ProvenanceClass::SystemOfRecord;
        r.snapshot = snapshot(vec![entry("ids", ids, source, 0)]);
        let d = rt.decide(&p, r, &CancelSignal::new()).await.unwrap();
        assert!(b.dispatched().is_empty());
        assert!(d.record.requests.is_empty());
        assert_eq!(d.record.cost.observed, 0);
        let bytes = d.record.record_canonical().unwrap();
        assert_eq!(RunRecord::parse(&bytes).unwrap(), *d.record);
        let text = d.text_result.unwrap();
        assert_eq!(text.counts.generated, 0);
        assert_eq!(TextResult::parse(&text.canonical().unwrap()).unwrap(), text);
    }
}

#[tokio::test]
async fn stream_wakes_allow_inline_recv_polling() {
    use std::future::Future;
    use std::sync::Mutex;
    use std::task::{Context, Poll, Wake, Waker};

    struct InlineReceiver {
        stream: Mutex<rustev_runtime::GenerationStream>,
        received: Mutex<Vec<Option<GenerationEvent>>>,
    }
    impl Wake for InlineReceiver {
        fn wake(self: Arc<Self>) {
            let mut stream = self.stream.lock().unwrap();
            let mut recv = std::pin::pin!(stream.recv());
            // Reenter the queue synchronously, just as an inline executor would.
            let event = recv.as_mut().poll(&mut Context::from_waker(Waker::noop()));
            let Poll::Ready(event) = event else {
                panic!("wake must make an event or closure observable");
            };
            self.received.lock().unwrap().push(event);
        }
    }

    for trigger in ["field", "finish", "drop"] {
        let (rt, p, _, _) = setup(None, |_| answer(), trigger == "field");
        let cancel = CancelSignal::new();
        let (future, stream) = rt.decide_streaming(&p, req(trigger), &cancel, 8).unwrap();
        let receiver = Arc::new(InlineReceiver {
            stream: Mutex::new(stream),
            received: Mutex::new(vec![]),
        });
        let waker = Waker::from(receiver.clone());
        {
            let mut stream = receiver.stream.lock().unwrap();
            let mut recv = std::pin::pin!(stream.recv());
            assert!(
                recv.as_mut()
                    .poll(&mut Context::from_waker(&waker))
                    .is_pending()
            );
        }
        if trigger == "drop" {
            drop(future);
        } else {
            future.await.unwrap();
        }
        let received = receiver.received.lock().unwrap();
        assert_eq!(received.len(), 1, "{trigger}");
        match trigger {
            "field" => assert!(matches!(received[0], Some(GenerationEvent::Field { .. }))),
            "finish" => assert!(matches!(
                received[0],
                Some(GenerationEvent::Complete { .. })
            )),
            "drop" => assert!(received[0].is_none()),
            _ => unreachable!(),
        }
    }
}

#[tokio::test]
async fn forced_failure_origins_counts_and_judgment_are_unchanged() {
    for reason in [
        TextReason::BackendUnavailable,
        TextReason::RetriesExhausted,
        TextReason::InvalidOutput,
        TextReason::BudgetExhausted,
    ] {
        let policy = execution(
            CostPolicy::Hard {
                max_units: if reason == TextReason::BudgetExhausted {
                    1
                } else {
                    100
                },
            },
            vec![step_exec(
                "item_text",
                2,
                &[FailureClass::Transient],
                Delay::None,
                &[],
                &[],
            )],
        );
        let (rt, p, b, _) = setup_with(
            Some(&policy),
            move |_| match reason {
                TextReason::InvalidOutput => {
                    let RawOutput::TextRecord(mut fields) = output(&"x".repeat(121), "") else {
                        panic!()
                    };
                    fields.remove("tags");
                    Answer::Output(RawOutput::TextRecord(fields), Charge::Observed { units: 1 })
                }
                TextReason::BackendUnavailable => Answer::Fail(
                    AdapterFailure::Permanent,
                    "offline".into(),
                    Charge::Observed { units: 1 },
                ),
                _ => Answer::Fail(
                    AdapterFailure::Transient,
                    "retry".into(),
                    Charge::Observed { units: 1 },
                ),
            },
            false,
            |d| {
                let StepBody::Generate(g) = &mut d.steps[0].body else {
                    panic!()
                };
                g.repair.max_attempts = 0;
            },
            Arc::new(Sink),
        );
        let d = rt
            .decide(&p, req("forced"), &CancelSignal::new())
            .await
            .unwrap();
        let t = d.text_result.unwrap();
        assert_eq!(t.text_origin, TextOrigin::Backstop);
        assert_eq!(t.counts.backstop, 2);
        assert_eq!(t.counts.absent, 1);
        assert_eq!(t.counts.reasons[&reason], 3);
        for (name, f) in &t.steps[0].items[0].generated {
            assert_eq!(
                f.origin,
                if name == "tags" {
                    FieldOrigin::Absent { reason }
                } else {
                    FieldOrigin::Backstop { reason }
                }
            );
        }
        assert_eq!(
            b.dispatched().len(),
            if reason == TextReason::RetriesExhausted {
                2
            } else {
                1
            }
        );
        let (mut plain, template, descriptor) = fixture();
        plain.steps.clear();
        plain.schema = "rustev.definition/1".into();
        let compiled =
            compile_with_templates(&plain, &[descriptor], &[], &[], None, &[template]).unwrap();
        let (mut expected, _) = rustev_core::Evaluation::start(&compiled, &snapshot(vec![]), ts(0))
            .unwrap()
            .finish("forced")
            .unwrap();
        let rustev_contract::run::CoreEvidence::Recorded(e) = &d.record.core else {
            panic!()
        };
        // Plan identity necessarily differs when the generate declaration is removed.
        expected.plan_id = e.judgment.plan_id.clone();
        assert_eq!(
            expected.canonical().unwrap(),
            e.judgment.canonical().unwrap()
        );
    }
}

#[path = "../../rustev-core/tests/common/output_screening.rs"]
mod output_screening;
#[tokio::test]
async fn output_screening_verdicts_and_repair_request_count() {
    for verdict in [0, 1, 2] {
        let (rt, plan, backend, _) = setup_with(
            None,
            move |call| {
                if call.task() == "rustev.screen/1" {
                    if verdict == 2 {
                        Answer::Fail(
                            AdapterFailure::Permanent,
                            "private failure text".into(),
                            Charge::Observed { units: 1 },
                        )
                    } else {
                        Answer::Output(
                            RawOutput::Screen {
                                blocked: verdict == 1,
                                categories: vec![],
                                units: rustev_contract::output::ScreenUnits::NotReported,
                            },
                            Charge::Observed { units: 1 },
                        )
                    }
                } else if call.projection["repair"].is_object() {
                    Answer::Output(
                        RawOutput::TextRecord(BTreeMap::from([(
                            "why".into(),
                            TextValue::Text("Repaired".into()),
                        )])),
                        Charge::Observed { units: 1 },
                    )
                } else {
                    Answer::Output(output("SECRET valid", ""), Charge::Observed { units: 1 })
                }
            },
            false,
            |d| {
                let StepBody::Generate(g) = &mut d.steps[0].body else {
                    panic!()
                };
                g.screen.output = ScreenOutput::Screener {
                    backend: g.backend.clone(),
                };
            },
            Arc::new(Sink),
        );
        let result = rt
            .decide(&plan, req("output-screen"), &CancelSignal::new())
            .await
            .unwrap();
        assert_eq!(backend.dispatched().len(), 4);
        assert_eq!(result.record.requests.len(), 4);
        assert_eq!(
            result
                .record
                .requests
                .iter()
                .filter(|r| r.screen.is_some())
                .count(),
            2
        );
        let text = result.text_result.unwrap();
        let expected = match verdict {
            0 => FieldOrigin::Generated,
            1 => FieldOrigin::Backstop {
                reason: TextReason::ScreenBlocked,
            },
            _ => FieldOrigin::Backstop {
                reason: TextReason::ScreenUnavailable,
            },
        };
        assert_eq!(
            text.steps[0].items[0].generated["headline"].origin,
            expected
        );
        assert_eq!(
            text.steps[0].items[0].generated["why"].origin,
            if verdict == 0 {
                FieldOrigin::Repaired
            } else {
                expected
            }
        );
        let bytes = result.record.record_canonical().unwrap();
        assert!(!String::from_utf8_lossy(&bytes).contains("SECRET"));
        assert!(!String::from_utf8_lossy(&bytes).contains("private failure"));
        assert_eq!(RunRecord::parse(&bytes).unwrap(), *result.record);
    }
}

fn decision_policy(volatile: &[&str]) -> ExecutionPolicy {
    let mut p = execution(CostPolicy::Hard { max_units: 100 }, vec![]);
    p.optimization = Some(serde_json::from_value(json!({"key_schema_version":1,"cache_namespace_version":1,
        "admission":"refuse","expiry":"injected_runtime_time","decision_cache":{"tiers":["memory"],
        "max_entry_bytes":65536,"max_entries":8,"ttl_ms":60000,"volatile":volatile,"key_dimensions":[],
        "on_refresh_failure":"unresolved"}})).unwrap());
    p
}

/// A first record with an invalid `why` and no `tags`, then the repair
/// round's answer: `tags` takes its backstop.
fn repaired(c: &Call) -> Answer {
    if c.attempt_id.contains("repair:1") {
        Answer::Output(
            RawOutput::TextRecord(BTreeMap::from([(
                "why".into(),
                TextValue::Text("Fixed".into()),
            )])),
            Charge::Observed { units: 1 },
        )
    } else {
        let mut first = output("Keep", "BAD\tTEXT");
        if let RawOutput::TextRecord(fields) = &mut first {
            fields.remove("tags");
        }
        Answer::Output(first, Charge::Observed { units: 1 })
    }
}

/// Output screening passes; anything else is answered by `f`.
fn screened(f: fn(&Call) -> Answer) -> impl Fn(&Call) -> Answer + Send + Sync + 'static {
    move |c| {
        if c.task() == "rustev.screen/1" {
            Answer::Output(
                RawOutput::Screen {
                    blocked: false,
                    categories: vec![],
                    units: rustev_contract::output::ScreenUnits::NotReported,
                },
                Charge::Observed { units: 1 },
            )
        } else {
            f(c)
        }
    }
}

fn screen_output(d: &mut Definition) {
    let StepBody::Generate(g) = &mut d.steps[0].body else {
        panic!("a generate step");
    };
    g.screen.output = ScreenOutput::Screener {
        backend: g.backend.clone(),
    };
}

/// Every slot's source made `fresh`: what independent execution records.
fn as_fresh(d: &rustev_runtime::Decided) -> rustev_contract::run::CoreEvidence {
    let mut core = d.record.core.clone();
    if let rustev_contract::run::CoreEvidence::Recorded(e) = &mut core {
        for step in e.generation.iter_mut().flatten() {
            for item in &mut step.items {
                for f in item.generated.values_mut() {
                    f.source = TextSource::Fresh;
                }
            }
        }
    }
    core
}

/// Spec 044, 3.6.3 and 3.6.6, with spec 037, 3.14 (increment 5, part e): a
/// generate step outside the refresh closure is served from the entry, its
/// repair round and output screening too, with no dispatch. Each field
/// keeps its original origin and lineage. A model field is
/// `served_from_cache` naming the original decision; a backstop is rendered
/// again by the core, so it stays a deterministic backstop and names no
/// attempt. Apart from that source, the judgment, evidence and text equal
/// independent execution given the same outputs.
#[tokio::test]
async fn a_decision_entry_serves_generated_text_with_its_original_origin() {
    let policy = decision_policy(&[]);
    let set = || {
        let edit = |d: &mut Definition| {
            screen_output(d);
            let StepBody::Generate(g) = &mut d.steps[0].body else {
                panic!("a generate step");
            };
            let tags = BackstopField::List(vec!["quiet".into()]);
            g.backstop.fields.insert("tags".into(), tags);
        };
        setup_with(
            Some(&policy),
            screened(repaired),
            false,
            edit,
            Arc::new(Sink),
        )
    };
    let (rt, p, b, _) = set();
    let cancel = CancelSignal::new();
    let first = rt.decide(&p, req("source/id%"), &cancel).await.unwrap();
    let served = rt.decide(&p, req("served"), &cancel).await.unwrap();
    assert_eq!(b.dispatched().len(), 4);
    let dc = served.record.decision_cache.as_ref().unwrap();
    assert_eq!(
        dc.outcome,
        rustev_contract::optimization::DecisionCacheOutcome::Hit
    );
    assert_eq!(dc.reused, vec![0, 1, 2, 3]);
    assert_eq!(served.record.cost.observed, 0);
    let (rt2, p2, _, _) = set();
    let alone = rt2
        .decide(&p2, req("served"), &CancelSignal::new())
        .await
        .unwrap();
    assert_eq!(served.completion, alone.completion);
    assert_eq!(as_fresh(&served), alone.record.core);
    let original = first.text_result.unwrap();
    let text = served.text_result.unwrap();
    let independent = alone.text_result.unwrap();
    let item = &text.steps[0].items[0].generated;
    assert_eq!(item["why"].origin, FieldOrigin::Repaired);
    assert!(matches!(item["tags"].origin, FieldOrigin::Backstop { .. }));
    for (name, f) in item {
        let o = &original.steps[0].items[0].generated[name];
        assert_eq!(
            f.source,
            if name == "tags" {
                TextSource::Fresh
            } else {
                TextSource::ServedFromCache {
                    original_decision_id: "source/id%".into(),
                }
            }
        );
        assert_eq!(f.lineage, o.lineage);
        let i = &independent.steps[0].items[0].generated[name];
        assert_eq!((&f.origin, &f.value), (&i.origin, &i.value));
    }
}

/// Spec 044, 3.6.2: a generate step that projects a volatile input is in
/// the refresh closure, so a served decision dispatches it again, with its
/// output screening request, and its text is fresh.
#[tokio::test]
async fn a_generate_step_reading_a_volatile_input_is_refreshed() {
    let policy = decision_policy(&["preferences"]);
    let edit = |d: &mut Definition| {
        d.inputs.push(InputDecl {
            name: "preferences".into(),
            ty: TypeDecl::Text { max_bytes: 64 },
            provenance: vec![ProvenanceClass::SystemOfRecord],
            freshness: Freshness::MaxAgeMs(60_000),
            evidence: None,
            on_disagreement: None,
        });
        let StepBody::Generate(g) = &mut d.steps[0].body else {
            panic!("a generate step");
        };
        g.projection = vec!["input:preferences".into()];
        screen_output(d);
    };
    let (rt, p, b, _) = setup_with(
        Some(&policy),
        screened(|_| answer()),
        false,
        edit,
        Arc::new(Sink),
    );
    let at = |id: &str, preferences: &str| {
        let mut r = req(id);
        r.snapshot = snapshot(vec![entry(
            "preferences",
            json!(preferences),
            ProvenanceClass::SystemOfRecord,
            0,
        )]);
        r
    };
    rt.decide(&p, at("first", "quiet"), &CancelSignal::new())
        .await
        .unwrap();
    let before = b.dispatched().len();
    let served = rt
        .decide(&p, at("served", "busy"), &CancelSignal::new())
        .await
        .unwrap();
    assert_eq!(b.dispatched().len(), 2 * before);
    let dc = served.record.decision_cache.as_ref().unwrap();
    assert_eq!(
        dc.outcome,
        rustev_contract::optimization::DecisionCacheOutcome::Refreshed
    );
    assert!(dc.reused.is_empty());
    assert_eq!(dc.refreshed.len(), served.record.requests.len());
    let text = served.text_result.unwrap();
    for f in text.steps[0].items[0].generated.values() {
        assert_eq!(f.source, TextSource::Fresh);
    }
}

/// Every event of one streamed decision, with its text result.
async fn streamed(s: &Setup, id: &str) -> (Vec<GenerationEvent>, TextResult) {
    let cancel = CancelSignal::new();
    let (future, mut stream) = s.0.decide_streaming(&s.1, req(id), &cancel, 8).unwrap();
    let text = future.await.unwrap().text_result.unwrap();
    let mut events = vec![];
    while let Some(event) = stream.recv().await {
        events.push(event);
    }
    (events, text)
}

/// Spec 037 3.12.2: the stage ends `floor(deadline_share * deadline_ms)` after
/// it starts, here 800 ms, before the 1500 ms item deadline. A decision that
/// waited for its turn has the same share, counted from its own stage start.
#[tokio::test]
async fn the_stage_deadline_is_its_share_from_the_stage_start() {
    let (rt, p, b, clock) = start_runtime(
        fixture(),
        None,
        |_| Answer::Gate,
        false,
        Arc::new(Sink),
        config(1, 4, 4),
        1,
    );
    let start = |id| {
        let (rt, p) = (rt.clone(), p.clone());
        tokio::spawn(async move { rt.decide(&p, req(id), &CancelSignal::new()).await })
    };
    let first = start("first");
    until(|| b.gated().len() == 1).await;
    let second = start("second");
    settle().await;
    clock.advance(500);
    b.release(&b.gated()[0], answer());
    done(first).await.unwrap();
    until(|| b.dispatched().len() == 2).await;
    clock.advance(799);
    settle().await;
    assert!(!second.is_finished());
    clock.advance(1);
    let text = done(second).await.unwrap().text_result.unwrap();
    assert_eq!(text.counts.reasons[&TextReason::Deadline], 3);
}

/// Spec 037 3.13.2: the host is told once, before `complete`, that a value it
/// already received was blocked by output screening.
#[tokio::test]
async fn a_streamed_value_blocked_by_screening_is_superseded_once() {
    let set = setup_with(
        None,
        |c| {
            if c.task() == "rustev.screen/1" {
                Answer::Output(
                    RawOutput::Screen {
                        blocked: c.projection.to_string().contains("Provisional"),
                        categories: vec![],
                        units: rustev_contract::output::ScreenUnits::NotReported,
                    },
                    Charge::Observed { units: 1 },
                )
            } else {
                Answer::Output(output("Provisional", "Fine"), Charge::Observed { units: 1 })
            }
        },
        true,
        screen_output,
        Arc::new(Sink),
    );
    let (events, text) = streamed(&set, "blocked-stream").await;
    let origin = FieldOrigin::Backstop {
        reason: TextReason::ScreenBlocked,
    };
    assert_eq!(text.steps[0].items[0].generated["headline"].origin, origin);
    assert_eq!(events.len(), 4, "{events:?}");
    for (event, name) in events.iter().zip(["headline", "tags"]) {
        assert!(matches!(event, GenerationEvent::Field { field, .. } if field == name));
    }
    assert!(
        matches!(&events[2], GenerationEvent::Superseded { field, origin: o, .. }
            if field == "headline" && *o == origin)
    );
    assert!(matches!(events[3], GenerationEvent::Complete { .. }));
}

/// Spec 037 3.13.1: fields are sent only for a backend that declares
/// `streaming: true`, whatever the adapter reports.
#[tokio::test]
async fn an_undeclared_streaming_backend_sends_no_fields() {
    let (d, p, mut b) = fixture();
    let OutputKind::TextRecord { streaming, .. } = &mut b.operations[0].output else {
        panic!()
    };
    *streaming = false;
    let set = start_runtime(
        (d, p, b),
        None,
        |_| answer(),
        true,
        Arc::new(Sink),
        config(4, 4, 4),
        1,
    );
    let (events, text) = streamed(&set, "not-streaming").await;
    assert_eq!(text.text_origin, TextOrigin::Generated);
    assert_eq!(
        events,
        vec![GenerationEvent::Complete {
            text_origin: TextOrigin::Generated
        }]
    );
}

/// Spec 037 3.13.3: a retried request sends each field at most once, so the
/// events stay within the bound.
#[tokio::test]
async fn a_retried_request_streams_each_field_once() {
    let policy = execution(
        CostPolicy::Hard { max_units: 10 },
        vec![step_exec(
            "item_text",
            2,
            &[FailureClass::Transient],
            Delay::None,
            &[],
            &[],
        )],
    );
    let set = setup(
        Some(&policy),
        |c| {
            if c.n == 1 {
                let charge = Charge::Observed { units: 1 };
                Answer::Fail(AdapterFailure::Transient, "again".into(), charge)
            } else {
                answer()
            }
        },
        true,
    );
    let (events, text) = streamed(&set, "retry-stream").await;
    assert_eq!(set.2.dispatched().len(), 2);
    assert_eq!(text.text_origin, TextOrigin::Generated);
    let sent: Vec<_> = events
        .iter()
        .filter_map(|e| match e {
            GenerationEvent::Field { field, .. } => Some(field.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(sent, ["headline", "tags"]);
}

/// Spec 037 3.13.3: the stream buffer is 1 to 4096 fields.
#[tokio::test]
async fn the_stream_buffer_is_bounded() {
    let (rt, p, _, _) = setup(None, |_| answer(), true);
    let cancel = CancelSignal::new();
    for (buffer, accepted) in [(0, false), (1, true), (4096, true), (4097, false)] {
        let got = rt.decide_streaming(&p, req("buffer"), &cancel, buffer);
        assert_eq!(got.is_ok(), accepted, "{buffer}");
    }
}

/// Spec 037 3.12.3: at most `concurrency` items of a step are in progress, and
/// the next one starts in list order when one ends.
#[tokio::test]
async fn items_start_in_list_order_within_the_step_concurrency() {
    for concurrency in [1, 2] {
        let (mut d, p, b) = fixture();
        for (name, item) in [
            (
                "candidates",
                json!({"record":{"fields":[{"name":"id","type":{"text":{"max_bytes":8}}}]}}),
            ),
            ("ids", json!({"text":{"max_bytes":8}})),
        ] {
            d.inputs.push(serde_json::from_value(json!({"name":name,"type":{"list":{"item":item,"max_items":4}},"provenance":["system-of-record"],"freshness":"not_required"})).unwrap());
            d.policy.on_unresolved.push(serde_json::from_value(json!({"target":format!("input:{name}"),"reasons":"any","action":{"escalate":{"reason":"missing"}}})).unwrap());
        }
        d.policy.rules[0].then = serde_json::from_value(json!({"propose":{"action":"recommend","params":[{"name":"selected","value":{"ref":"input:ids"}}]}})).unwrap();
        d.limits.max_semantic_requests = 8;
        let StepBody::Generate(g) = &mut d.steps[0].body else {
            panic!()
        };
        g.for_each = serde_json::from_value(json!({"over":"proposal:selected","bind":"item","items":{"list":{"list":"input:candidates","id_field":"id"}},"max_items":{"literal":4}})).unwrap();
        g.limits.concurrency = concurrency;
        let (rt, p, b, _) = start_runtime(
            (d, p, b),
            None,
            |_| Answer::Gate,
            false,
            Arc::new(Sink),
            config(4, 4, 4),
            4,
        );
        let source = ProvenanceClass::SystemOfRecord;
        let mut r = req("items");
        r.snapshot = snapshot(vec![
            entry(
                "candidates",
                json!([{"id":"a"},{"id":"b"},{"id":"c"}]),
                source,
                0,
            ),
            entry("ids", json!(["c", "a", "b"]), source, 0),
        ]);
        let h = tokio::spawn(async move { rt.decide(&p, r, &CancelSignal::new()).await });
        let order = ["c", "a", "b"].map(|id| format!("items/item_text/{id}/1"));
        for ended in 0..3 {
            settle().await;
            let started = (ended + concurrency as usize).min(3);
            assert_eq!(b.dispatched(), order[..started], "{concurrency}/{ended}");
            assert!(b.release(&order[ended], answer()));
        }
        let text = done(h).await.unwrap().text_result.unwrap();
        let ids: Vec<_> = text.steps[0].items.iter().map(|i| i.id.concat()).collect();
        assert_eq!(ids, ["c", "a", "b"]);
        assert_eq!(text.text_origin, TextOrigin::Generated);
    }
}

/// Spec 026, 3.3: the host is asked about every external attempt. The
/// generation stage asks nobody, so a plan with a generation step is refused
/// before admission by every live entry point, with a screener or without,
/// and also beside a semantic step. The plan still decides.
#[tokio::test]
async fn a_live_re_execution_refuses_a_generation_step_before_admission() {
    let screened = |d: &mut Definition| {
        let StepBody::Generate(g) = &mut d.steps[0].body else {
            panic!()
        };
        g.screen.output = ScreenOutput::Screener {
            backend: g.backend.clone(),
        };
    };
    let reply = |c: &Call| match c.task() {
        "rustev.screen/1" => Answer::Output(
            RawOutput::Screen {
                blocked: false,
                categories: vec![],
                units: rustev_contract::output::ScreenUnits::NotReported,
            },
            Charge::Observed { units: 1 },
        ),
        "support.frustration" => ok("support.frustration", 1),
        _ => answer(),
    };
    let policy = execution(CostPolicy::Hard { max_units: 10 }, vec![]);
    let mixed = {
        let (mut d, p, mut b) = fixture();
        let whole = common::support_routing();
        d.inputs = whole.inputs.clone();
        let semantic = whole.steps.iter().find(|s| s.id == "frustration");
        d.steps.insert(0, semantic.unwrap().clone());
        d.limits.max_semantic_requests = 8;
        b.operations.extend(common::linear_head().operations);
        start_runtime(
            (d, p, b),
            None,
            reply,
            false,
            Arc::new(Sink),
            config(4, 4, 4),
            1,
        )
    };
    let mut support = req("live-1");
    support.snapshot = support_snapshot("pro", &[2, 5], 0);
    support.evaluation_time = ts(NOW);
    for (name, (rt, plan, backend, _), request) in [
        ("plain", setup(None, reply, false), req("live-1")),
        ("policy", setup(Some(&policy), reply, false), req("live-1")),
        (
            "screened",
            setup_with(None, reply, false, screened, Arc::new(Sink)),
            req("live-1"),
        ),
        ("mixed", mixed, support),
    ] {
        for refusal in live_refusals(&rt, &plan, request.clone()).await {
            assert!(refused_step(&refusal, "item_text"), "{name}: {refusal:?}");
        }
        assert!(backend.dispatched().is_empty(), "{name}");
        let g = rt.gauges();
        assert_eq!((g.in_flight, g.queued, g.abandoned), (0, 0, 0), "{name}");
        // The decision id was not taken, and `decide` runs the plan.
        rt.decide(&plan, request, &CancelSignal::new())
            .await
            .unwrap();
        assert!(!backend.dispatched().is_empty(), "{name}");
    }
}
