//! Synthetic compile-only coverage for spec 036.
mod common;
use rustev_contract::Document;
use rustev_contract::definition::{Definition, StepBody};
use rustev_contract::source::SourceDescriptor;
use rustev_core::{Category, Compiled, Refusal, compile_with_sources};
use serde_json::{Value, json};

fn source(name: &str) -> SourceDescriptor {
    serde_json::from_value(
        json!({"schema":"rustev.source/1","name":name,"version":"1.0.0",
        "operations":[{"name":"search","cancellation":"acknowledges",
        "request":[{"name":"q","type":{"text":{"max_bytes":64}},"required":true},
                   {"name":"optional","type":"integer","required":false}],
        "max_request_bytes":1024,
        "item":[{"name":"id","type":"integer","provenance":"system-of-record",
        "max_grade":"cached","reliability":"reliable","freshness":"not_required"},
        {"name":"unused","type":"integer","provenance":"model-derived",
        "max_grade":"cached","reliability":"reliable","freshness":"not_required"}],
        "max_page_items":10,"max_page_bytes":1024,"paging":"offset",
        "cost":{"bounded":{"max_units":3}},"idempotent":true,"cache":"not_cacheable"}]}),
    )
    .unwrap()
}
fn base(widen: bool) -> Definition {
    let mut d = common::support_routing();
    d.schema = "rustev.definition/2".into();
    d.inputs.clear();
    d.policy = serde_json::from_value(json!({"on_unresolved":[],"rules":[
        {"id":"fallback","when":"always","then":{"escalate":{"reason":"review"}}}],"adjustments":[]})).unwrap();
    let limits = json!({"max_pages":2,"max_items":10,"max_attempts":2,
        "retry_on":["transient"],"delay":"none","deadline_share":"0.4","as_of_skew_ms":100});
    let body = if widen {
        json!({"widen":{"item":{"fields":[{"name":"id","type":"integer"}]},
            "sources":[{"source":"catalog","operation":"search","map":{"id":"id"}},
                       {"source":"other","operation":"search","map":{"id":"id"}}],
            "base_request":{"q":{"lit":{"text":"tea"}},"optional":{"lit":{"integer":1}}},
            "groups":{"query":["q"],"extra":["optional"]},"protected":["query"],
            "tiers":[{"name":"specific","source_index":0,"request_patch":{},"when":"always","relax":[]},
                     {"name":"broad","source_index":1,"request_patch":{},"when":"always","relax":["extra"]}],
            "max_tiers":2,"dedupe_key":"id","order":"tier_then_source_rank","stop":"none",
            "on_tier_failure":"continue","limits":limits}})
    } else {
        json!({"acquire":{"source":"catalog","operation":"search","request":{"q":{"lit":{"text":"tea"}}},
            "when":"always","limits":limits,"stop":"none","on_failure":"unresolved"}})
    };
    d.steps = vec![serde_json::from_value(json!({"id":"lookup","body":body})).unwrap()];
    d.limits.acquisition = Some(
        serde_json::from_value(json!({"max_calls":8,"max_items":10,"max_bytes":8192})).unwrap(),
    );
    d
}
fn run(d: &Definition) -> Result<Compiled, Refusal> {
    compile_with_sources(d, &[], &[], &[source("catalog"), source("other")], None)
}
fn mutate(widen: bool, pointer: &str, value: Value) -> Definition {
    let mut v = serde_json::to_value(base(widen)).unwrap();
    *v.pointer_mut(pointer).unwrap() = value;
    serde_json::from_value(v).unwrap()
}
fn golden(name: &str, bytes: &[u8]) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden")
        .join(name);
    if std::env::var_os("RUSTEV_BLESS").is_some() {
        std::fs::write(&path, bytes).unwrap();
    }
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
}
fn refusal_golden(name: &str, r: &Refusal) {
    golden(
        name,
        format!("{}\n{}\n{}\n", r.category as u8, r.subject, r.detail).as_bytes(),
    );
}
#[test]
fn acquisitions_compile_roundtrip_and_bind_only_named_sources() {
    for w in [false, true] {
        let d = base(w);
        let c = run(&d).unwrap();
        assert_eq!(
            rustev_contract::plan::Plan::parse(&c.canonical()).unwrap(),
            c.plan
        );
        assert_eq!(Definition::parse(&d.canonical().unwrap()).unwrap(), d);
        assert_eq!(
            c.plan.acquisitions.as_ref().unwrap()[0].max_calls,
            if w { 8 } else { 4 }
        );
        assert_eq!(
            c.plan.sources.as_ref().unwrap().len(),
            if w { 2 } else { 1 }
        );
        golden(
            if w {
                "acquisition-widen.plan.json"
            } else {
                "acquisition-acquire.plan.json"
            },
            &c.canonical(),
        );
        let mut supplied = vec![source("other"), source("catalog"), source("unrelated")];
        assert_eq!(
            c.id,
            compile_with_sources(&d, &[], &[], &supplied, None)
                .unwrap()
                .id
        );
        supplied[1].version = "1.0.1".into();
        assert_ne!(
            c.id,
            compile_with_sources(&d, &[], &[], &supplied, None)
                .unwrap()
                .id
        );
        let mut changed = d.clone();
        changed.limits.acquisition.as_mut().unwrap().max_bytes += 1;
        assert_ne!(c.id, run(&changed).unwrap().id);
    }
}
#[test]
fn protected_groups_required_fields_and_mapping_refusals() {
    for (pointer, value, category) in [
        (
            "/steps/0/body/widen/tiers/1/relax",
            json!(["query"]),
            Category::InvalidAcquisition,
        ),
        (
            "/steps/0/body/widen/tiers/1/relax",
            json!(["unknown"]),
            Category::InvalidAcquisition,
        ),
        (
            "/steps/0/body/widen/tiers/1/request_patch",
            json!({"q":{"lit":{"text":"other"}}}),
            Category::InvalidAcquisition,
        ),
        (
            "/steps/0/body/widen/tiers/1/name",
            json!("specific"),
            Category::InvalidAcquisition,
        ),
        (
            "/steps/0/body/widen/sources/1/map",
            json!({}),
            Category::SourceMapping,
        ),
        (
            "/steps/0/body/widen/sources/1/map/id",
            json!("missing"),
            Category::SourceMapping,
        ),
    ] {
        assert_eq!(
            run(&mutate(true, pointer, value)).unwrap_err().category,
            category,
            "{pointer}"
        );
    }
    let protected = run(&mutate(
        true,
        "/steps/0/body/widen/tiers/1/relax",
        json!(["query"]),
    ))
    .unwrap_err();
    refusal_golden("acquisition-protected.refusal", &protected);
    let mapping = run(&mutate(
        true,
        "/steps/0/body/widen/sources/1/map/id",
        json!("missing"),
    ))
    .unwrap_err();
    refusal_golden("acquisition-mapping.refusal", &mapping);
    for req in [
        json!({}),
        json!({"q":{"lit":{"text":"tea"}},"unknown":{"lit":{"integer":1}}}),
    ] {
        assert_eq!(
            run(&mutate(false, "/steps/0/body/acquire/request", req))
                .unwrap_err()
                .category,
            Category::InvalidAcquisition
        );
    }
    let mut d = base(true);
    if let StepBody::Widen(w) = &mut d.steps[0].body {
        w.protected.clear();
        w.tiers[0].relax = vec!["query".into()];
    }
    assert_eq!(run(&d).unwrap_err().category, Category::InvalidAcquisition);
}
#[test]
fn typed_bounds_bindings_and_retries_are_rechecked() {
    let mut d = base(false);
    if let StepBody::Acquire(a) = &mut d.steps[0].body {
        a.limits.max_pages = 0;
    }
    assert_eq!(run(&d).unwrap_err().category, Category::InvalidAcquisition);
    let mut d = base(false);
    d.limits.acquisition.as_mut().unwrap().max_calls = 4097;
    assert_eq!(run(&d).unwrap_err().category, Category::Parse);
    let d = base(false);
    for supplied in [vec![], vec![source("catalog"), source("catalog")]] {
        let r = compile_with_sources(&d, &[], &[], &supplied, None).unwrap_err();
        assert_eq!(r.category, Category::SourceBinding);
        assert_eq!(r.subject, "step:lookup");
    }
    let mut s = source("catalog");
    s.operations.as_mut().unwrap()[0].idempotent = false;
    assert_eq!(
        compile_with_sources(&d, &[], &[], &[s], None)
            .unwrap_err()
            .category,
        Category::InvalidAcquisition
    );
}
#[test]
fn zero_acquisition_item_and_byte_budgets_parse_but_refuse_compilation() {
    for field in ["max_items", "max_bytes"] {
        let mut wire = serde_json::to_value(base(false)).unwrap();
        wire["limits"]["acquisition"][field] = json!(0);
        let d = Definition::parse(&serde_json::to_vec(&wire).unwrap()).unwrap();
        let r = run(&d).unwrap_err();
        assert_eq!(r.category, Category::Budget, "{field}");
        assert_eq!(r.category as u8, 7);
    }
}

#[test]
fn present_accepts_bare_steps_but_refuses_member_paths() {
    use rustev_contract::definition::{Cond, Handler, HandlerAction, Predicate, ReasonSet};

    let mut d = base(false);
    d.policy.on_unresolved = vec![Handler {
        target: "step:lookup".into(),
        reasons: ReasonSet::Any,
        action: HandlerAction::Escalate {
            reason: "review".into(),
        },
    }];
    let mut checked = d.policy.rules[0].clone();
    checked.id = "checked".into();
    checked.when = Cond::Exact(Predicate::Present("step:lookup".into()));
    d.policy.rules.insert(0, checked);
    run(&d).unwrap();

    for reference in ["step:lookup/items", "input:lookup/items"] {
        d.policy.rules[0].when = Cond::Exact(Predicate::Present(reference.into()));
        let r = run(&d).unwrap_err();
        assert_eq!(r.category, Category::InvalidDefinition);
        assert_eq!(
            r.detail,
            format!("present() takes an input or a bare step reference, not {reference:?}")
        );
    }
}

#[test]
fn every_budget_ceiling_has_a_refusal_golden() {
    for (field, value) in [("max_calls", 7), ("max_items", 9), ("max_bytes", 8191)] {
        let d = mutate(true, &format!("/limits/acquisition/{field}"), json!(value));
        let r = run(&d).unwrap_err();
        assert_eq!(r.category, Category::Budget);
        refusal_golden(&format!("acquisition-{field}.refusal"), &r);
    }
    let mut d = base(false);
    d.steps[0].body = mutate(
        false,
        "/steps/0/body/acquire/limits/deadline_share",
        json!("0.6"),
    )
    .steps
    .remove(0)
    .body;
    let mut second = d.steps[0].clone();
    second.id = "second".into();
    d.steps.push(second);
    d.limits.acquisition.as_mut().unwrap().max_items = 20;
    let r = run(&d).unwrap_err();
    assert_eq!(r.category, Category::Budget);
    refusal_golden("acquisition-deadline_share.refusal", &r);
    let policy = common::execution(
        rustev_contract::execution::CostPolicy::Hard { max_units: 11 },
        vec![],
    );
    let r = compile_with_sources(&base(false), &[], &[], &[source("catalog")], Some(&policy))
        .unwrap_err();
    assert_eq!(r.category, Category::Budget);
    refusal_golden("acquisition-hard-cost.refusal", &r);
    // Spec 036 acceptance requires the hard ceiling on a widening too.
    let r = compile_with_sources(
        &base(true),
        &[],
        &[],
        &[source("catalog"), source("other")],
        Some(&policy),
    )
    .unwrap_err();
    assert_eq!(r.category, Category::Budget);
    refusal_golden("acquisition-widen-hard-cost.refusal", &r);
}

#[test]
fn guarded_acquisition_requires_skipped_handling_except_for_presence_probes() {
    use rustev_contract::definition::{
        Cond, Handler, HandlerAction, Predicate, ReasonKind, ReasonSet,
    };
    let mut d = base(false);
    if let StepBody::Acquire(a) = &mut d.steps[0].body {
        a.when = rustev_contract::acquisition_step::Guard::Predicate(Predicate::All(vec![]));
    }
    let c = run(&d).unwrap();
    golden("acquisition-guarded.plan.json", &c.canonical());
    let without_skipped: Vec<_> = ReasonKind::ALL
        .into_iter()
        .filter(|r| *r != ReasonKind::Skipped)
        .collect();
    d.policy.on_unresolved = vec![Handler {
        target: "step:lookup".into(),
        reasons: ReasonSet::Only(without_skipped),
        action: HandlerAction::Escalate {
            reason: "review".into(),
        },
    }];
    let mut checked = d.policy.rules[0].clone();
    checked.id = "checked".into();
    d.policy.rules.insert(0, checked);
    d.policy.rules[0].when = Cond::Nonempty("step:lookup/items".into());
    assert_eq!(run(&d).unwrap_err().category, Category::UnhandledUnresolved);
    d.policy.on_unresolved[0].reasons = ReasonSet::Any;
    assert!(run(&d).is_ok());
    d.policy.on_unresolved[0].action = HandlerAction::Propagate;
    let r = run(&d).unwrap_err();
    assert_eq!(r.category, Category::UnhandledUnresolved);
    assert_eq!(r.detail, "skipped_not_propagatable");
    d.policy.on_unresolved[0].action = HandlerAction::Escalate {
        reason: "review".into(),
    };
    d.policy.on_unresolved[0].reasons = ReasonSet::Only(
        ReasonKind::ALL
            .into_iter()
            .filter(|r| *r != ReasonKind::Skipped)
            .collect(),
    );
    for probe in [
        Predicate::Present("step:lookup".into()),
        Predicate::IsConstructed {
            reference: "step:lookup".into(),
        },
    ] {
        d.policy.rules[0].when = Cond::Exact(probe);
        assert!(run(&d).is_ok());
    }
}

#[test]
fn guarded_acquisition_skipped_handlers_allow_only_as_unmet_and_escalate() {
    use rustev_contract::actionability::Address;
    use rustev_contract::definition::{
        Cond, Handler, HandlerAction, Predicate, ReasonKind, ReasonSet,
    };
    let mut d = base(false);
    if let StepBody::Acquire(a) = &mut d.steps[0].body {
        a.when = rustev_contract::acquisition_step::Guard::Predicate(Predicate::All(vec![]));
    }
    d.inputs = serde_json::from_value(json!([{
        "name":"query", "type":{"text":{"max_bytes":64}},
        "provenance":["user-supplied"], "freshness":"not_required"
    }]))
    .unwrap();
    d.actionability = Some(
        serde_json::from_value(json!({
            "caller_controlled":["user-supplied"], "remediations":[],
            "questions":[], "constraint_groups":[], "checks":[]
        }))
        .unwrap(),
    );
    let mut checked = d.policy.rules[0].clone();
    checked.id = "checked".into();
    checked.when = Cond::Nonempty("step:lookup/items".into());
    d.policy.rules.insert(0, checked);
    for reasons in [ReasonSet::Any, ReasonSet::Only(ReasonKind::ALL.to_vec())] {
        d.policy.on_unresolved = vec![Handler {
            target: "step:lookup".into(),
            reasons,
            action: HandlerAction::AsUnmet,
        }];
        for action in [
            HandlerAction::Propagate,
            HandlerAction::PropagateWith {
                remediation: None,
                address: Address::Computed,
            },
            HandlerAction::NeedsInput {
                fields: vec!["query".into()],
                questions: rustev_contract::definition::QuestionSelection::Declared(vec![]),
            },
        ] {
            d.policy.on_unresolved[0].action = action;
            let r = run(&d).unwrap_err();
            assert_eq!(r.category, Category::UnhandledUnresolved);
            assert_eq!(r.category as u8, 8);
            assert_eq!(r.subject, "step:lookup");
            assert_eq!(r.detail, "skipped_not_propagatable");
        }
        for action in [
            HandlerAction::AsUnmet,
            HandlerAction::Escalate {
                reason: "review".into(),
            },
        ] {
            d.policy.on_unresolved[0].action = action;
            run(&d).expect("as_unmet and escalate handle skipped acquisitions");
        }
    }
}

#[test]
fn exact_requests_types_cycles_and_source_mappings() {
    let mut d = base(false);
    d.inputs = vec![
        serde_json::from_value(json!({"name":"q","type":{"text":{"max_bytes":64}},
        "provenance":["model-derived"],"freshness":"not_required"}))
        .unwrap(),
    ];
    if let StepBody::Acquire(a) = &mut d.steps[0].body {
        a.request.insert(
            "q".into(),
            rustev_contract::definition::Expr::Ref("input:q".into()),
        );
    }
    let r = run(&d).unwrap_err();
    assert_eq!(r.category, Category::UnacceptedModelValue);
    assert!(r.detail.contains("input:q"));
    d.inputs[0].provenance = vec![rustev_contract::definition::ProvenanceClass::SystemOfRecord];
    assert!(run(&d).is_ok());
    for (value, cat) in [
        (json!({"lit":{"integer":1}}), Category::KindMismatch),
        (json!({"ref":"step:lookup/items"}), Category::Cycle),
    ] {
        assert_eq!(
            run(&mutate(false, "/steps/0/body/acquire/request/q", value))
                .unwrap_err()
                .category,
            cat
        );
    }
    let d = mutate(
        true,
        "/steps/0/body/widen/item/fields/0/type",
        json!("decimal"),
    );
    assert_eq!(run(&d).unwrap_err().category, Category::SourceMapping);
    let d = mutate(false, "/steps/0/body/acquire/operation", json!("missing"));
    assert_eq!(run(&d).unwrap_err().category, Category::SourceBinding);
}

#[test]
fn all_typed_local_bounds_are_checked_as_invalid_acquisition() {
    use rustev_contract::acquisition_step::AcquireStop;
    use rustev_contract::definition::{Expr, Literal};
    use rustev_contract::execution::FailureClass;
    for case in 0..10 {
        let mut d = base(false);
        let StepBody::Acquire(a) = &mut d.steps[0].body else {
            unreachable!()
        };
        match case {
            0 => a.limits.max_pages = 65,
            1 => a.limits.max_items = 0,
            2 => a.limits.max_items = 100001,
            3 => a.limits.max_attempts = 9,
            4 => a.limits.retry_on.clear(),
            5 => a.limits.retry_on.push(FailureClass::Permanent),
            6 => a.limits.as_of_skew_ms = 60001,
            7 => a.limits.deadline_share = rustev_contract::Decimal::ZERO,
            8 => a.limits.deadline_share = rustev_contract::Decimal::from_i64(2),
            _ => {
                a.stop = AcquireStop::ItemsAtLeast {
                    count: Expr::Lit(Literal::Integer(0)),
                }
            }
        }
        assert_eq!(
            run(&d).unwrap_err().category,
            Category::InvalidAcquisition,
            "case {case}"
        );
    }
    for case in 0..8 {
        let mut d = base(true);
        let StepBody::Widen(w) = &mut d.steps[0].body else {
            unreachable!()
        };
        match case {
            0 => w.sources.clear(),
            1 => w.tiers.clear(),
            2 => w.max_tiers = 9,
            3 => w.tiers[0].source_index = 2,
            4 => w.groups.clear(),
            5 => {
                w.groups.insert("duplicate".into(), vec!["q".into()]);
            }
            6 => w.protected.push("unknown".into()),
            _ => w.item.fields.clear(),
        }
        assert_eq!(
            run(&d).unwrap_err().category,
            Category::InvalidAcquisition,
            "case {case}"
        );
    }
}

#[test]
fn plan_identity_covers_guard_request_tiers_groups_mapping_and_limits() {
    let original = run(&base(true)).unwrap().id;
    for (path, value) in [
        ("/steps/0/body/widen/tiers/0/when", json!({"all":[]})),
        (
            "/steps/0/body/widen/base_request/q",
            json!({"lit":{"text":"coffee"}}),
        ),
        ("/steps/0/body/widen/tiers/0/name", json!("narrow")),
        ("/steps/0/body/widen/tiers/1/source_index", json!(0)),
        ("/steps/0/body/widen/protected", json!([])),
        ("/steps/0/body/widen/sources/1/map/id", json!("unused")),
        ("/steps/0/body/widen/limits/deadline_share", json!("0.5")),
        ("/steps/0/body/widen/limits/max_pages", json!(1)),
        (
            "/steps/0/body/widen/stop",
            json!({"unique_at_least":{"lit":{"integer":1}}}),
        ),
    ] {
        assert_ne!(
            run(&mutate(true, path, value)).unwrap().id,
            original,
            "{path}"
        );
    }
}

#[test]
fn protected_request_rejects_a_constructed_hint() {
    let mut d = base(true);
    let StepBody::Widen(w) = &mut d.steps[0].body else {
        panic!()
    };
    w.base_request.insert(
        "q".into(),
        serde_json::from_value(json!({"ref":"step:key"})).unwrap(),
    );
    d.steps.insert(
        0,
        serde_json::from_value(json!({"id":"key","body":{"exact":{
            "op":"compose_key","version":1,"args":{"parts":[
                {"value":{"lit":{"text":"city"}},"normalize":"exact"},
                {"value":{"lit":{"text":"centre"}},"normalize":"exact"}],"separator":":"}
        }}}))
        .unwrap(),
    );
    let compile = |d: &Definition| {
        let sources = ["catalog", "other"].map(|name| {
            let mut v = serde_json::to_value(source(name)).unwrap();
            v["operations"][0]["request"][0]["type"] = json!({"text":{"max_bytes":512}});
            serde_json::from_value(v).unwrap()
        });
        compile_with_sources(d, &[], &[], &sources, None)
    };
    let refusal = compile(&d).unwrap_err();
    assert_eq!(refusal.category, Category::UncorroboratedHint);
    assert!(refusal.detail.contains("uncorroborated_hint"));
    let StepBody::Widen(w) = &mut d.steps[1].body else {
        panic!()
    };
    w.protected.clear();
    assert!(
        compile(&d).is_ok(),
        "constructed exact requests are legal outside protected groups"
    );
}

#[test]
fn extraction_gate_covers_acquisition_fields_guards_and_stop_counts() {
    for widen in [false, true] {
        for consumer in 0..3 {
            let mut d = serde_json::to_value(base(widen)).unwrap();
            d["inputs"] = json!([{"name":"model","type":"integer","provenance":["model-derived"],"freshness":"not_required"}]);
            let body = &mut d["steps"][0]["body"][if widen { "widen" } else { "acquire" }];
            match consumer {
                0 => {
                    body[if widen { "base_request" } else { "request" }]["optional"] =
                        json!({"ref":"input:model"})
                }
                1 => {
                    let guard = json!({"cmp":{"left":{"ref":"input:model"},"op":"ge","right":{"lit":{"integer":1}}}});
                    if widen {
                        body["tiers"][0]["when"] = guard;
                    } else {
                        body["when"] = guard;
                    }
                }
                _ => {
                    body["stop"] = if widen {
                        json!({"unique_at_least":{"ref":"input:model"}})
                    } else {
                        json!({"items_at_least":{"count":{"ref":"input:model"}}})
                    }
                }
            }
            let refusal = run(&serde_json::from_value(d).unwrap()).unwrap_err();
            assert_eq!(refusal.category as u8, 27, "{widen}/{consumer}: {refusal}");
            assert!(refusal.detail.contains("input:model"));
        }
    }
}

/// Spec 038, 3.9.1: a corroboration is read as its claim.
#[test]
fn acquisition_fields_guards_and_stop_counts_read_a_corroboration_as_its_claim() {
    for widen in [false, true] {
        for consumer in 0..3 {
            let wire = |claim: &str| {
                let mut d = serde_json::to_value(base(widen)).unwrap();
                let input = |name: &str, provenance: &str| json!({"name":name,"type":"integer","provenance":[provenance],"freshness":"not_required"});
                d["inputs"] = json!([
                    input("model", "model-derived"),
                    input("supplied", "user-supplied"),
                    input("known", "system-of-record")
                ]);
                let step = json!({"ref":"step:checked"});
                let guard = json!({"cmp":{"left":step,"op":"ge","right":{"lit":{"integer":1}}}});
                let body = &mut d["steps"][0]["body"][if widen { "widen" } else { "acquire" }];
                match (consumer, widen) {
                    (0, true) => body["base_request"]["optional"] = step,
                    (0, false) => body["request"]["optional"] = step,
                    (1, true) => body["tiers"][0]["when"] = guard,
                    (1, false) => body["when"] = guard,
                    (_, true) => body["stop"] = json!({"unique_at_least":step}),
                    (_, false) => body["stop"] = json!({"items_at_least":{"count":step}}),
                }
                d["steps"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!({"id":"checked","body":{
                    "corroborate":{"claim":claim,"upgrade_to":"estimated","mode":"all",
                    "on_contradiction":"abstain","by":[{"predicate":{"cmp":{
                    "left":{"ref":"input:known"},"op":"ge","right":{"lit":{"integer":0}}}},
                    "on_false":"contradicts"}]}}}));
                serde_json::from_value::<Definition>(d).unwrap()
            };
            let e = run(&wire("input:model")).unwrap_err();
            assert_eq!(
                e.category,
                Category::UnacceptedModelValue,
                "{widen}/{consumer}: {e}"
            );
            assert_eq!(e.subject, "step:lookup");
            assert_eq!(e.detail, "model value input:model requires acceptance");
            run(&wire("input:supplied")).unwrap_or_else(|e| panic!("{widen}/{consumer}: {e}"));
        }
    }
}

#[test]
fn accepted_model_input_can_feed_request_guard_and_stop() {
    let mut d = base(false);
    let mut input = common::support_routing().inputs[0].clone();
    input.name = "model_count".into();
    input.ty = rustev_contract::definition::TypeDecl::Integer;
    input.provenance = vec![rustev_contract::definition::ProvenanceClass::ModelDerived];
    d.inputs.push(input);
    d.steps.push(
        serde_json::from_value(json!({"id":"count_ok","body":{"accept_model_derived":{
        "field":"input:model_count","validate":"none","min_mass":"none","on_fail":"unresolved"}}}))
        .unwrap(),
    );
    let mut wire = serde_json::to_value(d).unwrap();
    wire["steps"][0]["body"]["acquire"]["request"]["optional"] = json!({"ref":"step:count_ok"});
    wire["steps"][0]["body"]["acquire"]["when"] =
        json!({"cmp":{"left":{"ref":"step:count_ok"},"op":"gt","right":{"lit":{"integer":0}}}});
    wire["steps"][0]["body"]["acquire"]["stop"] =
        json!({"items_at_least":{"count":{"ref":"step:count_ok"}}});
    let d: Definition = serde_json::from_value(wire.clone()).unwrap();
    let c = run(&d).unwrap();
    assert_eq!(c.plan.order, ["count_ok", "lookup"]);
    wire["steps"][0]["body"]["acquire"]["request"]["optional"] = json!({"ref":"input:model_count"});
    let e = run(&serde_json::from_value(wire.clone()).unwrap()).unwrap_err();
    assert_eq!(e.category, Category::UnacceptedModelValue);
    wire["actionability"] = json!({"caller_controlled":[],"remediations":[],"questions":[],"constraint_groups":[],
        "checks":[{"id":"checked","subject":"model_count","test":{"cmp":{"left":{"ref":"input:model_count"},"op":"gt","right":{"lit":{"integer":0}}}},
            "on_fail":{"by_provenance":{"model-derived":"abstain"},"default":"none"}}]});
    let wire = serde_json::to_string(&wire)
        .unwrap()
        .replace("step:count_ok", "input:model_count");
    let d: Definition = serde_json::from_str(&wire).unwrap();
    run(&d).unwrap();
}

/// Spec 036, 3.9.2: a request field, guard or stop count reads only
/// exact-derived steps, directly or through an exact step.
#[test]
fn requests_guards_and_stop_counts_refuse_steps_that_are_not_exact() {
    use rustev_contract::definition::ProvenanceClass;
    // The source's `unused` field is model-derived, so `lookup` is too.
    let exact_source = |name: &str| {
        let mut s = source(name);
        for f in &mut s.operations.as_mut().unwrap()[0].item {
            f.provenance = ProvenanceClass::SystemOfRecord;
        }
        s
    };
    for widen in [false, true] {
        for consumer in ["request", "guard", "stop"] {
            for read in ["step:lookup/truncated", "step:sum"] {
                let r = json!({"ref":read});
                let mut reader = serde_json::to_value(&base(widen).steps[0]).unwrap();
                reader["id"] = json!("reader");
                let body = &mut reader["body"][if widen { "widen" } else { "acquire" }];
                let guard = json!({"cmp":{"left":r,"op":"ge","right":{"lit":{"integer":0}}}});
                match (consumer, widen) {
                    ("request", true) => body["base_request"]["optional"] = r,
                    ("request", false) => body["request"]["optional"] = r,
                    ("guard", true) => body["tiers"][0]["when"] = guard,
                    ("guard", false) => body["when"] = guard,
                    (_, true) => body["stop"] = json!({"unique_at_least":r}),
                    (_, false) => body["stop"] = json!({"items_at_least":{"count":r}}),
                }
                let mut d = base(false);
                d.steps.push(
                    serde_json::from_value(json!({"id":"sum","body":{"exact":{"op":"arith",
                        "version":1,"args":{"expr":{"add":{"left":{"ref":"step:lookup/truncated"},
                        "right":{"lit":{"integer":1}}}}}}}}))
                    .unwrap(),
                );
                d.steps.push(serde_json::from_value(reader).unwrap());
                let l = d.limits.acquisition.as_mut().unwrap();
                (l.max_calls, l.max_items, l.max_bytes) = (16, 20, 16384);
                let e = run(&d).unwrap_err();
                assert_eq!(e.category, Category::InvalidAcquisition, "{e}");
                assert_eq!(e.subject, "step:reader");
                assert_eq!(e.detail, format!("exact_request: {read}"));
                let sources = [exact_source("catalog"), exact_source("other")];
                compile_with_sources(&d, &[], &[], &sources, None).unwrap();
            }
        }
    }
}

/// Spec 036, 3.9.4 and section 5: under hard cost an operation without a
/// bounded cost is refused, however large the cap; one source is enough.
#[test]
fn hard_cost_refuses_an_operation_without_a_bounded_cost() {
    use rustev_contract::execution::CostPolicy;
    for cost in ["estimated", "unknown"] {
        for widen in [false, true] {
            let mut sources = [source("catalog"), source("other")];
            sources[usize::from(widen)].operations.as_mut().unwrap()[0].cost =
                serde_json::from_value(json!(cost)).unwrap();
            let compile = |cost| {
                let policy = common::execution(cost, vec![]);
                compile_with_sources(&base(widen), &[], &[], &sources, Some(&policy))
            };
            let r = compile(CostPolicy::Hard {
                max_units: 1_000_000,
            })
            .unwrap_err();
            assert_eq!(r.category, Category::Budget);
            assert_eq!(r.subject, "step:lookup");
            compile(CostPolicy::Unlimited).unwrap();
        }
    }
}

/// Spec 036, 3.4.2 (one page without paging) and 3.9.4 (the acquisition
/// ceilings are present exactly when an acquisition step is).
#[test]
fn unpaged_operations_and_ceilings_match_the_steps() {
    for widen in [false, true] {
        let mut sources = [source("catalog"), source("other")];
        sources[usize::from(widen)].operations.as_mut().unwrap()[0].paging =
            rustev_contract::acquisition::Paging::None;
        let kind = if widen { "widen" } else { "acquire" };
        let pages = format!("/steps/0/body/{kind}/limits/max_pages");
        for (n, accepted) in [(1, true), (2, false)] {
            let d = mutate(widen, &pages, json!(n));
            match compile_with_sources(&d, &[], &[], &sources, None) {
                Ok(_) => assert!(accepted),
                Err(r) => {
                    assert!(!accepted, "{r}");
                    assert_eq!(r.category, Category::InvalidAcquisition);
                }
            }
        }
        let mut d = base(widen);
        d.limits.acquisition = None;
        let r = run(&d).unwrap_err();
        assert_eq!(
            (r.category, r.subject.as_str()),
            (Category::Budget, "step:limits")
        );
    }
    let mut d = base(false);
    d.steps = vec![
        serde_json::from_value(
            json!({"id":"key","body":{"exact":{"op":"compose_key","version":1,
        "args":{"parts":[{"value":{"lit":{"text":"a"}},"normalize":"exact"},
        {"value":{"lit":{"text":"b"}},"normalize":"exact"}],"separator":":"}}}}),
        )
        .unwrap(),
    ];
    let r = run(&d).unwrap_err();
    assert_eq!(
        (r.category, r.subject.as_str()),
        (Category::Budget, "step:limits")
    );
    d.limits.acquisition = None;
    run(&d).unwrap();
}

/// A source bound only by an acquisition has a `MAJOR.MINOR.PATCH` version
/// too (spec 032, 3.3.1); one that is not bound changes nothing.
#[test]
fn an_acquisition_source_has_a_version_in_form() {
    let compile = |catalog: &str, other: &str| {
        let mut sources = [source("catalog"), source("other")];
        sources[0].version = catalog.into();
        sources[1].version = other.into();
        compile_with_sources(&base(false), &[], &[], &sources, None).map(|c| c.plan)
    };
    let plan = compile("1.0.0", "1.0.0").unwrap();
    assert_eq!(compile("1.0.0", "latest").unwrap(), plan);
    for version in ["latest", "1.0", "01.0.0"] {
        let r = compile(version, "1.0.0").expect_err("refused");
        assert_eq!(
            (r.category, r.subject.as_str()),
            (Category::Parse, "step:lookup")
        );
        assert!(r.detail.contains("MAJOR.MINOR.PATCH"), "{}", r.detail);
    }
}

/// Spec 036, 3.5.2: a mapped response field's bounds are no wider than the
/// pool field's.
#[test]
fn a_mapped_response_field_fits_its_pool_field() {
    for (response, pool, fits) in [
        (
            json!({"text":{"max_bytes":64}}),
            json!({"text":{"max_bytes":64}}),
            true,
        ),
        (
            json!({"text":{"max_bytes":32}}),
            json!({"text":{"max_bytes":64}}),
            true,
        ),
        (
            json!({"text":{"max_bytes":65}}),
            json!({"text":{"max_bytes":64}}),
            false,
        ),
        (
            json!({"enum":{"options":["a"]}}),
            json!({"enum":{"options":["a","b"]}}),
            true,
        ),
        (
            json!({"enum":{"options":["a","c"]}}),
            json!({"enum":{"options":["a","b"]}}),
            false,
        ),
        (json!("integer"), json!({"text":{"max_bytes":64}}), false),
    ] {
        let sources = ["catalog", "other"].map(|n| {
            let mut v = serde_json::to_value(source(n)).unwrap();
            v["operations"][0]["item"][0]["type"] = response.clone();
            serde_json::from_value::<SourceDescriptor>(v).unwrap()
        });
        let d = mutate(true, "/steps/0/body/widen/item/fields/0/type", pool.clone());
        let got = compile_with_sources(&d, &[], &[], &sources, None);
        if fits {
            assert!(got.is_ok(), "{response} into {pool}: {:?}", got.err());
        } else {
            assert_eq!(got.unwrap_err().category, Category::SourceMapping);
        }
    }
}
