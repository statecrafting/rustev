//! Spec 037 compile-time cases; no generation execution or provider calls.
mod common;
#[path = "common/generation_screening.rs"]
mod generation_screening;
use rustev_contract::Identified;
use rustev_contract::definition::*;
use rustev_contract::descriptor::{BackendDescriptor, OutputKind, TextStructure};
use rustev_contract::generation::*;
use rustev_contract::plan::PlanStepDetail;
use rustev_core::{Category as C, Compiled, Refusal, compile_with_templates};
use serde_json::{Value, json};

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
            streaming: false,
        },
        32,
    )];
    (d, p, b)
}
fn run(d: &Definition, p: &PromptTemplate, b: &BackendDescriptor) -> Result<Compiled, Refusal> {
    compile_with_templates(
        d,
        std::slice::from_ref(b),
        &[],
        &[],
        None,
        std::slice::from_ref(p),
    )
}
fn edit(d: &mut Definition, f: impl FnOnce(&mut Value)) {
    let mut v = serde_json::to_value(&d.steps[0]).unwrap();
    f(&mut v["body"]["generate"]);
    d.steps[0] = serde_json::from_value(v).unwrap();
}
fn input(d: &mut Definition, name: &str, ty: Value, model: bool) {
    d.inputs.push(serde_json::from_value(json!({"name":name,"type":ty,"provenance":[if model{"model-derived"}else{"system-of-record"}],"freshness":"not_required"})).unwrap());
    // Inputs are allowed to be unresolved independently of generation.
    d.policy.on_unresolved.push(serde_json::from_value(json!({"target":format!("input:{name}"),"reasons":"any","action":{"escalate":{"reason":"missing"}}})).unwrap());
}
#[test]
fn generation_plan_identity_reload_and_compatibility() {
    let (d, p, b) = fixture();
    let c = run(&d, &p, &b).unwrap();
    assert_eq!(c.plan.schema, "rustev.plan/3");
    assert_eq!(
        c.plan.steps[0].derivation,
        rustev_contract::judgment::Derivation::ModelDerived
    );
    let PlanStepDetail::Generate(g) = &c.plan.steps[0].detail else {
        panic!()
    };
    assert_eq!(g.max_items, 1);
    assert_eq!(g.worst_case_requests, 2);
    assert_eq!(g.template, p);
    assert_eq!(
        Compiled::load(&c.plan, std::slice::from_ref(&b), &[])
            .unwrap()
            .id,
        c.id
    );
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/generation.plan.json");
    if std::env::var_os("RUSTEV_BLESS").is_some() {
        std::fs::write(&path, c.canonical()).unwrap();
    }
    assert_eq!(std::fs::read(path).unwrap(), c.canonical());
    for change in 0..4 {
        let mut d = d.clone();
        let mut p = p.clone();
        let mut b = b.clone();
        match change {
            0 => {
                p.instructions.push(' ');
                edit(&mut d, |g| g["template"]["digest"] = json!(p.id().unwrap()));
            }
            1 => edit(&mut d, |g| g["backstop"]["locale"] = json!("en-US")),
            2 => edit(&mut d, |g| {
                g["vocabularies"]["tag_vocabulary"][0] = json!("calm")
            }),
            _ => b.artifact = common::artifact('b'),
        }
        assert_ne!(run(&d, &p, &b).unwrap().id, c.id);
    }
    let mut v1 = d.clone();
    v1.schema = "rustev.definition/1".into();
    let e = run(&v1, &p, &b).unwrap_err();
    assert_eq!(e.category, C::InvalidDefinition);
    assert_eq!(e.detail, "requires-definition-2");
}
#[test]
fn structure_and_template_negative_rows() {
    type Mutation = Box<dyn Fn(&mut Value)>;
    let cases: Vec<(C, Mutation)> = vec![
        // An unknown step outside the template is a generation error (3.5).
        (
            C::InvalidGeneration,
            Box::new(|g| g["projection"] = json!(["step:missing"])),
        ),
        (
            C::InvalidGeneration,
            Box::new(|g| g["carry"] = json!(["step:missing/name"])),
        ),
        (
            C::InvalidGeneration,
            Box::new(|g| {
                g["backstop"]["fields"]
                    .as_object_mut()
                    .unwrap()
                    .remove("headline");
            }),
        ),
        (
            C::InvalidGeneration,
            Box::new(|g| g["backstop"]["fields"]["undeclared"] = json!({"text":"x"})),
        ),
        (
            C::InvalidGeneration,
            Box::new(|g| g["backstop"]["fields"]["headline"] = json!({"list":["quiet"]})),
        ),
        (
            C::InvalidGeneration,
            Box::new(|g| g["output"]["fields"][2]["type"]["list"]["vocabulary"] = json!("unknown")),
        ),
        (
            C::InvalidGeneration,
            Box::new(|g| g["when"] = json!({"actions":["missing"]})),
        ),
        (
            C::Template,
            Box::new(|g| g["backstop"]["fields"]["headline"] = json!({"text":"{{input.unknown}}"})),
        ),
        (
            C::Template,
            Box::new(|g| {
                g["output"]["fields"][2]["required"] = json!(true);
                g["backstop"]["fields"]["tags"] = json!({"list":[]});
            }),
        ),
        (
            C::Template,
            Box::new(|g| g["backstop"]["fields"]["headline"] = json!({"text":"a".repeat(121)})),
        ),
        (
            C::Template,
            Box::new(|g| g["template"]["digest"] = json!(common::id('0'))),
        ),
    ];
    for (expected, f) in cases {
        let (mut d, p, b) = fixture();
        edit(&mut d, f);
        let e = run(&d, &p, &b).unwrap_err();
        assert_eq!(e.category, expected, "{e}");
    }
    for text in [
        "{{> partial}}",
        "{{=<% %>=}}",
        "{{#if x}}",
        "{{#input.x}}",
        "{{_name}}",
    ] {
        let (mut d, p, b) = fixture();
        edit(&mut d, |g| {
            g["backstop"]["fields"]["headline"] = json!({"text":text})
        });
        assert_eq!(run(&d, &p, &b).unwrap_err().category, C::Template);
    }
    let (mut d, p, b) = fixture();
    edit(&mut d, |g| {
        g["backstop"]["fields"]["headline"] = json!({"text":"a".repeat(121)});
        g["backstop"]["overflow"] = json!("truncate");
    });
    assert!(run(&d, &p, &b).is_ok());
}
#[test]
fn exact_backstops_parameters_and_ownership() {
    for (source, model, category) in [
        ("{{input.title}}", false, C::Template),
        ("{{{input.title}}}", false, C::Template),
        ("Title: {{input.title}}", true, C::Template),
    ] {
        let (mut d, p, b) = fixture();
        input(&mut d, "title", json!({"text":{"max_bytes":20}}), model);
        edit(&mut d, |g| {
            g["backstop"]["fields"]["headline"] = json!({"text":source})
        });
        assert_eq!(run(&d, &p, &b).unwrap_err().category, category);
    }
    let (mut d, p, b) = fixture();
    input(&mut d, "price", json!("integer"), false);
    edit(&mut d, |g| {
        g["output"]["fields"][0]["name"] = json!("price");
        g["carry"] = json!(["input:price"]);
    });
    assert_eq!(run(&d, &p, &b).unwrap_err().category, C::InvalidGeneration);
    let (mut d, mut p, b) = fixture();
    input(&mut d, "title", json!({"text":{"max_bytes":20}}), false);
    p.params = vec![PromptParam {
        name: "style".into(),
        ty: PromptParamType::Text { max_bytes: 30 },
    }];
    p.instructions = "{{param.style}}".into();
    edit(&mut d, |g| {
        g["template"]["digest"] = json!(p.id().unwrap());
        g["template"]["params"] = json!({"style":"input:title"});
    });
    assert_eq!(run(&d, &p, &b).unwrap_err().category, C::Template);
    edit(&mut d, |g| {
        g["template"]["params"] = json!({"style":{"literal":{"text":"brief"}}})
    });
    assert!(run(&d, &p, &b).is_ok());
}
#[test]
fn generated_outputs_never_flow_into_decisions_or_generation() {
    for location in 0..6 {
        let (mut d, p, b) = fixture();
        match location {
            0=>edit(&mut d,|g|g["projection"]=json!(["step:item_text"])),
            1=>edit(&mut d,|g|g["template"]["params"]=json!({"style":"step:item_text"})),
            2=>edit(&mut d,|g|g["for_each"]=json!({"over":"step:item_text","bind":"item","items":"none","max_items":{"literal":1}})),
            3=>d.policy.rules[0].when=Cond::Empty("step:item_text".into()),
            4=>d.policy.rules[0].then=serde_json::from_value(json!({"propose":{"action":"recommend","params":[{"name":"selected","value":{"ref":"step:item_text"}}]}})).unwrap(),
            _=>edit(&mut d,|g|g["backstop"]["fields"]["headline"]=json!({"text":"{{step.item_text}}"})),
        }
        assert_eq!(
            run(&d, &p, &b).unwrap_err().category,
            C::ModelOutputFlow,
            "location {location}"
        );
    }
}
#[test]
fn capability_and_request_budgets() {
    let (d, p, b) = fixture();
    for change in 0..6 {
        let mut b = b.clone();
        match change {
            0 => b.operations.clear(),
            1 => b.operations[0].max_options = 1,
            2 => {
                if let OutputKind::TextRecord {
                    max_output_bytes, ..
                } = &mut b.operations[0].output
                {
                    *max_output_bytes = 1;
                }
            }
            3 => {
                if let OutputKind::TextRecord { languages, .. } = &mut b.operations[0].output {
                    *languages = vec!["pl-PL".into()];
                }
            }
            4 => b.input_limit.max_bytes = 1,
            _ => b.operations[0].output = OutputKind::Label,
        }
        let e = run(&d, &p, &b).unwrap_err();
        assert_eq!(e.category, C::NoCapableBackend);
        assert!(!e.shortfalls[0].reasons.is_empty());
    }
    let mut d = d.clone();
    d.limits.max_semantic_requests = 1;
    assert_eq!(run(&d, &p, &b).unwrap_err().category, C::Budget);
    d.limits.on_excess = ExcessPolicy::TruncateVisible;
    assert!(run(&d, &p, &b).is_ok());
    let mut e = common::execution(rustev_contract::execution::CostPolicy::Unlimited, vec![]);
    e.steps.clear();
    e.max_attempts_per_decision = 1;
    assert_eq!(
        compile_with_templates(&d, &[b], &[], &[], Some(&e), &[p])
            .unwrap_err()
            .category,
        C::InvalidExecution
    );
}

#[test]
fn iteration_and_remaining_compile_rows() {
    let (mut d, p, b) = fixture();
    d.limits.max_semantic_requests = 8;
    input(
        &mut d,
        "candidates",
        json!({"list":{"item":{"record":{"fields":[{"name":"id","type":{"text":{"max_bytes":8}}},{"name":"name","type":{"text":{"max_bytes":12}}},{"name":"price","type":"integer"}]}},"max_items":4}}),
        false,
    );
    input(
        &mut d,
        "selected",
        json!({"list":{"item":{"text":{"max_bytes":8}},"max_items":4}}),
        false,
    );
    d.policy.rules[0].then=serde_json::from_value(json!({"propose":{"action":"recommend","params":[{"name":"selected","value":{"ref":"input:selected"}}]}})).unwrap();
    edit(&mut d, |g| {
        g["for_each"] = json!({"over":"proposal:selected","bind":"item","items":{"list":{"list":"input:candidates","id_field":"id"}},"max_items":{"literal":4}});
        g["projection"] = json!(["bind:item/name"]);
        g["carry"] = json!(["bind:item/price"]);
        g["backstop"]["fields"]["headline"] = json!({"text":"Option: {{item.name}}"});
    });
    let c = run(&d, &p, &b).unwrap();
    let PlanStepDetail::Generate(g) = &c.plan.steps[0].detail else {
        panic!()
    };
    assert_eq!(g.max_items, 4);
    assert_eq!(g.worst_case_requests, 8);
    for source in ["candidates", "selected"] {
        let mut untrusted = d.clone();
        untrusted
            .inputs
            .iter_mut()
            .find(|i| i.name == source)
            .unwrap()
            .provenance
            .push(ProvenanceClass::UserSupplied);
        let refusal = run(&untrusted, &p, &b).unwrap_err();
        assert_eq!(refusal.category, C::UnscreenedText);
        assert!(refusal.detail.contains(&format!("input:{source}")));
    }
    for bind in ["_item", "input"] {
        let mut bad = d.clone();
        edit(&mut bad, |g| g["for_each"]["bind"] = json!(bind));
        assert_eq!(
            run(&bad, &p, &b).unwrap_err().category,
            C::InvalidGeneration
        );
    }
    for source in ["{{item.name}}", "{{{item.name}}}", "{{#item.name}}"] {
        let mut bad = d.clone();
        edit(&mut bad, |g| {
            g["backstop"]["fields"]["headline"] = json!({"text":source})
        });
        assert_eq!(run(&bad, &p, &b).unwrap_err().category, C::Template);
    }
    for collision in 0..2 {
        let mut bad = d.clone();
        edit(&mut bad, |g| {
            if collision == 0 {
                g["output"]["fields"][0]["name"] = json!("price");
            } else {
                g["carry"] = json!(["bind:item/price", "input:price"]);
            }
        });
        assert_eq!(
            run(&bad, &p, &b).unwrap_err().category,
            C::InvalidGeneration
        );
    }
    let (mut d, mut p, b) = fixture();
    input(&mut d, "count", json!("integer"), true);
    p.params = vec![PromptParam {
        name: "count".into(),
        ty: PromptParamType::Integer,
    }];
    edit(&mut d, |g| {
        g["template"]["digest"] = json!(p.id().unwrap());
        g["template"]["params"] = json!({"count":"input:count"});
    });
    assert_eq!(
        run(&d, &p, &b).unwrap_err().category,
        C::UnacceptedModelValue
    );
}

#[test]
fn refusal_category_goldens() {
    for category in 22..=24 {
        let (mut d, p, b) = fixture();
        edit(&mut d, |g| match category {
            22 => {
                g["backstop"]["fields"]
                    .as_object_mut()
                    .unwrap()
                    .remove("headline");
            }
            23 => g["template"]["digest"] = json!(common::id('0')),
            _ => g["projection"] = json!(["step:item_text"]),
        });
        let r = run(&d, &p, &b).unwrap_err();
        assert_eq!(r.category as u8, category);
        let bytes = format!("{}\n{}\n{}\n", r.category as u8, r.subject, r.detail);
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(format!("tests/golden/generation-{category}.refusal"));
        if std::env::var_os("RUSTEV_BLESS").is_some() {
            std::fs::write(&path, &bytes).unwrap();
        }
        assert_eq!(std::fs::read_to_string(path).unwrap(), bytes);
    }
}

#[test]
fn generated_flow_is_refused_in_exact_semantic_threshold_and_acquisition() {
    for location in 0..4 {
        let (mut d, p, b) = fixture();
        match location {
            0=>d.steps.push(serde_json::from_value(json!({"id":"read","body":{"exact":{"op":"arith","version":1,"args":{"expr":{"ref":"step:item_text"}}}}})).unwrap()),
            1=>{
                let mut s=common::support_routing().steps.into_iter().find(|s|matches!(s.body,StepBody::Semantic(_))).unwrap();
                if let StepBody::Semantic(ref mut s)=s.body {s.project=vec!["step:item_text".into()];}
                d.steps.push(s);
            },
            2=>d.policy.rules[0].when=Cond::TopMassBelow{step:"item_text".into(),threshold:common::dec("0.5"),uncalibrated_threshold:UncalibratedThreshold::NotDeclared},
            _=>{
                let plan:Value=serde_json::from_str(include_str!("golden/acquisition-widen.plan.json")).unwrap();
                let mut s=plan["definition"]["steps"][0].clone();
                s["body"]["widen"]["base_request"]["q"]=json!({"ref":"step:item_text"});
                d.steps.push(serde_json::from_value(s).unwrap());
            },
        }
        assert_eq!(
            run(&d, &p, &b).unwrap_err().category,
            C::ModelOutputFlow,
            "location {location}"
        );
    }
}

#[test]
fn generation_fallbacks_match_capacities_and_count_attempts() {
    use rustev_contract::execution::{CostPolicy, Delay, FailureClass};
    let (d, p, b) = fixture();
    let mut fallback = b.clone();
    fallback.backend_id = "zz-fallback".into();
    if let OutputKind::TextRecord {
        max_output_bytes, ..
    } = &mut fallback.operations[0].output
    {
        *max_output_bytes += 1;
    }
    let mut e = common::execution(
        CostPolicy::Unlimited,
        vec![common::step_exec(
            "item_text",
            1,
            &[],
            Delay::None,
            &["zz-fallback"],
            &[FailureClass::Permanent],
        )],
    );
    let backends = [b, fallback];
    assert!(
        compile_with_templates(&d, &backends, &[], &[], Some(&e), std::slice::from_ref(&p)).is_ok()
    );
    e.max_attempts_per_decision = 3;
    assert_eq!(
        compile_with_templates(&d, &backends, &[], &[], Some(&e), &[p])
            .unwrap_err()
            .category,
        C::InvalidExecution
    );
}

#[test]
fn screening_refuses_untrusted_text_and_accepts_system_of_record_only() {
    for projection in ["input:message", "proposal:message"] {
        for untrusted in [false, true] {
            let (mut d, p, b) = fixture();
            input(&mut d, "message", json!({"text":{"max_bytes":20}}), false);
            if untrusted {
                d.inputs[0].provenance.push(ProvenanceClass::UserSupplied);
            }
            d.policy.rules[0].then=serde_json::from_value(json!({"propose":{"action":"recommend","params":[{"name":"message","value":{"ref":"input:message"}}]}})).unwrap();
            edit(&mut d, |g| g["projection"] = json!([projection]));
            let result = run(&d, &p, &b);
            if untrusted {
                let refusal = result.unwrap_err();
                assert_eq!(refusal.category, C::UnscreenedText);
                assert_eq!(refusal.subject, "step:item_text");
                assert!(refusal.detail.contains("input:message"));
            } else {
                assert!(result.is_ok(), "{result:?}");
            }
        }
    }
}

#[test]
fn screening_follows_nested_text_and_exact_step_lineage() {
    for projection in ["input:records", "step:first"] {
        let (mut d, p, b) = fixture();
        input(
            &mut d,
            "records",
            json!({"list":{"item":{"record":{"fields":[{"name":"message","type":{"text":{"max_bytes":20}}}]}},"max_items":2}}),
            false,
        );
        d.inputs[0]
            .provenance
            .push(ProvenanceClass::AuthenticatedAppField);
        d.steps.push(serde_json::from_value(json!({"id":"first","body":{"exact":{"op":"filter_with_reasons","version":1,"args":{"list":"input:records","id_field":"message","rules":[]}}}})).unwrap());
        edit(&mut d, |g| g["projection"] = json!([projection]));
        let refusal = run(&d, &p, &b).unwrap_err();
        assert_eq!(refusal.category, C::UnscreenedText);
        assert!(refusal.detail.contains("input:records"));
    }
}

#[test]
fn backend_binding_ids_are_literals_even_when_they_resemble_step_references() {
    for backend_id in ["item_text", "step:item_text"] {
        let (mut d, p, mut b) = fixture();
        b.backend_id = backend_id.into();
        edit(&mut d, |g| {
            g["backend"]["binding"] = json!({"backend": backend_id});
        });
        let compiled = run(&d, &p, &b).unwrap();
        let PlanStepDetail::Generate(binding) = &compiled.plan.steps[0].detail else {
            panic!("expected generate binding");
        };
        assert_eq!(binding.backend_id, backend_id);
    }
}

#[test]
fn semantic_step_cannot_supply_a_backstop_path() {
    let (mut d, p, b) = fixture();
    d.steps.push(StepDecl {
        id: "model".into(),
        body: StepBody::Semantic(common::semantic(
            Operation::Classify,
            "label",
            "Choose",
            &["a", "b"],
            RequiredKind::Label,
            &[],
        )),
    });
    d.policy.on_unresolved.push(serde_json::from_value(json!({"target":"step:model","reasons":"any","action":{"escalate":{"reason":"missing"}}})).unwrap());
    let source = "Answer: {{step.model}}";
    edit(&mut d, |g| {
        g["backstop"]["fields"]["headline"] = json!({"text":source});
    });
    let refusal = run(&d, &p, &b).unwrap_err();
    assert_eq!(refusal.category, C::Template, "{refusal:?}");
    assert!(refusal.detail.contains("NotExact"), "{refusal:?}");
}

#[test]
fn screened_generation_admission_and_budget_include_input_screening() {
    let (mut d, p, b) = fixture();
    let screen = generation_screening::configure(&mut d, &b, "fail_closed");
    let backends = [b, screen];
    let compile = |d: &Definition| {
        compile_with_templates(d, &backends, &[], &[], None, std::slice::from_ref(&p))
    };
    let c = compile(&d).unwrap();
    assert!(
        c.plan
            .order
            .iter()
            .position(|s| s == "screen:message:0")
            .unwrap()
            < c.plan.order.iter().position(|s| s == "item_text").unwrap()
    );
    assert_eq!(Compiled::load(&c.plan, &backends, &[]).unwrap().id, c.id);
    d.limits.max_semantic_requests = 2;
    assert_eq!(compile(&d).unwrap_err().category, C::Budget);
}

#[test]
fn generation_template_parameters_require_screening_even_without_projection() {
    let (mut d, mut p, b) = fixture();
    let screen = generation_screening::configure(&mut d, &b, "fail_closed");
    p.instructions = "Describe {{param.message}}".into();
    p.params = serde_json::from_value(json!([{"name":"message","type":{"text":{"max_bytes":32}}}]))
        .unwrap();
    edit(&mut d, |g| {
        g["projection"] = json!([]);
        g["template"]["params"] = json!({"message":"input:message"});
        g["template"]["digest"] = json!(p.id().unwrap());
    });
    let backends = [b, screen];
    let compile = |d: &Definition| {
        compile_with_templates(d, &backends, &[], &[], None, std::slice::from_ref(&p))
    };
    // Screening coverage does not relax the literal-only text parameter rule.
    assert_eq!(compile(&d).unwrap_err().category, C::Template);
    d.screening = None;
    assert_eq!(compile(&d).unwrap_err().category, C::UnscreenedText);
}

#[path = "common/output_screening.rs"]
mod output_screening;
#[test]
fn output_screening_admission_binding_and_request_budget() {
    let (mut d, p, mut b) = fixture();
    output_screening::configure(&mut d, &mut b);
    let c = run(&d, &p, &b).unwrap();
    let PlanStepDetail::Generate(g) = &c.plan.steps[0].detail else {
        panic!()
    };
    assert_eq!(g.worst_case_requests, 4);
    assert_eq!(g.output_screener.as_ref().unwrap().backend_id, b.backend_id);
    Compiled::load(&c.plan, &[b.clone()], &[]).unwrap();
    d.limits.max_semantic_requests = 3;
    assert_eq!(run(&d, &p, &b).unwrap_err().category, C::Budget);
    d.limits.max_semantic_requests = 4;
    b.operations
        .last_mut()
        .unwrap()
        .screen
        .as_mut()
        .unwrap()
        .max_text_bytes = 399;
    assert_eq!(run(&d, &p, &b).unwrap_err().category, C::NoCapableBackend);
    b.operations.pop();
    assert_eq!(run(&d, &p, &b).unwrap_err().category, C::NoCapableBackend);
}

#[test]
fn selection_generation_reads_are_refused_at_compile_time() {
    for proposal in [false, true] {
        for projection in [false, true] {
            let (mut generation, mut prompt, mut backend) = fixture();
            let (rank, _) = common::rank::fixture();
            let mut d = common::lodging();
            d.schema = "rustev.definition/2".into();
            d.policy = rank.policy;
            let mut selection = rank.steps[2].clone();
            let StepBody::Select(select) = &mut selection.body else {
                panic!()
            };
            select.from = "step:ranking".into();
            select.backfill = rustev_contract::ranking::Backfill::From {
                from: "step:shortlist".into(),
                exclude_selected: true,
            };
            d.steps.push(selection);
            d.policy.on_unresolved.push(serde_json::from_value(json!({"target":"step:chosen","reasons":"any","action":{"escalate":{"reason":"missing"}}})).unwrap());
            backend.backend_id = "generation".into();
            if let OutcomeDecl::Propose { params, .. } = &mut d.policy.rules[0].then {
                params.push(ParamDecl {
                    name: "selected".into(),
                    value: ParamSource::Ref("step:chosen".into()),
                });
            }
            let reference = if proposal {
                "proposal:selected"
            } else {
                "step:chosen"
            };
            let StepBody::Generate(g) = &mut generation.steps[0].body else {
                panic!()
            };
            if projection {
                g.projection = vec![reference.into()];
            } else {
                prompt.params = vec![PromptParam {
                    name: "selected".into(),
                    ty: PromptParamType::Integer,
                }];
                prompt.instructions = "Selected: {{param.selected}}".into();
                g.template.digest = prompt.id().unwrap();
                g.template.params.insert(
                    "selected".into(),
                    TemplateBinding::Reference(reference.into()),
                );
            }
            d.steps.extend(generation.steps);
            let mut backends = common::descriptors();
            backends.push(backend);
            let error =
                compile_with_templates(&d, &backends, &[], &[], None, &[prompt]).unwrap_err();
            assert_eq!(
                error.category,
                if projection && !proposal {
                    C::KindMismatch
                } else {
                    C::Template
                },
                "{error:?}"
            );
        }
    }
}

/// Spec 037 3.3.2 and 3.3.3: item data never enters the instructions, so a
/// parameter binds to a literal or an exact `input:`, `step:` or `proposal:`
/// value and never through the step's bind, whatever the value's type.
#[test]
fn a_template_parameter_never_binds_to_item_data() {
    let kind = json!({"enum":{"options":["warm","plain"]}});
    let (mut d, mut p, b) = fixture();
    d.limits.max_semantic_requests = 8;
    input(&mut d, "style", kind.clone(), false);
    input(
        &mut d,
        "candidates",
        json!({"list":{"item":{"record":{"fields":[{"name":"id","type":{"text":{"max_bytes":8}}},{"name":"kind","type":kind},{"name":"count","type":"integer"}]}},"max_items":4}}),
        false,
    );
    input(
        &mut d,
        "ids",
        json!({"list":{"item":{"text":{"max_bytes":8}},"max_items":4}}),
        false,
    );
    d.policy.rules[0].then = serde_json::from_value(json!({"propose":{"action":"recommend","params":[{"name":"selected","value":{"ref":"input:ids"}},{"name":"style","value":{"ref":"input:style"}}]}})).unwrap();
    edit(&mut d, |g| {
        g["for_each"] = json!({"over":"proposal:selected","bind":"item","items":{"list":{"list":"input:candidates","id_field":"id"}},"max_items":{"literal":4}});
        g["projection"] = json!(["bind:item/kind"]);
    });
    for (ty, reference, accepted) in [
        (&kind, "input:style", true),
        (&kind, "proposal:style", true),
        (&kind, "bind:item/kind", false),
        (&json!("integer"), "bind:item/count", false),
    ] {
        let mut d = d.clone();
        p.instructions = "{{param.style}}".into();
        p.params = serde_json::from_value(json!([{"name":"style","type":ty}])).unwrap();
        edit(&mut d, |g| {
            g["template"]["digest"] = json!(p.id().unwrap());
            g["template"]["params"] = json!({"style": reference});
        });
        let got = run(&d, &p, &b);
        if accepted {
            assert!(got.is_ok(), "{reference}: {got:?}");
        } else {
            let e = got.unwrap_err();
            assert_eq!(e.category, C::Template, "{reference}: {e}");
            assert_eq!(e.detail, "template parameter style binds to item data");
        }
    }
}

/// Spec 044, increment 5 part e: a decision-result cache over a generation
/// step compiles, its step outside the closure with no volatile source
/// (3.6.2), and is part of `PlanId`.
#[test]
fn a_decision_cache_over_generation_steps_compiles() {
    use rustev_contract::execution::ExecutionPolicy;
    let (d, p, b) = fixture();
    let policy: ExecutionPolicy = serde_json::from_value(json!({
        "schema": rustev_contract::schema::EXECUTION,
        "max_attempts_per_decision": 1000, "cost": "unlimited", "steps": [],
        "optimization": {
            "key_schema_version": 1, "cache_namespace_version": 1,
            "admission": "refuse", "expiry": "injected_runtime_time",
            "decision_cache": {
                "tiers": ["memory"], "max_entry_bytes": 4096, "max_entries": 8,
                "ttl_ms": 60000, "volatile": [], "key_dimensions": [],
                "on_refresh_failure": "unresolved"
            }
        }
    }))
    .unwrap();
    let compile = |policy| {
        compile_with_templates(
            &d,
            std::slice::from_ref(&b),
            &[],
            &[],
            policy,
            std::slice::from_ref(&p),
        )
    };
    let cached = compile(Some(&policy)).unwrap();
    let rustev_contract::plan::PlanExecution::Declared(e) = &cached.plan.execution else {
        panic!("a declared policy");
    };
    assert!(
        e.decision_cache
            .as_ref()
            .unwrap()
            .refresh_closure
            .is_empty()
    );
    assert_ne!(cached.id, compile(None).unwrap().id);
}

/// Output screening has one bound screener and no runtime fallback, so the
/// checks at binding are the only ones needed (specs 035 3.5.4, 078 3.8).
#[test]
fn output_screening_takes_no_fallback_and_checks_the_screener_it_binds() {
    use rustev_contract::descriptor::InputExcess;
    use rustev_contract::execution::*;
    let (mut d, p, mut b) = fixture();
    output_screening::configure(&mut d, &mut b);
    let id = d.steps[0].id.clone();

    // A screener that truncates or states no text unit never binds. The text
    // limit is covered by the test above.
    let mut truncates = b.clone();
    truncates.input_limit.on_excess = InputExcess::TruncateEnd;
    let mut no_unit = b.clone();
    no_unit
        .operations
        .last_mut()
        .unwrap()
        .screen
        .as_mut()
        .unwrap()
        .text_unit_bytes = 0;
    for bad in [&truncates, &no_unit] {
        assert_eq!(run(&d, &p, bad).unwrap_err().category, C::NoCapableBackend);
    }

    // A second backend that generates, and screens fewer bytes than needed.
    let mut other = b.clone();
    other.backend_id = "zz-other".into();
    other
        .operations
        .last_mut()
        .unwrap()
        .screen
        .as_mut()
        .unwrap()
        .max_text_bytes = 1;
    let backends = [b.clone(), other];
    let with = |step: &str| {
        let policy = common::execution(
            CostPolicy::Unlimited,
            vec![common::step_exec(
                step,
                1,
                &[],
                Delay::None,
                &["zz-other"],
                &[FailureClass::Overloaded],
            )],
        );
        compile_with_templates(
            &d,
            &backends,
            &[],
            &[],
            Some(&policy),
            std::slice::from_ref(&p),
        )
    };
    // No execution entry can name the output screening of a field.
    for field in ["headline", "why"] {
        let r = with(&output_screen_step(&id, field)).unwrap_err();
        assert_eq!(r.category, C::InvalidExecution, "{r}");
        assert!(r.shortfalls.is_empty(), "{r}");
    }
    // A fallback of the generation step leaves the screener as bound.
    let c = with(&id).unwrap();
    let PlanStepDetail::Generate(g) = &c.plan.steps[0].detail else {
        panic!()
    };
    assert_eq!(g.output_screener.as_ref().unwrap().backend_id, b.backend_id);
}

/// Item text over `proposal:selected`, joined to `input:candidates`.
fn over_candidates() -> (Definition, PromptTemplate, BackendDescriptor) {
    let (mut d, p, b) = fixture();
    d.limits.max_semantic_requests = 8;
    let item = json!({"record":{"fields":[{"name":"id","type":{"text":{"max_bytes":8}}},{"name":"name","type":{"text":{"max_bytes":12}}}]}});
    input(
        &mut d,
        "candidates",
        json!({"list":{"item":item,"max_items":4}}),
        false,
    );
    input(
        &mut d,
        "ids",
        json!({"list":{"item":{"text":{"max_bytes":8}},"max_items":4}}),
        false,
    );
    d.policy.rules[0].then = propose(
        "recommend",
        json!([{"name":"selected","value":{"ref":"input:ids"}}]),
    );
    edit(&mut d, |g| {
        g["for_each"] = json!({"over":"proposal:selected","bind":"item","items":{"list":{"list":"input:candidates","id_field":"id"}},"max_items":{"literal":4}});
        g["projection"] = json!(["bind:item/name"]);
    });
    (d, p, b)
}
fn propose(action: &str, params: Value) -> OutcomeDecl {
    serde_json::from_value(json!({"propose":{"action":action,"params":params}})).unwrap()
}

/// Spec 037 3.2: `carry` copies exact references only.
#[test]
fn carry_refuses_a_model_derived_reference() {
    let compile = |model| {
        let (mut d, p, b) = fixture();
        input(&mut d, "score", json!("integer"), model);
        edit(&mut d, |g| g["carry"] = json!(["input:score"]));
        run(&d, &p, &b)
    };
    assert!(compile(false).is_ok());
    let e = compile(true).unwrap_err();
    assert_eq!(e.category, C::InvalidGeneration, "{e}");
    assert_eq!(e.detail, "carry input:score is not exact-derived");
}

/// Spec 037 3.9.1: with nothing carried, a generated field still may not take
/// the name of an input, a step, a proposal parameter or a projected value.
#[test]
fn a_generated_field_may_not_reuse_an_owned_name() {
    for (name, owned) in [
        ("caption", false),
        ("candidates", true),
        ("first", true),
        ("selected", true),
        ("name", true),
    ] {
        let (mut d, p, b) = over_candidates();
        d.steps.push(serde_json::from_value(json!({"id":"first","body":{"exact":{"op":"filter_with_reasons","version":1,"args":{"list":"input:candidates","id_field":"id","rules":[]}}}})).unwrap());
        edit(&mut d, |g| {
            g["output"]["fields"][0]["name"] = json!(name);
            g["backstop"]["fields"] =
                json!({name:{"text":"An option"},"why":{"text":"A useful choice."}});
        });
        let got = run(&d, &p, &b);
        if owned {
            let e = got.unwrap_err();
            assert_eq!(e.category, C::InvalidGeneration, "{name}: {e}");
            assert_eq!(e.detail, format!("field {name} collides with context"));
        } else {
            assert!(got.is_ok(), "{name}: {got:?}");
        }
    }
}

/// Spec 037 3.2: `proposal:<param>` is read only when every matching outcome
/// has it. An outcome that does not match is free.
#[test]
fn an_iterated_parameter_is_in_every_matching_outcome() {
    let with = json!([{"name":"selected","value":{"ref":"input:ids"}}]);
    for (action, params, accepted) in [
        ("recommend", with, true),
        ("recommend", json!([]), false),
        ("other", json!([]), true),
    ] {
        let (mut d, p, b) = over_candidates();
        let mut last = d.policy.rules[0].clone();
        last.id = "last".into();
        last.then = propose(action, params);
        d.policy.rules[0].when = Cond::Empty("input:ids".into());
        d.policy.rules.push(last);
        let got = run(&d, &p, &b);
        if accepted {
            assert!(got.is_ok(), "{action}: {got:?}");
        } else {
            let e = got.unwrap_err();
            assert_eq!(e.category, C::InvalidGeneration, "{e}");
            assert!(e.detail.contains("every matching outcome"), "{e}");
        }
    }
}

/// Spec 037 3.17.2: the backend meets the declared determinism and artifact.
#[test]
fn a_backend_below_the_declared_determinism_or_artifact_is_refused() {
    let own = fixture().2.artifact;
    for (key, wanted, short) in [
        ("min_determinism", json!("tolerance"), None),
        ("min_determinism", json!("bitwise"), Some("Determinism")),
        ("artifact", json!({"pinned": own}), None),
        (
            "artifact",
            json!({"pinned": common::artifact('b')}),
            Some("ArtifactPin"),
        ),
    ] {
        let (mut d, p, mut b) = fixture();
        b.determinism = Determinism::Tolerance;
        edit(&mut d, |g| g["backend"][key] = wanted.clone());
        let got = run(&d, &p, &b);
        let Some(short) = short else {
            assert!(got.is_ok(), "{wanted}: {got:?}");
            continue;
        };
        let e = got.unwrap_err();
        assert_eq!(e.category, C::NoCapableBackend);
        let reasons = &e.shortfalls[0].reasons;
        assert_eq!(reasons.len(), 1, "{e:?}");
        assert!(format!("{:?}", reasons[0]).starts_with(short), "{e:?}");
    }
}

/// Spec 037 3.3.4: the bindings are exactly the template's parameters.
#[test]
fn missing_and_extra_template_bindings_are_refused() {
    let style = json!({"literal":{"text":"brief"}});
    for (declared, bound, accepted) in [
        (true, json!({"style": style}), true),
        (true, json!({}), false),
        (true, json!({"style": style, "extra": style}), false),
        (false, json!({"style": style}), false),
        (false, json!({}), true),
    ] {
        let (mut d, mut p, b) = fixture();
        if declared {
            p.params = vec![PromptParam {
                name: "style".into(),
                ty: PromptParamType::Text { max_bytes: 30 },
            }];
        }
        edit(&mut d, |g| {
            g["template"]["digest"] = json!(p.id().unwrap());
            g["template"]["params"] = bound.clone();
        });
        let got = run(&d, &p, &b);
        if accepted {
            assert!(got.is_ok(), "{bound}: {got:?}");
        } else {
            let e = got.unwrap_err();
            assert_eq!(e.category, C::Template, "{bound}: {e}");
            assert_eq!(e.detail, "missing or extra template parameters");
        }
    }
}
