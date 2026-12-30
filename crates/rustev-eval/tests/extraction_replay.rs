//! A run whose extraction a fallback target answered reproduces offline: the
//! retained record is judged by that target's own capability (spec 038, 3.6.2
//! and 3.10.3), as the run judged it.
mod common;
#[allow(dead_code)]
#[path = "../../rustev-runtime/src/testdata/scripted.rs"]
mod scripted;

use common::*;
use rustev_contract::Document;
use rustev_contract::definition::{BindingChoice, StepBody};
use rustev_contract::descriptor::OutputKind;
use rustev_contract::execution::{
    AttemptTimeout, CostPolicy, ExecutionPolicy, FailureClass, FallbackPolicy, RetryPolicy,
    StepExecution,
};
use rustev_contract::output::RawOutput;
use rustev_contract::plan::{Plan, PlanStepDetail};
use rustev_contract::run::{Charge, CoreEvidence, RequestResult};
use rustev_core::seams::{AdapterFailure, BoxFuture, CancelSignal, DecisionBackend, EvidenceSink};
use rustev_runtime::{ManualClock, Runtime, RuntimeConfig, SinkPolicy};
use scripted::{Answer, Handle, Scripted};
use serde_json::json;
use std::sync::Arc;

struct Sink;
impl EvidenceSink for Sink {
    fn accepts(&self, _: &str) -> bool {
        true
    }
    fn deliver<'a>(
        &'a self,
        _: &'a rustev_contract::run::RunRecord,
    ) -> BoxFuture<'a, Result<String, String>> {
        Box::pin(async { Ok("synthetic".into()) })
    }
}

#[tokio::test]
async fn a_fallback_targets_extraction_reproduces_under_its_own_capability() {
    let golden: Plan = serde_json::from_str(include_str!(
        "../../rustev-core/tests/golden/acceptance.plan.json"
    ))
    .unwrap();
    let PlanStepDetail::Extract(bound) = &golden.steps[0].detail else {
        panic!()
    };
    let rules = serde_json::from_value(json!({"schema": "rustev.extract-rules/1",
        "name": "filters-fallback", "version": "1",
        "sources": [{"name": "text", "ref": "input:message"}],
        "fields": [{"field": "party_size", "rules": [{"name": "party", "when": "always",
            "then": {"integer_after": {"source": "text", "terms": ["party"],
                "max_digits": 2}}}]}]}))
    .unwrap();
    let mut definition = golden.definition.clone();
    let StepBody::Extract(e) = &mut definition.steps[0].body else {
        panic!()
    };
    e.backend.binding = BindingChoice::Backend("a-primary".into());
    let policy = ExecutionPolicy {
        schema: rustev_contract::schema::EXECUTION.into(),
        max_attempts_per_decision: 8,
        cost: CostPolicy::Unlimited,
        optimization: None,
        steps: vec![StepExecution {
            step: "request_filters".into(),
            attempt_timeout: AttemptTimeout::None,
            retry: RetryPolicy::none(),
            fallback: FallbackPolicy {
                on: vec![FailureClass::Permanent],
                backends: vec!["z-target".into()],
            },
        }],
    };
    for (primary_lp, target_lp) in [(false, true), (true, false)] {
        let with = |id: &str, lp: bool| {
            let mut b = support_rules().descriptor().clone();
            b.backend_id = id.into();
            let mut o = b.operations[0].clone();
            o.operation = rustev_contract::definition::Operation::Extract;
            o.max_options = 32;
            o.output = bound.output.clone();
            let OutputKind::TypedRecord {
                option_logprobs, ..
            } = &mut o.output
            else {
                panic!()
            };
            *option_logprobs = lp;
            b.operations = vec![o];
            b
        };
        let descriptors = vec![with("a-primary", primary_lp), with("z-target", target_lp)];
        let logprobs = if target_lp {
            json!([{"field": "insufficient", "item": "none",
                "values": {"false": 2.0, "true": 0.0}}])
        } else {
            json!([])
        };
        let record: RawOutput = serde_json::from_value(json!({"typed_record": {
            "fields": {"window": {"start": "2027-01-01", "end": "2027-01-03"},
                "party_size": 4, "features": ["pool"], "area_name": "text",
                "insufficient": false},
            "logprobs": logprobs, "provider_reported": {}}}))
        .unwrap();
        let down = Scripted::new(descriptors[0].clone(), |_| {
            Answer::Fail(
                AdapterFailure::Permanent,
                "down".into(),
                Charge::Observed { units: 1 },
            )
        });
        let answers = Scripted::new(descriptors[1].clone(), move |_| {
            Answer::Output(record.clone(), Charge::Observed { units: 1 })
        });
        let runtime = Runtime::builder(
            Arc::new(ManualClock::new()),
            Arc::new(Sink),
            RuntimeConfig {
                max_in_flight: 1,
                max_queued: 0,
                max_parallel_requests: 1,
                sink: SinkPolicy::FailDecision { timeout_ms: 1_000 },
            },
        )
        .backend(Arc::new(Handle(down)), 1)
        .backend(Arc::new(Handle(answers)), 1)
        .build()
        .unwrap();
        let compiled = rustev_core::compile::compile_with_extraction_documents(
            &definition,
            &descriptors,
            &[],
            &[],
            Some(&policy),
            std::slice::from_ref(&bound.template),
            std::slice::from_ref(&rules),
        )
        .unwrap();
        let snapshot = rustev_contract::snapshot::Snapshot::parse(
            &serde_json::to_vec(&json!({"schema": "rustev.snapshot/1", "entries": [
                {"field": "message", "value": "party 4", "source": "test",
                    "as_of_ms": NOW, "provenance": "system-of-record"}]}))
            .unwrap(),
        )
        .unwrap();
        let captured = runtime
            .decide_with_capture(
                &runtime.prepare(compiled.clone()).unwrap(),
                decision("extraction-replay", snapshot.clone()),
                &CancelSignal::new(),
                &capture_config(scope()),
            )
            .await
            .unwrap();
        let retained = retained(
            Fixture {
                compiled,
                descriptors,
                calibrations: vec![],
            },
            snapshot,
            captured,
        );
        assert_eq!(
            retained.run.requests[0].result,
            RequestResult::Output { target: 1 }
        );
        let CoreEvidence::Recorded(original) = &retained.run.core else {
            panic!()
        };
        let out = reproduced(replay(&embedded(&retained)));
        assert_eq!(
            out.judgment().record_canonical().unwrap(),
            original.judgment.record_canonical().unwrap()
        );
    }
}
