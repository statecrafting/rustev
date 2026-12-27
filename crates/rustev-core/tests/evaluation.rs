//! Evidence validation, supplied outputs and the evaluation protocol
//! (spec 002, 3.5, 3.7 and 3.10), with negative controls.

mod common;

use common::*;
use rustev_contract::definition::{
    CmpOp, Cond, Definition, Expr, Freshness, HandlerAction, Operation, OutcomeDecl, Predicate,
    ProvenanceClass as P, ReasonKind, ReasonSet, RequiredKind, TypeDecl,
};
use rustev_contract::descriptor::{InputExcess, InputLimit};
use rustev_contract::judgment::{Derivation, OutValue, Outcome, Unresolved};
use rustev_contract::output::RawOutput;
use rustev_contract::schema;
use rustev_core::builder::{DefinitionBuilder, e, out, ty};
use rustev_core::compile;
use rustev_core::evaluate::{Evaluation, StartError, Supplied, SupplyError};
use rustev_core::ops::{Arith, FieldPresence, OpArgs};
use serde_json::json;

fn support() -> rustev_core::Compiled {
    compile(
        &support_routing(),
        &descriptors(),
        &[topic_calibration("1.5")],
    )
    .unwrap()
}

fn billing() -> Supplied {
    Supplied::Output(logits(&[
        ("billing", 4.0),
        ("integration_defect", 0.0),
        ("account_access", 0.0),
        ("other", 0.0),
    ]))
}

fn finish_support(
    c: &rustev_core::Compiled,
    s: &rustev_contract::snapshot::Snapshot,
) -> rustev_contract::judgment::Judgment {
    let mut ev = Evaluation::start(c, s, ts(NOW)).unwrap();
    for r in ev.pending() {
        let v = match r.step.as_str() {
            "topic" => billing(),
            "frustration" => Supplied::Output(logits(&[
                ("calm", 1.0),
                ("frustrated", 0.0),
                ("very_angry", 0.0),
            ])),
            _ => Supplied::Output(logits(&[("false", 1.0), ("true", 0.0)])),
        };
        ev.supply(&r.step, &r.instance, v).unwrap();
    }
    ev.finish("d").unwrap().0
}

#[test]
fn conflicting_accepted_entries_are_conflict() {
    let c = support();
    let mut s = support_snapshot("pro", &[], 60_000);
    s.entries.push(entry(
        "account.tier",
        json!("enterprise"),
        P::AuthenticatedAppField,
        NOW - HOUR,
    ));
    let j = finish_support(&c, &s);
    assert_eq!(
        j.outcome,
        Outcome::Unresolved(Unresolved::Conflict {
            facts: vec!["account.tier".into()]
        })
    );
    // Negative control: a disagreeing entry of a non-accepted class is ignored.
    let mut s = support_snapshot("pro", &[], 60_000);
    s.entries.push(entry(
        "account.tier",
        json!("enterprise"),
        P::UserSupplied,
        NOW - HOUR,
    ));
    assert!(matches!(
        finish_support(&c, &s).outcome,
        Outcome::Propose { .. }
    ));
    // Two agreeing sources are not a conflict.
    let mut s = support_snapshot("pro", &[], 60_000);
    s.entries.push(entry(
        "account.tier",
        json!("pro"),
        P::AuthenticatedAppField,
        NOW - 2 * HOUR,
    ));
    assert!(matches!(
        finish_support(&c, &s).outcome,
        Outcome::Propose { .. }
    ));
}

#[test]
fn missing_wrong_provenance_future_and_ill_typed_evidence() {
    let c = support();
    let tier = |v: serde_json::Value, p: P, at: i64| {
        let mut s = support_snapshot("pro", &[], 60_000);
        s.entries.retain(|e| e.field != "account.tier");
        s.entries.push(entry("account.tier", v, p, at));
        finish_support(&c, &s).outcome
    };
    let missing = Outcome::Unresolved(Unresolved::MissingEvidence {
        fields: vec!["account.tier".into()],
    });
    assert_eq!(
        tier(json!("pro"), P::UserSupplied, NOW - HOUR),
        missing,
        "wrong provenance is missing evidence"
    );
    assert!(
        matches!(
            tier(json!("pro"), P::AuthenticatedAppField, NOW + 1),
            Outcome::Unresolved(Unresolved::InvalidInput { .. })
        ),
        "future as_of"
    );
    assert!(
        matches!(
            tier(json!("gold"), P::AuthenticatedAppField, NOW - HOUR),
            Outcome::Unresolved(Unresolved::InvalidInput { .. })
        ),
        "undeclared option"
    );
    assert!(
        matches!(
            tier(json!(1), P::AuthenticatedAppField, NOW - HOUR),
            Outcome::Unresolved(Unresolved::InvalidInput { .. })
        ),
        "wrong type"
    );
    assert!(
        matches!(
            tier(json!("pro"), P::AuthenticatedAppField, NOW - DAY - 1),
            Outcome::Unresolved(Unresolved::StaleEvidence { .. })
        ),
        "stale"
    );
    assert!(
        matches!(
            tier(json!("pro"), P::AuthenticatedAppField, NOW - DAY),
            Outcome::Propose { .. }
        ),
        "exactly max age is fresh"
    );
    // Entirely absent.
    let mut s = support_snapshot("pro", &[], 60_000);
    s.entries.retain(|e| e.field != "account.tier");
    assert_eq!(finish_support(&c, &s).outcome, missing);
}

#[test]
fn a_future_dated_event_inside_the_list_is_invalid_input() {
    let c = support();
    let s = support_snapshot("pro", &[-1], 60_000); // an event one hour in the future
    let j = finish_support(&c, &s);
    assert!(
        matches!(j.outcome, Outcome::Unresolved(Unresolved::InvalidInput { ref fields, .. }) if fields == &vec!["payments.events".to_string()])
    );
}

#[test]
fn undeclared_fields_and_fractional_snapshots_do_not_start() {
    let c = support();
    let mut s = support_snapshot("pro", &[], 60_000);
    s.entries
        .push(entry("surprise", json!(1), P::UserSupplied, NOW));
    assert!(matches!(
        Evaluation::start(&c, &s, ts(NOW)),
        Err(StartError::UndeclaredField(_))
    ));
    let mut s = support_snapshot("pro", &[], 60_000);
    s.entries[0].value = json!(1.5);
    assert!(matches!(
        Evaluation::start(&c, &s, ts(NOW)),
        Err(StartError::NotCanonical(_))
    ));
    let mut s = support_snapshot("pro", &[], 60_000);
    s.schema = schema::PLAN.into();
    assert!(matches!(
        Evaluation::start(&c, &s, ts(NOW)),
        Err(StartError::Schema(_))
    ));
}

#[test]
fn invalid_supplied_outputs_are_invalid_backend_output() {
    let c = support();
    let s = support_snapshot("pro", &[], 60_000);
    let bad_topics = [
        logits(&[
            ("billing", f64::NAN),
            ("integration_defect", 0.0),
            ("account_access", 0.0),
            ("other", 0.0),
        ]),
        logits(&[
            ("billing", f64::INFINITY),
            ("integration_defect", 0.0),
            ("account_access", 0.0),
            ("other", 0.0),
        ]),
        logits(&[
            ("billing", 1.0),
            ("integration_defect", 0.0),
            ("account_access", 0.0),
        ]),
        logits(&[
            ("billing", 1.0),
            ("integration_defect", 0.0),
            ("account_access", 0.0),
            ("other", 0.0),
            ("sales", 0.0),
        ]),
        RawOutput::Label("billing".into()),
        dist(&[
            ("billing", 1.0),
            ("integration_defect", 0.0),
            ("account_access", 0.0),
            ("other", 0.0),
        ]),
    ];
    for bad in bad_topics {
        let mut ev = Evaluation::start(&c, &s, ts(NOW)).unwrap();
        for r in ev.pending() {
            let v = if r.step == "topic" {
                Supplied::Output(bad.clone())
            } else {
                Supplied::Output(logits(&[("false", 0.0), ("true", 0.0)]))
            };
            let v = if r.step == "frustration" {
                Supplied::Output(logits(&[
                    ("calm", 0.0),
                    ("frustrated", 0.0),
                    ("very_angry", 0.0),
                ]))
            } else {
                v
            };
            ev.supply(&r.step, &r.instance, v).unwrap();
        }
        let (j, evidence) = ev.finish("d").unwrap();
        assert_eq!(
            j.outcome,
            Outcome::Escalate {
                reason: "ambiguous-topic".into()
            },
            "{bad:?}"
        );
        let topic = evidence.steps.iter().find(|x| x.step == "topic").unwrap();
        assert!(
            matches!(
                &topic.status,
                rustev_contract::evidence::StepStatus::Unresolved(
                    Unresolved::InvalidBackendOutput { .. }
                )
            ),
            "{bad:?}"
        );
    }
}

/// A small plan whose proposition is bound to a backend returning
/// distributions, to test distribution validation directly.
fn proposition_plan() -> rustev_core::Compiled {
    let mut backend = label_only();
    backend.backend_id = "synthetic-distribution".into();
    backend.operations = vec![common::support(
        Operation::Proposition,
        rustev_contract::descriptor::OutputKind::Distribution,
        2,
    )];
    backend.input_limit = InputLimit {
        max_bytes: 65_536,
        on_excess: InputExcess::Refuse,
    };
    let def = DefinitionBuilder::new("mini", "0.1.0", "tests")
        .input(
            "text",
            ty::text(64),
            &[P::UserSupplied],
            Freshness::NotRequired,
        )
        .semantic(
            "claim",
            semantic(
                Operation::Proposition,
                "t",
                "q",
                &["false", "true"],
                RequiredKind::Distribution,
                &["input:text"],
            ),
        )
        .on_unresolved("step:claim", ReasonSet::Any, HandlerAction::Propagate)
        .rule(
            "yes",
            Cond::MassAtLeast {
                step: "claim".into(),
                option: "true".into(),
                threshold: e::decimal("0.5"),
                uncalibrated_threshold:
                    rustev_contract::definition::UncalibratedThreshold::Declared {
                        reason: "test".into(),
                    },
            },
            out::propose("yes", &[]),
        )
        .rule("no", Cond::Always, out::propose("no", &[]))
        .limits(limits(1))
        .build()
        .unwrap();
    compile(&def, &[backend], &[]).unwrap()
}

fn run_proposition(output: Supplied) -> Outcome {
    let c = proposition_plan();
    let s = snapshot(vec![entry("text", json!("x"), P::UserSupplied, NOW)]);
    let mut ev = Evaluation::start(&c, &s, ts(NOW)).unwrap();
    ev.supply("claim", &[], output).unwrap();
    ev.finish("d").unwrap().0.outcome
}

#[test]
fn distributions_are_validated_exactly() {
    let invalid = |v: &[(&str, f64)]| {
        matches!(
            run_proposition(Supplied::Output(dist(v))),
            Outcome::Unresolved(Unresolved::InvalidBackendOutput { .. })
        )
    };
    assert!(invalid(&[("false", f64::NAN), ("true", 1.0)]));
    assert!(invalid(&[("false", -0.25), ("true", 1.25)]));
    assert!(invalid(&[("true", 1.0)]));
    assert!(invalid(&[("false", 0.0), ("true", 1.0), ("maybe", 0.0)]));
    assert!(invalid(&[("false", 0.5), ("true", 0.51)]));
    // Negative controls.
    assert_eq!(
        run_proposition(Supplied::Output(dist(&[("false", 0.25), ("true", 0.75)]))),
        Outcome::Propose {
            action: "yes".into(),
            params: Default::default()
        }
    );
    assert_eq!(
        run_proposition(Supplied::Output(dist(&[("false", 0.75), ("true", 0.25)]))),
        Outcome::Propose {
            action: "no".into(),
            params: Default::default()
        }
    );
    // Exactly at the threshold counts as at least.
    assert_eq!(
        run_proposition(Supplied::Output(dist(&[("false", 0.5), ("true", 0.5)]))),
        Outcome::Propose {
            action: "yes".into(),
            params: Default::default()
        }
    );
}

#[test]
fn the_supply_protocol_refuses_misuse() {
    let c = support();
    let s = support_snapshot("pro", &[], 60_000);
    let mut ev = Evaluation::start(&c, &s, ts(NOW)).unwrap();
    assert!(matches!(
        ev.supply("nope", &[], billing()),
        Err(SupplyError::NotPending { .. })
    ));
    assert_eq!(
        ev.supply(
            "topic",
            &[],
            Supplied::Failed(Unresolved::MissingEvidence { fields: vec![] })
        ),
        Err(SupplyError::NotARuntimeReason(ReasonKind::MissingEvidence))
    );
    ev.supply("topic", &[], billing()).unwrap();
    assert!(
        matches!(
            ev.supply("topic", &[], billing()),
            Err(SupplyError::NotPending { .. })
        ),
        "twice"
    );
    let pending = ev.pending().len();
    assert_eq!(pending, 2);
    assert_eq!(ev.finish("d").err().map(|n| n.pending), Some(2));
}

#[test]
fn an_output_from_another_artifact_is_invalid() {
    let c = support();
    let s = support_snapshot("pro", &[], 60_000);
    let mut ev = Evaluation::start(&c, &s, ts(NOW)).unwrap();
    let doc = rustev_contract::output::BackendOutputDoc {
        schema: schema::BACKEND_OUTPUT.into(),
        step: "topic".into(),
        instance: vec![],
        artifact: artifact('b'),
        output: logits(&[
            ("billing", 4.0),
            ("integration_defect", 0.0),
            ("account_access", 0.0),
            ("other", 0.0),
        ]),
    };
    ev.supply_doc(&doc).unwrap();
    for r in ev.pending() {
        let v = if r.step == "frustration" {
            logits(&[("calm", 0.0), ("frustrated", 0.0), ("very_angry", 0.0)])
        } else {
            logits(&[("false", 0.0), ("true", 0.0)])
        };
        ev.supply(&r.step, &r.instance, Supplied::Output(v))
            .unwrap();
    }
    assert_eq!(
        ev.finish("d").unwrap().0.outcome,
        Outcome::Escalate {
            reason: "ambiguous-topic".into()
        }
    );
}

#[test]
fn projections_are_canonical_and_carry_only_declared_values() {
    let c = support();
    let s = support_snapshot("pro", &[5], 60_000);
    let ev = Evaluation::start(&c, &s, ts(NOW)).unwrap();
    let topic = ev
        .pending()
        .into_iter()
        .find(|r| r.step == "topic")
        .unwrap();
    let v: serde_json::Value = serde_json::from_slice(&topic.projection).unwrap();
    assert_eq!(
        rustev_contract::canonical::canonical_value_bytes(&v).unwrap(),
        topic.projection
    );
    assert_eq!(
        v["values"].as_object().unwrap().keys().collect::<Vec<_>>(),
        vec!["input:ticket.message"]
    );
    assert!(
        !String::from_utf8(topic.projection.clone())
            .unwrap()
            .contains("payments"),
        "no undeclared input leaks"
    );
}

/// A plan with one exact arithmetic step over two decimal inputs.
fn arith_plan() -> rustev_core::Compiled {
    let def: Definition = DefinitionBuilder::new("arith", "0.1.0", "tests")
        .input(
            "a",
            TypeDecl::Decimal,
            &[P::SystemOfRecord],
            Freshness::NotRequired,
        )
        .input(
            "b",
            TypeDecl::Decimal,
            &[P::ModelDerived],
            Freshness::NotRequired,
        )
        .exact(
            "product",
            OpArgs::Arith(Arith {
                expr: rustev_contract::definition::Expr::Mul {
                    left: Box::new(e::r("input:a")),
                    right: Box::new(e::r("input:b")),
                },
            }),
        )
        .exact(
            "half",
            OpArgs::Arith(Arith {
                expr: rustev_contract::definition::Expr::Div {
                    left: Box::new(e::r("input:a")),
                    right: Box::new(e::dec("2")),
                },
            }),
        )
        .on_unresolved("step:product", ReasonSet::Any, HandlerAction::Propagate)
        .on_unresolved("step:half", ReasonSet::Any, HandlerAction::Propagate)
        .rule(
            "r",
            Cond::Exact(e::cmp(e::r("step:half"), CmpOp::Ge, e::dec("0"))),
            out::propose(
                "p",
                &[
                    ("product", out::from("step:product")),
                    ("half", out::from("step:half")),
                ],
            ),
        )
        .rule("s", Cond::Always, out::propose("q", &[]))
        .limits(limits(0))
        .build()
        .unwrap();
    compile(&def, &[], &[]).unwrap()
}

fn run_arith(a: &str, b: &str, b_class: P) -> rustev_contract::judgment::Judgment {
    let c = arith_plan();
    let s = snapshot(vec![
        entry("a", json!(a), P::SystemOfRecord, NOW),
        entry("b", json!(b), b_class, NOW),
    ]);
    Evaluation::start(&c, &s, ts(NOW))
        .unwrap()
        .finish("d")
        .unwrap()
        .0
}

#[test]
fn decimal_overflow_and_rounding_are_explicit() {
    let j = run_arith("0.000000005", "1", P::ModelDerived);
    let Outcome::Propose { params, .. } = &j.outcome else {
        panic!("{j:?}")
    };
    // 0.000000005 / 2 = 0.0000000025: a tie at 10^-9, half-even gives 0.000000002.
    assert_eq!(params["half"], OutValue::Decimal(dec("0.000000002")));
    let j = run_arith("0.000000007", "1", P::ModelDerived);
    let Outcome::Propose { params, .. } = &j.outcome else {
        panic!()
    };
    assert_eq!(
        params["half"],
        OutValue::Decimal(dec("0.000000004")),
        "0.0000000035 rounds to even 4"
    );
    // Overflow is invalid_input naming the inputs, never a wrapped value.
    let big = "100000000000000000000000000000";
    let j = run_arith(big, big, P::ModelDerived);
    assert!(
        matches!(&j.outcome, Outcome::Unresolved(Unresolved::InvalidInput { fields, .. }) if fields == &vec!["a".to_string(), "b".to_string()]),
        "{j:?}"
    );
}

#[test]
fn derivation_follows_input_provenance() {
    let c = arith_plan();
    // `half` reads only a system-of-record input: exact-derived. `product`
    // reads a model-derived input: mixed-derived.
    let d = |id: &str| c.plan.steps.iter().find(|s| s.id == id).unwrap().derivation;
    assert_eq!(d("half"), Derivation::ExactDerived);
    assert_eq!(d("product"), Derivation::MixedDerived);
    let j = run_arith("4", "2", P::ModelDerived);
    assert_eq!(j.derivation, Derivation::MixedDerived);
    assert_eq!(j.lineage.inputs, vec!["a".to_string(), "b".to_string()]);
}

#[test]
fn input_checks_apply_in_order_and_the_newest_entry_sets_the_age() {
    // Spec 002, 3.7.3: conflict, future, missing, type, then freshness.
    let c = support();
    let outcome = |entries: &[(&str, i64)]| {
        let mut s = support_snapshot("pro", &[], 60_000);
        s.entries.retain(|e| e.field != "account.tier");
        for (v, at) in entries {
            s.entries.push(entry(
                "account.tier",
                json!(v),
                P::AuthenticatedAppField,
                *at,
            ));
        }
        finish_support(&c, &s).outcome
    };
    let old = NOW - DAY - 1;
    for entries in [
        [("pro", old), ("pro", NOW - HOUR)],
        [("pro", NOW - HOUR), ("pro", old)],
    ] {
        let o = outcome(&entries);
        assert!(matches!(o, Outcome::Propose { .. }), "{o:?}");
    }
    let o = outcome(&[("gold", old)]);
    assert!(
        matches!(o, Outcome::Unresolved(Unresolved::InvalidInput { .. })),
        "ill-typed and stale: {o:?}"
    );
    let o = outcome(&[("pro", NOW - HOUR), ("enterprise", NOW + 1)]);
    assert!(
        matches!(o, Outcome::Unresolved(Unresolved::Conflict { .. })),
        "conflicting and future: {o:?}"
    );
}

#[test]
fn supply_refuses_every_reason_the_runtime_cannot_report() {
    // Spec 002, 3.10.1: the runtime reports four reasons; the others are
    // findings of the core.
    let c = support();
    let mut ev = Evaluation::start(&c, &support_snapshot("pro", &[], 60_000), ts(NOW)).unwrap();
    let fields = || vec!["x".to_string()];
    for u in [
        Unresolved::MissingEvidence { fields: fields() },
        Unresolved::StaleEvidence { fields: fields() },
        Unresolved::InvalidInput {
            fields: fields(),
            detail: "d".into(),
        },
        Unresolved::Abstained { rule: "r".into() },
        Unresolved::Conflict { facts: fields() },
        Unresolved::Unsupported {
            capability: "c".into(),
        },
        Unresolved::InsufficientGrade { fields: fields() },
        Unresolved::ScreenUnavailable { fields: fields() },
    ] {
        let kind = u.kind();
        assert_eq!(
            ev.supply("topic", &[], Supplied::Failed(u)),
            Err(SupplyError::NotARuntimeReason(kind))
        );
    }
    // A refused reason does not use up the request.
    ev.supply("topic", &[], billing()).unwrap();
}

#[test]
fn a_rule_whose_outcome_reads_an_as_unmet_value_does_not_match() {
    // Spec 002, 3.11.1: the rule is passed over, not unresolved.
    let action = |outcome: OutcomeDecl, handled: &str, age: i64| {
        let def = DefinitionBuilder::new("unmet", "0.1.0", "tests")
            .input(
                "x",
                TypeDecl::Integer,
                &[P::UserSupplied],
                Freshness::MaxAgeMs(10),
            )
            .exact(
                "absent",
                OpArgs::FieldPresence(FieldPresence {
                    inputs: vec!["input:x".into()],
                }),
            )
            .on_unresolved(handled, ReasonSet::Any, HandlerAction::AsUnmet)
            .rule("reads", Cond::Always, outcome)
            .rule("last", Cond::Always, out::propose("last", &[]))
            .limits(limits(0))
            .build()
            .unwrap();
        let c = compile(&def, &[], &[]).unwrap_or_else(|r| panic!("{r}"));
        let s = snapshot(vec![entry("x", json!(1), P::UserSupplied, NOW - age)]);
        let ev = Evaluation::start(&c, &s, ts(NOW)).unwrap();
        match ev.finish("d").unwrap().0.outcome {
            Outcome::Propose { action, .. } => action,
            o => panic!("{o:?}"),
        }
    };
    let reads = || out::propose("reads", &[("x", out::from("input:x"))]);
    assert_eq!(action(reads(), "input:x", 10), "reads");
    assert_eq!(action(reads(), "input:x", 11), "last");
    let missing = OutcomeDecl::MissingEvidenceFrom {
        step: "absent".into(),
    };
    assert_eq!(action(missing, "step:absent", 11), "last");
}

/// Makes `def` a version 2 definition: an input no policy item reads has a
/// nullable field, which only version 2 declares.
fn as_version_2(def: &mut Definition) {
    let mut unread = def.inputs[0].clone();
    unread.name = "unread".into();
    let ty =
        json!({"record": {"fields": [{"name": "v", "type": {"nullable": {"type": "integer"}}}]}});
    unread.ty = serde_json::from_value(ty).unwrap();
    def.inputs.push(unread);
    def.schema = schema::DEFINITION_V2.into();
}

#[test]
fn an_unresolved_input_has_the_class_of_its_accepted_entries() {
    // Spec 002, 3.12.2: a judgment is never less derived than what it read,
    // read here directly and through an exact step.
    let x = |v: i64, p, at| entry("x", json!(v), p, at);
    let model = |v, at| x(v, P::ModelDerived, at);
    let exact = |v, at| x(v, P::SystemOfRecord, at);
    let ill_typed = entry("x", json!("no"), P::ModelDerived, NOW);
    let cases = [
        ("resolved", vec![model(1, NOW)], None, true),
        (
            "stale",
            vec![model(1, NOW - 11)],
            Some(ReasonKind::StaleEvidence),
            true,
        ),
        (
            "future",
            vec![model(1, NOW + 1)],
            Some(ReasonKind::InvalidInput),
            true,
        ),
        (
            "ill-typed",
            vec![ill_typed],
            Some(ReasonKind::InvalidInput),
            true,
        ),
        (
            "conflicting",
            vec![exact(1, NOW), model(2, NOW)],
            Some(ReasonKind::Conflict),
            true,
        ),
        // Neighbours: no accepted model-derived entry was read.
        (
            "exact",
            vec![exact(1, NOW - 11)],
            Some(ReasonKind::StaleEvidence),
            false,
        ),
        ("none", vec![], Some(ReasonKind::MissingEvidence), false),
        (
            "not accepted",
            vec![x(1, P::ThirdParty, NOW)],
            Some(ReasonKind::MissingEvidence),
            false,
        ),
    ];
    for version in [schema::DEFINITION, schema::DEFINITION_V2] {
        for read in ["input:x", "step:same"] {
            // Version 2 reads a model-derived input without accepting it only
            // to ask whether it is present (spec 038, 3.9.2); the step resolves
            // for a missing input.
            let v2 = version == schema::DEFINITION_V2;
            let answers = v2 && read == "step:same";
            let (op, when, params) = if v2 {
                let inputs = vec!["input:x".into()];
                let present = Cond::Exact(Predicate::Present(read.into()));
                (
                    OpArgs::FieldPresence(FieldPresence { inputs }),
                    present,
                    vec![],
                )
            } else {
                let expr = e::r("input:x");
                (
                    OpArgs::Arith(Arith { expr }),
                    Cond::Always,
                    vec![("x", out::from(read))],
                )
            };
            let mut def = DefinitionBuilder::new("class", "0.1.0", "tests")
                .input(
                    "x",
                    TypeDecl::Integer,
                    &[P::ModelDerived, P::SystemOfRecord],
                    Freshness::MaxAgeMs(10),
                )
                .exact("same", op)
                .on_unresolved(read, ReasonSet::Any, HandlerAction::Propagate)
                .rule("r", when, out::propose("p", &params))
                .rule("last", Cond::Always, out::propose("last", &[]))
                .limits(limits(0))
                .build()
                .unwrap();
            if v2 {
                as_version_2(&mut def);
            }
            let c = compile(&def, &[], &[]).unwrap_or_else(|r| panic!("{r}"));
            for (name, entries, reason, model) in &cases {
                let ev = Evaluation::start(&c, &snapshot(entries.clone()), ts(NOW)).unwrap();
                let j = ev.finish("d").unwrap().0;
                let got = match &j.outcome {
                    Outcome::Unresolved(u) => Some(u.kind()),
                    _ => None,
                };
                let expected = if *model {
                    Derivation::MixedDerived
                } else {
                    Derivation::ExactDerived
                };
                assert_eq!(
                    (got, j.derivation),
                    (
                        reason.filter(|r| !answers || *r != ReasonKind::MissingEvidence),
                        expected
                    ),
                    "{version} {read} {name}"
                );
            }
        }
    }
}

/// A version 2 record input `rec` whose only field is `null`.
fn null_field(
    present_when: serde_json::Value,
    p: P,
    when: Cond,
) -> rustev_contract::judgment::Judgment {
    let ty = json!({"record": {"fields": [{"name": "v", "type": {"nullable": {"type": "integer"}}}],
        "present_when": present_when}});
    let mut def = DefinitionBuilder::new("null", "0.1.0", "tests")
        .input(
            "rec",
            serde_json::from_value(ty).unwrap(),
            &[p],
            Freshness::NotRequired,
        )
        .on_unresolved("input:rec", ReasonSet::Any, HandlerAction::Propagate)
        .rule("reads", when, out::propose("reads", &[]))
        .rule("last", Cond::Always, out::propose("last", &[]))
        .limits(limits(0))
        .build()
        .unwrap();
    def.schema = schema::DEFINITION_V2.into();
    let c = compile(&def, &[], &[]).unwrap_or_else(|r| panic!("{r}"));
    let s = snapshot(vec![entry("rec", json!({"v": null}), p, NOW)]);
    let ev = Evaluation::start(&c, &s, ts(NOW)).unwrap();
    ev.finish("d").unwrap().0
}

#[test]
fn an_absent_input_has_the_class_of_its_accepted_entry() {
    // Spec 002, 3.12.2 for spec 032, 3.4.4: the entry was read and its value
    // fails the presence predicate.
    let when = Cond::Exact(Predicate::Present("input:rec".into()));
    let j = null_field(json!({"any_non_null": ["v"]}), P::ModelDerived, when);
    assert_eq!(
        j.outcome,
        Outcome::Unresolved(Unresolved::MissingEvidence {
            fields: vec!["rec".into()]
        })
    );
    assert_eq!(j.derivation, Derivation::MixedDerived);
}

#[test]
fn a_fault_in_a_rule_predicate_has_the_reason_an_operator_gives() {
    // Spec 002, 3.8: a missing rate, two rates, and an overflow.
    let n = || Box::new(e::r("input:n"));
    let square = Expr::Mul {
        left: n(),
        right: n(),
    };
    let square = Cond::Exact(e::cmp(square, CmpOp::Gt, e::int(0)));
    let eur = e::fx(e::dec("1"), e::text("USD"), e::text("EUR"), "input:fx", 2);
    let eur = Cond::Exact(e::cmp(eur, CmpOp::Gt, e::dec("0")));
    let rate = |c: &str, r: &str| json!({"currency": c, "rate": r});
    let missing = Unresolved::MissingEvidence {
        fields: vec!["fx.EUR".into()],
    };
    let conflict = Unresolved::Conflict {
        facts: vec!["fx.EUR".into()],
    };
    let cases = [
        (&eur, vec![rate("EUR", "0.8")], None),
        (&eur, vec![], Some(missing)),
        (
            &eur,
            vec![rate("EUR", "0.8"), rate("EUR", "0.9")],
            Some(conflict),
        ),
        (
            &square,
            vec![],
            Some(Unresolved::InvalidInput {
                fields: vec![],
                detail: "Invalid(\"integer overflow\")".into(),
            }),
        ),
    ];
    for version in [schema::DEFINITION, schema::DEFINITION_V2] {
        for (when, rates, expected) in &cases {
            let mut def = DefinitionBuilder::new("fault", "0.1.0", "tests")
                .input(
                    "n",
                    TypeDecl::Integer,
                    &[P::SystemOfRecord],
                    Freshness::NotRequired,
                )
                .input(
                    "fx",
                    ty::list(
                        ty::record(&[("currency", ty::text(3)), ("rate", TypeDecl::Decimal)]),
                        4,
                    ),
                    &[P::SystemOfRecord],
                    Freshness::NotRequired,
                )
                .on_unresolved("input:n", ReasonSet::Any, HandlerAction::Propagate)
                .on_unresolved("input:fx", ReasonSet::Any, HandlerAction::Propagate)
                .rule("reads", (*when).clone(), out::propose("reads", &[]))
                .rule("last", Cond::Always, out::propose("last", &[]))
                .limits(limits(0))
                .build()
                .unwrap();
            if version == schema::DEFINITION_V2 {
                as_version_2(&mut def);
            }
            let c = compile(&def, &[], &[]).unwrap_or_else(|r| panic!("{r}"));
            let mut table = vec![rate("USD", "1")];
            table.extend(rates.iter().cloned());
            let s = snapshot(vec![
                entry("n", json!(i64::MAX), P::SystemOfRecord, NOW),
                entry("fx", json!(table), P::SystemOfRecord, NOW),
            ]);
            let ev = Evaluation::start(&c, &s, ts(NOW)).unwrap();
            let expected = match expected {
                Some(u) => Outcome::Unresolved(u.clone()),
                None => Outcome::Propose {
                    action: "reads".into(),
                    params: Default::default(),
                },
            };
            assert_eq!(ev.finish("d").unwrap().0.outcome, expected, "{version}");
        }
    }
}

#[test]
fn a_rule_predicate_reading_a_null_field_is_missing_evidence_for_its_path() {
    // Spec 032, 3.4.4.
    let when = Cond::Exact(e::cmp(e::r("input:rec/v"), CmpOp::Gt, e::int(0)));
    let j = null_field(json!(null), P::SystemOfRecord, when);
    assert_eq!(
        j.outcome,
        Outcome::Unresolved(Unresolved::MissingEvidence {
            fields: vec!["rec/v".into()]
        })
    );
}
