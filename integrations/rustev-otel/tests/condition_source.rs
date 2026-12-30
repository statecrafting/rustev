//! Spec 028, 3.3.2, with 070, 3.4.4: a number a rule chose by an input takes
//! the class of that input. SYNTHETIC only.

mod common;

use std::collections::BTreeMap;

use common::*;
use rustev_contract::definition::{Definition, ProvenanceClass};
use rustev_contract::descriptor::BackendDescriptor;
use rustev_contract::plan::{Plan, PlanStepDetail};
use rustev_contract::redaction::{Action, FieldClass, RedactionPolicy};
use rustev_contract::run::{CoreEvidence, RunRecord};
use rustev_contract::snapshot::{Entry, Snapshot};
use rustev_contract::time::Timestamp;
use rustev_contract::{Document, schema, trace_fields};
use rustev_core::Evaluation;
use rustev_core::compile::compile_with_extraction_documents;
use rustev_otel::Bindings;
use serde_json::json;

const CONFORMANCE: &str = "../../tools/rustev-conformance";

fn read(path: &str) -> Vec<u8> {
    let mut b = std::fs::read(here(&format!("{CONFORMANCE}/{path}"))).unwrap();
    while b.last() == Some(&b'\n') {
        b.pop();
    }
    b
}

/// The plan and record of a decision whose `party_size` a rule took from
/// `tier`, an input of class `provenance` that the step does not project.
fn decided(provenance: ProvenanceClass) -> (Plan, RunRecord) {
    let plan = Plan::parse(&read("fixtures/capture/capture-rules-first.plan.json")).unwrap();
    let PlanStepDetail::Extract(b) = &plan.steps[0].detail else {
        panic!("an extract step")
    };
    let mut d = serde_json::to_value(&plan.definition).unwrap();
    let mut tier = d["inputs"][0].clone();
    tier["name"] = json!("tier");
    tier["provenance"] = json!([provenance]);
    tier["freshness"] = json!("not_required");
    d["inputs"].as_array_mut().unwrap().push(tier);
    let extract = &mut d["steps"][0]["body"]["extract"];
    extract["fallback"] = json!({"rules_program": "tiers@1", "fill": "rules_first",
        "required": ["party_size"]});
    let accept = &mut d["steps"][1];
    accept["body"]["accept_model_derived"]["field"] = json!("step:request_filters/party_size");
    accept["body"]["accept_model_derived"]["validate"] = json!("none");
    let id = accept["id"].as_str().unwrap().to_string();
    d["policy"]["rules"][0]["then"]["propose"]["params"] =
        json!([{"name": "party", "value": {"ref": format!("step:{id}")}}]);
    d["policy"]["on_unresolved"] = json!([{"target": format!("step:{id}"), "reasons": "any",
        "action": {"escalate": {"reason": "unresolved"}}}]);
    let d: Definition = serde_json::from_value(d).unwrap();
    let program = serde_json::from_value(json!({"schema": "rustev.extract-rules/2",
        "name": "tiers", "version": "1",
        "sources": [{"name": "tier", "ref": "input:tier"}],
        "fields": [{"field": "party_size", "rules": [{"name": "gold",
            "when": {"equals": {"source": "tier", "value": "gold"}},
            "then": {"literal": 7}}]}]}))
    .unwrap();
    let backend = BackendDescriptor::parse(&read(
        "fixtures/capture/capture-rules-first.descriptor.json",
    ))
    .unwrap();
    let c = compile_with_extraction_documents(
        &d,
        &[backend],
        &[],
        &[],
        None,
        std::slice::from_ref(&b.template),
        &[program],
    )
    .unwrap();
    let now = Timestamp::from_ms(1_790_164_800_000).unwrap();
    let entry = |field: &str, value: &str, provenance| Entry {
        field: field.into(),
        value: json!(value),
        provenance,
        as_of_ms: now,
        source: "synthetic".into(),
        grade: None,
        producer: None,
    };
    let snapshot = Snapshot {
        schema: schema::SNAPSHOT.into(),
        entries: vec![
            entry("message", "SYNTHETIC", ProvenanceClass::SystemOfRecord),
            entry("tier", "gold", provenance),
        ],
    };
    let e = Evaluation::start(&c, &snapshot, now).unwrap();
    assert!(e.pending().is_empty());
    let (_, evidence) = e.finish("tiers").unwrap();
    let mut rec = RunRecord::parse(&read(
        "expected/runtime/runtime.rules-first-skipped/embedded.record.json",
    ))
    .unwrap();
    rec.core = CoreEvidence::Recorded(evidence.into());
    (c.plan, rec)
}

/// Whether the parameter is exported under a policy that allows every class
/// a policy can allow as a whole.
fn shown(provenance: ProvenanceClass, with_plan: bool) -> bool {
    let (plan, rec) = decided(provenance);
    let mut policy = RedactionPolicy::default();
    for c in FieldClass::ALL.into_iter().filter(|c| !c.is_deny()) {
        policy.classes.insert(c, Action::Allow);
    }
    let p = project_golden(
        &rec,
        with_plan.then_some(&plan),
        &BTreeMap::new(),
        &Bindings::default(),
        policy,
    );
    let name = format!("{}party", trace_fields::PARAM_PREFIX);
    p.lines[0].attributes.contains_key(&name)
}

#[test]
fn a_number_chosen_by_an_input_takes_the_class_of_that_input() {
    use ProvenanceClass as P;
    for with_plan in [true, false] {
        assert!(shown(P::SystemOfRecord, with_plan));
        for p in [P::UserSupplied, P::ThirdParty, P::AttributedClaim] {
            assert!(!shown(p, with_plan), "{p:?} {with_plan}");
        }
    }
}
