//! Spec 070, 3.4.4: what an exact-value condition reads enters the lineage of
//! the field, whether or not it held, and of everything read from the field;
//! the input need not be projected (3.4.2).
mod common;
use rustev_contract::{
    definition::{Definition, Operation, ProvenanceClass as P},
    descriptor::{BackendDescriptor, OutputKind, TextStructure},
    evidence::EvidenceRecord,
    extraction_documents::ExtractRules,
    extraction_results::ExtractionOrigin,
    judgment::{Derivation, Outcome},
    output::RawOutput,
    plan::{Plan, PlanStepDetail},
};
use rustev_core::{Compiled, Evaluation, Supplied, compile::compile_with_extraction_documents};
use serde_json::{Value, json};
use std::collections::BTreeMap;

fn backend() -> BackendDescriptor {
    let mut b = common::linear_head();
    b.operations = vec![common::support(
        Operation::Extract,
        OutputKind::TypedRecord {
            structure: TextStructure::JsonSchema,
            max_output_bytes: 65536,
            max_options: 32,
            option_logprobs: true,
        },
        32,
    )];
    b
}

fn accept(id: &str, field: &str) -> Value {
    json!({"id":id,"body":{"accept_model_derived":{
        "field":format!("step:request_filters{field}"),"min_mass":"none",
        "on_fail":{"drop_field":{"notice":"dropped"}},"validate":"none"}}})
}

/// `party_size` is 2 for a known tier of `gold`; `otherwise` adds a rule for
/// every other. `area_name` is read from the message alone. The proposal has
/// the one parameter `read`.
fn compiled(fill: &str, otherwise: bool, read: &str) -> Compiled {
    let mut plan: Plan = serde_json::from_str(include_str!("golden/acceptance.plan.json")).unwrap();
    let PlanStepDetail::Extract(b) = &plan.steps[0].detail else {
        panic!()
    };
    let template = b.template.clone();
    let mut known = plan.definition.inputs[0].clone();
    known.name = "tier".into();
    plan.definition.inputs.push(known);
    let mut d = serde_json::to_value(&plan.definition).unwrap();
    d["steps"][0]["body"]["extract"]["fallback"] = match fill {
        // Every required field filled, so no request is made.
        "skipped" => json!({"rules_program":"booking@1","fill":"rules_first",
            "required":["party_size"]}),
        fill => json!({"rules_program":"booking@1","fill":fill}),
    };
    d["steps"] = json!([
        d["steps"][0],
        accept("party_ok", "/party_size"),
        accept("area_ok", "/area_name"),
        {"id":"party_big","body":{"exact":{"op":"compare","version":1,"args":{"predicate":
            {"cmp":{"left":{"ref":"step:party_ok"},"op":"gt","right":{"lit":{"integer":1}}}}}}}},
    ]);
    // A mass is read from the extract step itself, every other value through
    // an accept step.
    if read == "step:request_filters" {
        let mut mass = d["policy"]["rules"][0].clone();
        mass["id"] = json!("mass");
        mass["when"] = json!({"mass_at_least":{
            "step":"request_filters/insufficient","option":"true","threshold":"0.5",
            "uncalibrated_threshold":{"declared":{"reason":"synthetic"}}}});
        d["policy"]["rules"].as_array_mut().unwrap().insert(0, mass);
    } else {
        d["policy"]["rules"][0]["then"]["propose"]["params"] =
            json!([{"name":"read","value":{"ref":read}}]);
    }
    d["policy"]["on_unresolved"] = json!([{"target":read,"reasons":"any",
        "action":{"escalate":{"reason":"unresolved"}}}]);
    let d: Definition = serde_json::from_value(d).unwrap();
    let mut party = vec![json!({"name":"gold",
        "when":{"equals":{"source":"tier","value":"gold"}},"then":{"literal":2}})];
    if otherwise {
        party.push(json!({"name":"other","when":"always","then":{"literal":1}}));
    }
    let program: ExtractRules =
        serde_json::from_value(json!({"schema":"rustev.extract-rules/2","name":"booking",
        "version":"1",
        "sources":[{"name":"text","ref":"input:message"},{"name":"tier","ref":"input:tier"}],
        "fields":[{"field":"party_size","rules":party},
            {"field":"area_name","rules":[{"name":"area","when":"always",
                "then":{"token_after":{"source":"text","terms":["area"],
                    "charset":["upper","lower"],"min_len":2,"max_len":32}}}]}]}))
        .unwrap();
    compile_with_extraction_documents(&d, &[backend()], &[], &[], None, &[template], &[program])
        .unwrap()
}

/// The record of a decision for `tier`, where the model gives `model`.
fn decide(c: &Compiled, tier: &str, model: Value) -> EvidenceRecord {
    let entry = |name, v: &str| common::entry(name, json!(v), P::SystemOfRecord, common::NOW);
    let snapshot = common::snapshot(vec![entry("message", "area Soho"), entry("tier", tier)]);
    let mut e = Evaluation::start(c, &snapshot, common::ts(common::NOW)).unwrap();
    if let Some(p) = e.pending().first().cloned() {
        let output = RawOutput::TypedRecord {
            fields: serde_json::from_value(model).unwrap(),
            logprobs: vec![],
            provider_reported: BTreeMap::new(),
        };
        e.supply(&p.step, &p.instance, Supplied::Output(output))
            .unwrap();
    }
    e.finish("lineage").unwrap().1
}

fn origin(ev: &EvidenceRecord) -> ExtractionOrigin {
    let fields = &ev.extraction.as_ref().unwrap()[0].fields;
    let f = fields.iter().find(|f| f.name == "party_size").unwrap();
    f.origin.clone()
}

const FILLS: [&str; 2] = ["absent_fields", "rules_first"];

#[test]
fn a_condition_source_enters_what_is_read_from_the_field() {
    for fill in [FILLS[0], FILLS[1], "skipped"] {
        for read in ["step:party_ok", "step:party_big"] {
            let c = compiled(fill, true, read);
            // The condition held, or a later rule gave the value.
            for tier in ["gold", "other"] {
                let ev = decide(&c, tier, json!({}));
                let at = format!("{fill} {read} {tier}");
                assert_eq!(origin(&ev), ExtractionOrigin::Fallback, "{at}");
                assert!(
                    matches!(ev.judgment.outcome, Outcome::Propose { .. }),
                    "{at}"
                );
                assert_eq!(ev.judgment.derivation, Derivation::ExactDerived, "{at}");
                let l = &ev.judgment.lineage;
                assert_eq!(l.inputs, ["message", "tier"], "{at}");
                assert!(l.steps.contains(&"request_filters".into()), "{at}");
            }
        }
    }
}

#[test]
fn a_sibling_field_does_not_take_the_condition_source() {
    for fill in FILLS {
        let c = compiled(fill, true, "step:area_ok");
        let l = decide(&c, "gold", json!({})).judgment.lineage;
        assert_eq!(l.inputs, ["message"], "{fill}");
        assert_eq!(l.steps, ["area_ok", "request_filters"], "{fill}");
    }
}

#[test]
fn a_model_value_names_the_condition_that_asked_for_it() {
    // The rules ran first and their condition did not hold.
    let c = compiled("rules_first", false, "step:party_ok");
    let ev = decide(&c, "other", json!({"party_size": 7}));
    assert_eq!(origin(&ev), ExtractionOrigin::Extracted);
    assert_eq!(ev.judgment.lineage.inputs, ["message", "tier"]);
    // A value the model gave first is made from what the model read.
    let c = compiled("absent_fields", false, "step:party_ok");
    let ev = decide(&c, "other", json!({"party_size": 7}));
    assert_eq!(origin(&ev), ExtractionOrigin::Extracted);
    assert_eq!(ev.judgment.lineage.inputs, ["message"]);
}

#[test]
fn an_absent_field_names_the_condition_that_did_not_hold() {
    for fill in FILLS {
        let c = compiled(fill, false, "step:party_ok");
        let ev = decide(&c, "other", json!({}));
        assert!(matches!(origin(&ev), ExtractionOrigin::Absent { .. }));
        assert_eq!(ev.judgment.lineage.inputs, ["message", "tier"], "{fill}");
    }
}

#[test]
fn a_condition_on_the_step_names_what_its_rules_read() {
    for fill in [FILLS[0], FILLS[1], "skipped"] {
        let c = compiled(fill, true, "step:request_filters");
        let ev = decide(&c, "gold", json!({}));
        assert_eq!(ev.judgment.lineage.inputs, ["message", "tier"], "{fill}");
    }
}
