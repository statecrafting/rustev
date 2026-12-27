//! Spec 078, increment 2 part b: the screen backend's derived descriptor
//! (3.6.1), `load` (3.6.2), `check_plan` (3.6.4) and evaluation through
//! `DecisionBackend` (3.3, 3.5). SYNTHETIC lists only (R-04).

mod common;

use rustev_backend_rules::{
    LoadError, LoadedBackend, RulesBackend, ScreenPlanFinding, ScreenRulesBackend, load,
};
use rustev_contract::canonical::canonical_value_bytes;
use rustev_contract::definition::{BindingChoice, Definition, Operation, StepBody};
use rustev_contract::descriptor::{BackendDescriptor, OutputKind, TextStructure};
use rustev_contract::generation::{PromptTemplate, ScreenOutput};
use rustev_contract::output::{RawOutput, ScreenUnits};
use rustev_contract::plan::{Plan, PlanStepDetail};
use rustev_contract::time::DurationMs;
use rustev_contract::{Document, Identified};
use rustev_core::seams::{
    AdapterFailure, AttemptCall, AttemptReport, CallContext, CancelSignal, DecisionBackend,
    RemoteEnd,
};
use rustev_core::{Compiled, compile_with_templates};
use serde_json::{Value, json};

fn program(rules: Value) -> Value {
    json!({
        "schema": "rustev.screen-rules/1", "backend_id": "copy-screen",
        "policy_version": "2026-12-16.1", "limits": { "max_text_bytes": 4096 },
        "cost": { "units_per_call": 0 }, "case": "ascii_insensitive", "rules": rules
    })
}

fn phrase(id: &str, fields: Value, text: &str) -> Value {
    json!({ "id": id, "fields": fields, "any": [
        { "anchor": "none", "boundary": "word", "atoms": [{ "text": text }] } ] })
}

/// The spec 078 3.1 shape: one rule for every field, one for two fields.
fn field_scoped() -> Value {
    program(json!([
        phrase("price.claim", json!("all"), "free"),
        phrase(
            "budget.claim",
            json!({ "only": ["headline", "why"] }),
            "cheapest"
        ),
    ]))
}

fn bytes(v: &Value) -> Vec<u8> {
    canonical_value_bytes(v).unwrap()
}

fn screen(v: &Value) -> ScreenRulesBackend {
    ScreenRulesBackend::from_bytes(&bytes(v)).unwrap()
}

#[test]
fn descriptor_is_derived_from_the_program_with_scope_only_when_a_rule_is_field_scoped() {
    let b = screen(&field_scoped());
    let expected = json!({
        "schema": "rustev.backend/1",
        "backend_id": "copy-screen",
        "artifact": b.artifact().to_string(),
        "operations": [{
            "operation": "proposition", "output": "screen", "max_options": 2,
            "screen": {
                "policy_version": "2026-12-16.1",
                "categories": ["budget.claim", "price.claim"],
                "max_text_bytes": 4096, "text_unit_bytes": 4096, "scope": "field"
            }
        }],
        "input_limit": { "max_bytes": 4096 * 6 + 1024, "on_excess": "refuse" },
        "determinism": "bitwise"
    });
    assert_eq!(b.descriptor().canonical().unwrap(), bytes(&expected));
    // The descriptor parses back as a contract document with that identity.
    let parsed = BackendDescriptor::parse(&b.descriptor().canonical().unwrap()).unwrap();
    assert_eq!(parsed.id().unwrap(), b.descriptor().id().unwrap());

    // Without an `only` list the profile is value-scoped and omits `scope`.
    let value = screen(&program(json!([phrase(
        "price.claim",
        json!("all"),
        "free"
    )])));
    let mut expected = expected;
    expected["artifact"] = json!(value.artifact().to_string());
    expected["operations"][0]["screen"]["categories"] = json!(["price.claim"]);
    expected["operations"][0]["screen"]
        .as_object_mut()
        .unwrap()
        .remove("scope");
    assert_eq!(value.descriptor().canonical().unwrap(), bytes(&expected));
    assert_ne!(value.descriptor().id(), b.descriptor().id());

    // The same program reproduces the descriptor and its identity.
    assert_eq!(
        screen(&field_scoped()).descriptor().id().unwrap(),
        b.descriptor().id().unwrap()
    );
}

#[test]
fn load_dispatches_on_schema_and_names_both_accepted_schemas() {
    let rules = common::fixture("support-routing.rules.json");
    let LoadedBackend::Rules(r) = load(&rules).unwrap() else {
        panic!("a rules program loads as a rules backend")
    };
    assert_eq!(
        r.descriptor(),
        RulesBackend::from_bytes(&rules).unwrap().descriptor()
    );

    let loaded = load(&bytes(&field_scoped())).unwrap();
    let LoadedBackend::Screen(s) = &loaded else {
        panic!("a screen program loads as a screen backend")
    };
    assert_eq!(s.descriptor(), screen(&field_scoped()).descriptor());
    assert_eq!(loaded.descriptor(), s.descriptor());

    for schema in ["rustev.extract-rules/1", "rustev.screen-rules/2"] {
        let mut doc = field_scoped();
        doc["schema"] = json!(schema);
        let e = load(&bytes(&doc)).unwrap_err();
        assert_eq!(
            e,
            LoadError::Schema {
                found: Some(schema.into())
            }
        );
        let m = e.to_string();
        assert!(m.contains("rustev.rules/1") && m.contains("rustev.screen-rules/1"));
    }
    let e = load(b"{}").unwrap_err();
    assert_eq!(e, LoadError::Schema { found: None });
    assert!(e.to_string().contains("rustev.screen-rules/1"));
    assert!(matches!(load(b"{"), Err(LoadError::Document(_))));

    // Each kind's own refusal is kept.
    let mut bad = field_scoped();
    bad["rules"] = json!([]);
    assert!(matches!(load(&bytes(&bad)), Err(LoadError::Screen(e)) if e.at == "rules"));
    assert!(matches!(
        load(br#"{"schema":"rustev.rules/1"}"#),
        Err(LoadError::Rules(_))
    ));
}

fn cx() -> CallContext {
    CallContext {
        remaining_ms: DurationMs(1_000),
        trace_id: "synthetic".into(),
        principal_handle: vec![],
    }
}

fn report(b: &dyn DecisionBackend, projection: &[u8]) -> AttemptReport {
    let cx = cx();
    let call = AttemptCall {
        projection,
        attempt_id: "synthetic/screen//1",
        cancel: CancelSignal::new(),
        cx: &cx,
    };
    let f = b.infer(call);
    let mut f = std::pin::pin!(f);
    let waker = std::task::Waker::noop();
    match f.as_mut().poll(&mut std::task::Context::from_waker(waker)) {
        std::task::Poll::Ready(r) => r,
        std::task::Poll::Pending => panic!("the screen backend did not complete in one poll"),
    }
}

fn infer(b: &dyn DecisionBackend, projection: &[u8]) -> Result<RawOutput, AdapterFailure> {
    report(b, projection).result.map_err(|(failure, _)| failure)
}

fn request(text: &str, field: Option<&str>) -> Vec<u8> {
    bytes(&json!({
        "candidates": [], "instance": field.map_or(json!({}), |f| json!({ "field": f })),
        "operation": "proposition", "options": ["false", "true"], "question": "screen",
        "task": "rustev.screen/1", "values": { "text": text }
    }))
}

fn blocked(ids: &[&str]) -> RawOutput {
    RawOutput::Screen {
        blocked: !ids.is_empty(),
        categories: ids.iter().map(|s| s.to_string()).collect(),
        units: ScreenUnits::Reported { n: 1 },
    }
}

#[test]
fn evaluation_through_the_trait_applies_only_lists_by_the_requested_field() {
    let loaded = load(&bytes(&field_scoped())).unwrap();
    let b: &dyn DecisionBackend = &loaded;
    let text = "The cheapest option, free parking";
    assert_eq!(
        infer(b, &request(text, Some("headline"))),
        Ok(blocked(&["budget.claim", "price.claim"]))
    );
    // `tags` is in no `only` list: only the `all` rule reaches it.
    assert_eq!(
        infer(b, &request(text, Some("tags"))),
        Ok(blocked(&["price.claim"]))
    );
    // A request without a field reaches only `all` rules.
    assert_eq!(
        infer(b, &request(text, None)),
        Ok(blocked(&["price.claim"]))
    );
    assert_eq!(
        infer(b, &request("A quiet room", Some("why"))),
        Ok(blocked(&[]))
    );
    // Not the screen projection, or a text over the limit: permanent.
    let mut wrong: Value = serde_json::from_slice(&request("x", None)).unwrap();
    wrong["question"] = json!("other");
    assert_eq!(infer(b, &bytes(&wrong)), Err(AdapterFailure::Permanent));
    assert_eq!(
        infer(b, &request(&"a".repeat(4097), Some("why"))),
        Err(AdapterFailure::Permanent)
    );
    assert_eq!(
        b.cost_bound(b""),
        rustev_contract::run::CostBound::Bounded { max_units: 0 }
    );
}

/// 3.3.1: only the screen projection is answered, and a text of exactly
/// `max_text_bytes` is screened.
#[test]
fn a_request_is_the_whole_screen_projection_within_the_text_limit() {
    let loaded = load(&bytes(&field_scoped())).unwrap();
    let full = format!("free {}", "a".repeat(4096 - 5));
    assert_eq!(
        infer(&loaded, &request(&full, None)),
        Ok(blocked(&["price.claim"]))
    );
    let valid: Value = serde_json::from_slice(&request("free", None)).unwrap();
    for (member, value) in [
        ("task", json!("rustev.screen/2")),
        ("operation", json!("classify")),
        ("question", json!("screens")),
        ("options", json!(["true", "false"])),
        ("options", json!(["false"])),
        ("candidates", json!(["a"])),
        ("candidates", json!({})),
        ("instance", json!({ "field": 1 })),
        ("instance", json!({ "item": "a" })),
        ("instance", json!({ "field": "why", "item": "a" })),
        ("instance", json!([])),
        ("values", json!({})),
        ("values", json!({ "text": "free", "more": "" })),
        ("values", json!({ "text": 1 })),
        ("extra", json!(0)),
    ] {
        let mut wrong = valid.clone();
        wrong[member] = value;
        assert_eq!(
            infer(&loaded, &bytes(&wrong)),
            Err(AdapterFailure::Permanent),
            "{member}: {}",
            wrong[member]
        );
    }
}

/// Spec 013, 3.1: an in-process backend always reports that its work is over.
#[test]
fn every_screen_report_says_that_the_work_is_finished() {
    let loaded = load(&bytes(&field_scoped())).unwrap();
    for (text, answers) in [
        ("A quiet room".to_string(), true),
        ("a".repeat(4097), false),
    ] {
        let r = report(&loaded, &request(&text, None));
        assert_eq!(r.result.is_ok(), answers);
        assert_eq!(r.remote, RemoteEnd::Finished, "answers: {answers}");
    }
}

/// A generate step (spec 037) whose output screener is `screen`.
fn generate_plan(screen: &BackendDescriptor) -> Compiled {
    let mut d: Definition = common::support_routing();
    d.schema = "rustev.definition/2".into();
    d.inputs.clear();
    d.policy = serde_json::from_value(json!({"on_unresolved": [], "rules": [{"id": "default",
        "when": "always", "then": {"propose": {"action": "recommend", "params": []}}}],
        "adjustments": []}))
    .unwrap();
    let p: PromptTemplate = serde_json::from_value(json!({"schema": "rustev.prompt-template/1",
        "id": "item-text", "version": "1.0.0", "instructions": "Describe the item.", "params": []}))
    .unwrap();
    let mut g: Value = serde_json::from_str(include_str!(
        "../../../crates/rustev-contract/tests/fixtures/generate-step.json"
    ))
    .unwrap();
    let body = &mut g["body"]["generate"];
    body["for_each"] = json!("none");
    body["template"]["params"] = json!({});
    body["template"]["digest"] = json!(p.id().unwrap());
    body["projection"] = json!([]);
    body["carry"] = json!([]);
    body["backstop"]["fields"] =
        json!({"headline": {"text": "An option"}, "why": {"text": "A useful choice."}});
    d.steps = vec![serde_json::from_value(g).unwrap()];
    let StepBody::Generate(g) = &mut d.steps[0].body else {
        panic!()
    };
    let mut backend = g.backend.clone();
    backend.binding = BindingChoice::Backend(screen.backend_id.clone());
    g.screen.output = ScreenOutput::Screener { backend };
    d.limits.max_semantic_requests = 4;
    let mut gen_backend = common::linear_head();
    gen_backend.operations = vec![common::support(
        Operation::Generate,
        OutputKind::TextRecord {
            structure: TextStructure::JsonSchema,
            max_output_bytes: 4096,
            languages: vec!["en-GB".into()],
            streaming: false,
        },
        32,
    )];
    compile_with_templates(
        &d,
        &[gen_backend, screen.clone()],
        &[],
        &[],
        None,
        std::slice::from_ref(&p),
    )
    .unwrap()
}

fn generate_binding(plan: &Plan) -> &rustev_contract::generation::GenerateBinding {
    let PlanStepDetail::Generate(g) = &plan.steps[0].detail else {
        panic!()
    };
    g
}

#[test]
fn a_field_scoped_screen_program_binds_as_output_screener_within_its_input_limit() {
    let b = screen(&field_scoped());
    let c = generate_plan(b.descriptor());
    let g = generate_binding(&c.plan);
    let bound = g.output_screener.as_ref().unwrap();
    assert_eq!(bound.descriptor, b.descriptor().id().unwrap());
    assert_eq!(&bound.artifact, b.artifact());
    // The worst-case field-scoped request fits the derived input limit.
    assert!(g.worst_case_projection_bytes <= b.max_projection_bytes());
    assert_eq!(b.check_plan(&c.plan), Ok(()));
}

#[test]
fn check_plan_reports_unscreenable_fields_unknown_names_and_descriptor_drift() {
    let b = screen(&field_scoped());
    let c = generate_plan(b.descriptor());
    let step = c.plan.steps[0].id.clone();

    // An `only` name that is no text field of the bound step (`tags` is a
    // list field) is reported.
    let mut typo = field_scoped();
    typo["rules"][1]["fields"] = json!({ "only": ["headline", "tags", "headlin"] });
    let typo = screen(&typo);
    let c2 = generate_plan(typo.descriptor());
    assert_eq!(
        typo.check_plan(&c2.plan),
        Err(vec![
            ScreenPlanFinding::UnknownField {
                rule: "budget.claim".into(),
                field: "headlin".into()
            },
            ScreenPlanFinding::UnknownField {
                rule: "budget.claim".into(),
                field: "tags".into()
            },
        ])
    );

    // A program whose limit no longer covers the `why` field (400 bytes),
    // under the same backend id: the plan names another descriptor, and
    // the field cannot be screened.
    let mut short = field_scoped();
    short["limits"]["max_text_bytes"] = json!(200);
    assert_eq!(
        screen(&short).check_plan(&c.plan),
        Err(vec![
            ScreenPlanFinding::Descriptor { step: step.clone() },
            ScreenPlanFinding::TextTooLong {
                step,
                field: "why".into(),
                max_bytes: 400
            },
        ])
    );

    // A plan that binds no step to this backend id has no finding.
    let mut other = field_scoped();
    other["backend_id"] = json!("other-screen");
    assert_eq!(screen(&other).check_plan(&c.plan), Ok(()));
}
