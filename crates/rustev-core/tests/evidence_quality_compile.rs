//! Plan 3 compilation (spec 032, increment 2): version 2 structure, source
//! binding, presence predicates, joins, merges, corroboration and the grade
//! phase. Every refusal has a passing neighbour differing only in the
//! refused property. SYNTHETIC definitions and sources only.

mod common;
mod eq;

use eq::*;
use rustev_contract::grade::ValueGrade;
use rustev_contract::source::SourceDescriptor;
use rustev_contract::{Document, Identified, schema};
use rustev_core::{Category, Compiled, compile, compile_with_sources};
use serde_json::{Value, json};

fn try_compile(v: &Value) -> Result<Compiled, rustev_core::Refusal> {
    compile_with_sources(&def(v), &[], &[], &sources(), None)
}

fn refused(v: &Value) -> (Category, String, String) {
    let r = try_compile(v).expect_err("refused");
    (r.category, r.subject, r.detail)
}

fn assert_refused(v: &Value, category: Category, subject: &str, detail: &str) {
    let (c, s, d) = refused(v);
    assert_eq!((c, s.as_str()), (category, subject), "detail: {d}");
    assert!(d.contains(detail), "{d:?} lacks {detail:?}");
}

fn push_step(v: &mut Value, step: Value) {
    v["steps"].as_array_mut().unwrap().push(step);
}

fn compare_step(id: &str, predicate: Value) -> Value {
    json!({"id": id, "body": {"exact": {"op": "compare", "version": 1,
        "args": {"predicate": predicate}}}})
}

fn kind_is_centre(r: &str) -> Value {
    json!({"cmp": {"left": {"ref": r}, "op": "eq", "right": {"lit": {"enum": "centre"}}}})
}

fn corroborate(upgrade_to: &str, set: &str) -> Value {
    json!({"id": "district_ok", "body": {"corroborate": {
        "claim": "input:district", "upgrade_to": upgrade_to,
        "by": [{"predicate": {"member_ref": {"value": {"ref": "input:district/name"}, "set": set}},
                "on_false": "contradicts"}],
        "mode": "all", "on_contradiction": "conflict"}}})
}

#[test]
fn the_neighbour_compiles_to_plan_3() {
    let c = try_compile(&base()).unwrap();
    assert_eq!(c.plan.schema, schema::PLAN_V3);
    assert_eq!(c.plan.registry, schema::EXACT_REGISTRY_V2);
    let names: Vec<&str> = c
        .plan
        .sources
        .as_ref()
        .unwrap()
        .iter()
        .map(|s| s.name.as_str())
        .collect();
    assert_eq!(names, ["catalogue", "geocoder", "live-quote"], "name order");
    let grade = |subject: &str| {
        c.plan
            .grades
            .as_ref()
            .unwrap()
            .iter()
            .find(|g| g.subject == subject)
            .map(|g| g.ceiling)
    };
    assert_eq!(grade("input:hotels"), Some(ValueGrade::Cached));
    assert_eq!(
        grade("input:quotes/*/price"),
        Some(ValueGrade::Authoritative)
    );
    assert_eq!(grade("input:district/kind"), Some(ValueGrade::Hint));
    assert_eq!(
        grade("input:district"),
        Some(ValueGrade::Hint),
        "a whole value combines its parts"
    );
    // Merged fields keep their side's ceiling.
    assert_eq!(
        grade("step:merged/*/price"),
        Some(ValueGrade::Authoritative)
    );
    assert_eq!(grade("step:merged/*/description"), Some(ValueGrade::Cached));
    // The plan document round-trips, and loads only with its sources.
    let bytes = c.plan.canonical().unwrap();
    let plan = rustev_contract::plan::Plan::parse(&bytes).unwrap();
    assert!(Compiled::load_with_sources(&plan, &[], &[], &sources()).is_ok());
    assert!(Compiled::load(&plan, &[], &[]).is_err());
    // The typed load takes the same sources; without them the mismatch
    // carries the source binding refusal.
    assert!(Compiled::load_checked_with_sources(&plan, &[], &[], &sources()).is_ok());
    match Compiled::load_checked(&plan, &[], &[]) {
        Err(rustev_core::LoadError::PlanMismatch { refusal: Some(r) }) => {
            assert_eq!(r.category, Category::SourceBinding)
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_definition_2_without_track_constructs_is_refused() {
    let v1 = json!({
        "schema": "rustev.definition/2", "name": "plain", "version": "0.1.0", "package": "p",
        "inputs": [{"name": "x", "type": {"text": {"max_bytes": 8}}, "provenance": ["user-supplied"],
            "freshness": "not_required"}],
        "steps": [], "policy": {"on_unresolved": [], "rules": [
            {"id": "r", "when": "always", "then": {"escalate": {"reason": "x"}}}], "adjustments": []},
        "limits": {"max_semantic_requests": 0, "on_excess": "refuse", "max_projection_bytes": 0,
            "distribution_tolerance": "0.000001", "deadline_ms": 0}
    });
    assert_refused(
        &v1,
        Category::InvalidDefinition,
        "definition",
        "use_definition_1",
    );
    let mut v1_doc = v1.clone();
    v1_doc["schema"] = json!("rustev.definition/1");
    let plan = compile(&def(&v1_doc), &[], &[]).unwrap();
    assert_eq!(
        plan.plan.schema,
        schema::PLAN,
        "version 1 still compiles to plan 2"
    );
}

#[test]
fn presence_predicate_bounds_and_fields() {
    let leaf = json!({"any_non_null": ["price"]});
    let mut deep = leaf.clone();
    for _ in 0..4 {
        deep = json!({"all": [deep]});
    }
    let mut v = base();
    v["inputs"][1]["type"]["map"]["value"]["record"]["present_when"] = deep.clone();
    assert_refused(&v, Category::InvalidDefinition, "input:quotes", "deep");
    // Four deep is the bound.
    let mut ok = leaf.clone();
    for _ in 0..3 {
        ok = json!({"all": [ok]});
    }
    v["inputs"][1]["type"]["map"]["value"]["record"]["present_when"] = ok;
    assert!(try_compile(&v).is_ok());
    let many: Vec<Value> = (0..33).map(|_| leaf.clone()).collect();
    v["inputs"][1]["type"]["map"]["value"]["record"]["present_when"] = json!({"any": many});
    assert_refused(&v, Category::InvalidDefinition, "input:quotes", "33 leaves");
    v["inputs"][1]["type"]["map"]["value"]["record"]["present_when"] = json!({"any": []});
    assert_refused(
        &v,
        Category::InvalidDefinition,
        "input:quotes",
        "combines nothing",
    );
    v["inputs"][1]["type"]["map"]["value"]["record"]["present_when"] =
        json!({"any_non_null": ["price", "currency"]});
    assert_refused(&v, Category::KindMismatch, "input:quotes", "currency");
    // A nullable value outside a record.
    let mut v = base();
    v["inputs"][3]["type"]["list"]["item"] =
        json!({"nullable": {"type": {"text": {"max_bytes": 8}}}});
    assert_refused(
        &v,
        Category::InvalidDefinition,
        "input:centre_subareas",
        "nullable",
    );
    let mut v = base();
    v["inputs"][1]["type"]["map"]["max_entries"] = json!(10_001);
    assert_refused(&v, Category::InvalidDefinition, "input:quotes", "entries");
}

fn rules(v: &mut Value) -> &mut Vec<Value> {
    v["steps"][1]["body"]["exact"]["args"]["rules"]
        .as_array_mut()
        .unwrap()
}

#[test]
fn merge_rules_have_no_default() {
    let mut v = base();
    rules(&mut v).pop();
    assert_refused(
        &v,
        Category::InvalidDefinition,
        "step:merged",
        "\"description\" has no merge rule",
    );
    let mut v = base();
    rules(&mut v)[3] = json!({"field": "description",
        "rule": {"overlay_else_base_if_grade_at_least": {"grade": "cached"}}});
    assert_refused(
        &v,
        Category::InvalidDefinition,
        "step:merged",
        "overlay record lacks",
    );
    let mut v = base();
    rules(&mut v)[1] = json!({"field": "price",
        "rule": {"overlay_else_base_if_grade_at_least": {"grade": "cached"}}});
    assert!(
        try_compile(&v).is_ok(),
        "price exists on both sides with one type"
    );
    v["inputs"][0]["type"]["list"]["item"]["record"]["fields"][1]["type"] = json!("integer");
    assert_refused(&v, Category::KindMismatch, "step:merged", "price");
    let mut v = base();
    rules(&mut v).push(json!({"field": "price", "rule": "base_only"}));
    assert_refused(&v, Category::InvalidDefinition, "step:merged", "twice");
}

#[test]
fn reserved_reasons_and_disagreement_rules() {
    for name in ["predicate_failed", "unmatched", "x:y"] {
        let mut v = base();
        v["steps"][2]["body"]["exact"]["args"]["rules"][0]["name"] = json!(name);
        assert_refused(
            &v,
            Category::InvalidDefinition,
            "step:affordable",
            "reserved_reason",
        );
    }
    let mut v = base();
    v["inputs"][2]["evidence"]["graded"]["sources"] = json!(["catalogue", "geocoder"]);
    v["inputs"][2]["on_disagreement"] = json!({"prefer": {"sources": ["geocoder", "catalogue"]}});
    let neighbour = v.clone();
    v["inputs"][2]["on_disagreement"] = json!({"prefer": {"sources": ["geocoder", "geocoder"]}});
    assert_refused(
        &v,
        Category::InvalidDefinition,
        "input:district",
        "disagreement_sources",
    );
    v["inputs"][2]["on_disagreement"] =
        json!({"treat_as_hint": {"sources": ["geocoder", "live-quote"]}});
    assert_refused(
        &v,
        Category::InvalidDefinition,
        "input:district",
        "disagreement_sources",
    );
    v["inputs"][2]["on_disagreement"] = json!({"prefer": {"sources": ["geocoder"]}});
    assert_refused(
        &v,
        Category::InvalidDefinition,
        "input:district",
        "left out",
    );
    // The neighbour then fails only at binding: catalogue has no district fact.
    assert_refused(
        &neighbour,
        Category::SourceBinding,
        "input:district",
        "no fact",
    );
    let mut v = base();
    v["inputs"][0].as_object_mut().unwrap().remove("evidence");
    v["inputs"][0]["on_disagreement"] = json!("abstain");
    assert_refused(
        &v,
        Category::InvalidDefinition,
        "input:hotels",
        "disagreement_on_ungraded",
    );
}

#[test]
fn source_binding_is_category_15() {
    let mut v = base();
    v["inputs"][0]["evidence"]["graded"]["sources"] = json!(["warehouse"]);
    assert_refused(&v, Category::SourceBinding, "input:hotels", "not supplied");
    let mut v = base();
    v["inputs"][0]["provenance"] = json!(["user-supplied"]);
    assert_refused(&v, Category::SourceBinding, "input:hotels", "provenance");
    let mut v = base();
    v["inputs"][0]["evidence"]["graded"]["caps"] = json!([{"path": "rating", "max_grade": "hint"}]);
    assert_refused(&v, Category::SourceBinding, "input:hotels", "rating");
    let mut twice = sources();
    twice.push(twice[0].clone());
    let r = compile_with_sources(&def(&base()), &[], &[], &twice, None).unwrap_err();
    assert_eq!(r.category, Category::SourceBinding);
}

#[test]
fn an_unreliable_label_needs_corroboration_to_gate() {
    let mut v = base();
    push_step(
        &mut v,
        compare_step("is_centre", kind_is_centre("input:district/kind")),
    );
    assert_refused(
        &v,
        Category::UncorroboratedHint,
        "step:is_centre",
        "uncorroborated_hint",
    );
    // Corroborated by sub-area membership, the label gates.
    let mut v = base();
    push_step(&mut v, corroborate("cached", "input:centre_subareas"));
    push_step(
        &mut v,
        compare_step("is_centre", kind_is_centre("step:district_ok/kind")),
    );
    let c = try_compile(&v).unwrap();
    let ceiling = c
        .plan
        .grades
        .as_ref()
        .unwrap()
        .iter()
        .find(|g| g.subject == "step:district_ok/kind")
        .unwrap()
        .ceiling;
    assert_eq!(ceiling, ValueGrade::Cached);
}

#[test]
fn corroboration_and_requirements_are_category_13() {
    // A check reading a cached value cannot upgrade to authoritative.
    let mut v = base();
    push_step(
        &mut v,
        corroborate("authoritative", "input:centre_subareas"),
    );
    assert!(
        try_compile(&v).is_ok(),
        "neighbour: the set is authoritative"
    );
    v["inputs"][3]["evidence"]["graded"]["caps"] = json!([{"path": "", "max_grade": "cached"}]);
    assert_refused(
        &v,
        Category::GradeRequirement,
        "step:district_ok",
        "below upgrade_to",
    );
    // A requirement above an estimated ceiling.
    let graded = |min: &str| {
        json!({"cmp": {"left": {"len": {"graded": {"ref": "input:hotels",
            "require": {"min": min, "max_age_ms": "not_required"}}}},
            "op": "gt", "right": {"lit": {"integer": 0}}}})
    };
    let mut v = base();
    v["inputs"][0]["evidence"]["graded"]["caps"] =
        json!([{"path": "*/price", "max_grade": "estimated"}]);
    push_step(&mut v, compare_step("has_hotels", graded("estimated")));
    assert!(try_compile(&v).is_ok());
    let mut v2 = v.clone();
    v2["steps"][3] = compare_step("has_hotels", graded("cached"));
    assert_refused(
        &v2,
        Category::GradeRequirement,
        "step:has_hotels",
        "grade_requirement",
    );
    // An explicit hint minimum in a hard gate is structure.
    v2["steps"][3] = compare_step("has_hotels", graded("hint"));
    assert_refused(&v2, Category::InvalidDefinition, "step:has_hotels", "hint");
}

#[test]
fn caps_lower_never_raise_and_plan_identity_follows_them() {
    let plain = try_compile(&base()).unwrap();
    let mut v = base();
    v["inputs"][0]["evidence"]["graded"]["caps"] =
        json!([{"path": "", "max_grade": "authoritative"}]);
    let raised = try_compile(&v).unwrap();
    let hotels = |c: &Compiled| {
        c.plan
            .grades
            .as_ref()
            .unwrap()
            .iter()
            .find(|g| g.subject == "input:hotels")
            .unwrap()
            .ceiling
    };
    assert_eq!(hotels(&raised), ValueGrade::Cached, "a cap cannot raise");
    assert_ne!(raised.id, plain.id, "the cap is part of the plan");
    // An unbound supplied descriptor changes nothing.
    let mut more = sources();
    more.push(
        SourceDescriptor::parse(
            br#"{"schema":"rustev.source/1","name":"unused","version":"1.0.0"}"#,
        )
        .unwrap(),
    );
    let again = compile_with_sources(&def(&base()), &[], &[], &more, None).unwrap();
    assert_eq!(again.id, plain.id);
    assert_eq!(again.plan.id().unwrap(), plain.id);
}

#[test]
fn the_registry_is_the_lowest_that_covers_the_plan() {
    let mut v = base();
    v["steps"] = json!([{"id": "n", "body": {"exact": {"op": "arith", "version": 1,
        "args": {"expr": {"len": {"ref": "input:hotels"}}}}}}]);
    let c = try_compile(&v).unwrap();
    assert_eq!(c.plan.schema, schema::PLAN_V3);
    assert_eq!(c.plan.registry, schema::EXACT_REGISTRY);
}

#[test]
fn a_policy_reading_a_graded_value_must_handle_insufficient_grade() {
    let mut v = base();
    let rule = json!({"id": "has_hotels", "when": {"exact": {"cmp": {"left": {"len": {"ref": "input:hotels"}},
        "op": "gt", "right": {"lit": {"integer": 0}}}}}, "then": {"escalate": {"reason": "some"}}});
    v["policy"]["rules"].as_array_mut().unwrap().insert(0, rule);
    v["policy"]["on_unresolved"] = json!([{"target": "input:hotels",
        "reasons": {"only": ["missing_evidence", "invalid_input", "conflict"]}, "action": "propagate"}]);
    assert_refused(
        &v,
        Category::UnhandledUnresolved,
        "policy:rule:has_hotels",
        "insufficient_grade",
    );
    v["policy"]["on_unresolved"][0]["reasons"] = json!("any");
    assert!(try_compile(&v).is_ok());
}

#[test]
fn evidence_records_must_fit_the_record_bound() {
    let mut v = base();
    v["inputs"][3]["type"]["list"]["max_items"] = json!(10_001);
    assert_refused(&v, Category::Budget, "limits", "evidence-bound");
}

/// Every hard gate of 3.9.2 refuses a hint (category 14), and refuses an
/// explicit minimum of `hint` as structure (category 11); the same gate over
/// the cached catalogue compiles.
#[test]
fn every_hard_gate_refuses_a_hint() {
    let size = |min: Option<&str>| {
        let hotels = match min {
            None => json!({"ref": "input:hotels"}),
            Some(m) => json!({"graded": {"ref": "input:hotels",
                "require": {"min": m, "max_age_ms": "not_required"}}}),
        };
        json!({"len": hotels})
    };
    let positive = |min: Option<&str>| json!({"cmp": {"left": size(min), "op": "gt", "right": {"lit": {"integer": 0}}}});
    let exact = |op: &str, args: Value| json!({"id": "gate", "body": {"exact": {"op": op, "version": 1, "args": args}}});
    // A gate over the hotels, reading them at `min`; None is the implicit
    // requirement.
    type Gate<'a> = &'a dyn Fn(Option<&str>) -> Value;
    let gates: [(&str, Gate); 5] = [
        ("compare", &|m| {
            exact("compare", json!({"predicate": positive(m)}))
        }),
        ("member_of", &|m| {
            exact(
                "member_of",
                json!({"value": size(m), "set": [{"integer": 3}]}),
            )
        }),
        ("count_where", &|m| {
            exact(
                "count_where",
                json!({"list": "input:visits", "predicate": positive(m)}),
            )
        }),
        ("window_filter", &|m| {
            exact(
                "window_filter",
                json!({"list": "input:visits", "field": "at", "within_ms": 1000,
                    "predicate": positive(m)}),
            )
        }),
        ("filter_with_reasons", &|m| {
            exact(
                "filter_with_reasons",
                json!({"list": "input:visits", "id_field": "id",
                    "rules": [{"name": "some", "predicate": positive(m)}]}),
            )
        }),
    ];
    // An ungraded list, so the predicate's read of the hotels is judged.
    let with = |hint: bool| {
        let mut v = base();
        v["inputs"].as_array_mut().unwrap().push(
            json!({"name": "visits", "type": {"list": {"max_items": 4, "item": {"record": {"fields": [
                {"name": "id", "type": {"text": {"max_bytes": 8}}},
                {"name": "at", "type": "timestamp"}]}}}},
                "provenance": ["user-supplied"], "freshness": "not_required"}),
        );
        if hint {
            v["inputs"][0]["evidence"]["graded"]["caps"] =
                json!([{"path": "", "max_grade": "hint"}]);
        }
        v
    };
    let policy = |mut v: Value, min: Option<&str>| {
        v["policy"]["rules"].as_array_mut().unwrap().insert(
            0,
            json!({"id": "gate", "when": {"any": [{"not": {"exact": positive(min)}}]},
                "then": {"escalate": {"reason": "none"}}}),
        );
        v["policy"]["on_unresolved"] =
            json!([{"target": "input:hotels", "reasons": "any", "action": "propagate"}]);
        v
    };
    for (name, gate) in gates {
        let step = |hint: bool, min| {
            let mut v = with(hint);
            push_step(&mut v, gate(min));
            v
        };
        for min in [None, Some("estimated")] {
            assert!(try_compile(&step(false, min)).is_ok(), "{name} {min:?}");
            let (c, s, _) = refused(&step(true, min));
            assert_eq!(
                (c, s.as_str()),
                (Category::UncorroboratedHint, "step:gate"),
                "{name} {min:?}"
            );
        }
        for hint in [false, true] {
            let (c, s, d) = refused(&step(hint, Some("hint")));
            assert_eq!(
                (c, s.as_str()),
                (Category::InvalidDefinition, "step:gate"),
                "{name}: {d}"
            );
        }
    }
    assert!(try_compile(&policy(with(false), None)).is_ok());
    assert_refused(
        &policy(with(true), None),
        Category::UncorroboratedHint,
        "policy:rule:gate",
        "uncorroborated_hint",
    );
    assert_refused(
        &policy(with(true), Some("hint")),
        Category::InvalidDefinition,
        "policy:rule:gate",
        "never accepts hint",
    );
}

/// A semantic step's static ceiling is the lower of `estimated` and its
/// projection's (spec 032, 3.2.3).
#[test]
fn a_semantic_step_over_a_hint_has_a_hint_ceiling() {
    let ceiling = |cap: &str| {
        let mut v = base();
        v["inputs"][3]["evidence"]["graded"]["caps"] = json!([{"path": "", "max_grade": cap}]);
        push_step(
            &mut v,
            json!({"id": "tone", "body": {"semantic": {"operation": "classify",
                "task": "synthetic.tone", "question": "Which tone?", "options": ["calm", "busy"],
                "candidates": "none", "requires": "label", "project": ["input:centre_subareas"],
                "for_each": [], "backend": {"min_determinism": "unspecified", "artifact": "any",
                    "binding": {"backend": "synthetic-label-only"}},
                "calibration": "none", "fallback": "none"}}}),
        );
        v["limits"]["max_semantic_requests"] = json!(1);
        v["limits"]["max_projection_bytes"] = json!(100_000);
        let c =
            compile_with_sources(&def(&v), &common::descriptors(), &[], &sources(), None).unwrap();
        let table = c.plan.grades.unwrap();
        table
            .iter()
            .find(|g| g.subject == "step:tone")
            .unwrap()
            .ceiling
    };
    assert_eq!(ceiling("authoritative"), ValueGrade::Estimated);
    assert_eq!(ceiling("hint"), ValueGrade::Hint);
}

/// A bound fact declares the whole value once, no path twice and only paths
/// of the input's type (spec 032, 3.3.1 and 3.3.4).
#[test]
fn a_fact_declares_the_whole_value_once_and_known_paths() {
    let with = |paths: &[&str]| {
        let mut srcs = sources();
        let grades = &mut srcs[0].facts.as_mut().unwrap()[0].grades;
        let one = grades[0].clone();
        *grades = paths
            .iter()
            .map(|p| rustev_contract::source::FactGrade {
                path: p.to_string(),
                ..one.clone()
            })
            .collect();
        compile_with_sources(&def(&base()), &[], &[], &srcs, None)
    };
    assert!(with(&["", "*/price"]).is_ok());
    for (paths, detail) in [
        (&["*/price"][..], "whole value"),
        (&[], "whole value"),
        (&["", ""], "twice"),
        (&["", "*/price", "*/price"], "twice"),
        (&["", "*/rating"], "does not exist"),
        (&["", "price"], "does not exist"),
    ] {
        let r = with(paths).expect_err("refused");
        assert_eq!(
            (r.category, r.subject.as_str()),
            (Category::SourceBinding, "input:hotels"),
            "{paths:?}"
        );
        assert!(r.detail.contains(detail), "{paths:?}: {}", r.detail);
    }
}

/// No single collection is over the bound, but the metadata of all of them
/// is (spec 032, 3.10.4).
#[test]
fn evidence_records_are_bounded_in_total() {
    let mut v = base();
    v["inputs"][3]["type"]["list"]["max_items"] = json!(10_000);
    assert!(try_compile(&v).is_ok());
    for i in 0..7 {
        let mut more = v["inputs"][3].clone();
        more["name"] = json!(format!("more_{i}"));
        more.as_object_mut().unwrap().remove("evidence");
        v["inputs"].as_array_mut().unwrap().push(more);
    }
    assert_refused(
        &v,
        Category::Budget,
        "limits",
        "evidence-bound: worst-case value metadata",
    );
}

/// A bound source descriptor has a `MAJOR.MINOR.PATCH` version and notes of
/// 1 to 256 bytes (spec 032, 3.3.1); one that is not bound changes nothing.
#[test]
fn a_bound_source_has_a_version_and_notes_in_form() {
    use rustev_contract::source::Reliability;
    let with = |version: &str, note: &str| {
        let mut srcs = sources();
        let geocoder = &mut srcs[2];
        geocoder.version = version.into();
        geocoder.facts.as_mut().unwrap()[0].grades[1].reliability = Reliability::KnownUnreliable {
            note: note.to_string(),
        };
        srcs
    };
    let compile = |v: &Value, srcs: &[SourceDescriptor]| {
        compile_with_sources(&def(v), &[], &[], srcs, None).map(|c| c.plan)
    };
    let long = "n".repeat(256);
    for (version, note) in [("0.0.1", "n"), ("10.20.30", long.as_str())] {
        assert!(
            compile(&base(), &with(version, note)).is_ok(),
            "{version:?}"
        );
    }
    let over = "n".repeat(257);
    let mut unbound = base();
    for i in [2, 3] {
        unbound["inputs"][i]
            .as_object_mut()
            .unwrap()
            .remove("evidence");
    }
    let plan = compile(&unbound, &sources()).unwrap();
    for (version, note, detail) in [
        ("latest", "n", "MAJOR.MINOR.PATCH"),
        ("", "n", "MAJOR.MINOR.PATCH"),
        ("1.0", "n", "MAJOR.MINOR.PATCH"),
        ("1.0.0-rc.1", "n", "MAJOR.MINOR.PATCH"),
        ("01.0.0", "n", "MAJOR.MINOR.PATCH"),
        ("1.0.0", "", "1 to 256 bytes"),
        ("1.0.0", over.as_str(), "1 to 256 bytes"),
    ] {
        let srcs = with(version, note);
        let r = compile(&base(), &srcs).expect_err("refused");
        assert_eq!(
            (r.category, r.subject.as_str()),
            (Category::Parse, "source:geocoder"),
            "{version:?}"
        );
        assert!(r.detail.contains(detail), "{version:?}: {}", r.detail);
        assert_eq!(compile(&unbound, &srcs).unwrap(), plan, "{version:?}");
    }
}

/// Spec 032, 3.9.3: a list inside a record has the combined ceiling of its
/// content, as at evaluation. Without the hint, or with the list as the
/// whole input, the gate compiles.
#[test]
fn a_gate_on_a_nested_list_has_the_ceiling_of_its_items() {
    let stops = json!({"list": {"max_items": 4, "item": {"record": {"fields": [
        {"name": "kind", "type": {"text": {"max_bytes": 8}}}]}}}});
    let trip = json!({"record": {"fields": [{"name": "stops", "type": stops}]}});
    let compiled = |ty: &Value, hint: Option<&str>, when: Value| {
        let mut v = base();
        v["inputs"].as_array_mut().unwrap().push(json!({
            "name": "trip", "type": ty, "provenance": ["third-party"],
            "freshness": "not_required",
            "evidence": {"graded": {"sources": ["atlas"], "caps": []}}}));
        v["policy"]["rules"].as_array_mut().unwrap().insert(
            0,
            json!({"id": "gate", "when": when, "then": {"escalate": {"reason": "none"}}}),
        );
        v["policy"]["on_unresolved"] =
            json!([{"target": "input:trip", "reasons": "any", "action": "propagate"}]);
        let mut grades =
            vec![json!({"path": "", "max_grade": "authoritative", "reliability": "reliable"})];
        grades.extend(
            hint.map(|path| json!({"path": path, "max_grade": "hint", "reliability": "reliable"})),
        );
        let mut srcs = sources();
        srcs.push(
            serde_json::from_value(json!({
                "schema": "rustev.source/1", "name": "atlas", "version": "1.0.0",
                "facts": [{"name": "trip", "provenance": "third-party", "grades": grades}]}))
            .unwrap(),
        );
        compile_with_sources(&def(&v), &[], &[], &srcs, None)
    };
    for op in ["empty", "nonempty"] {
        let nested = json!({ (op): "input:trip/stops" });
        let r = compiled(&trip, Some("stops/*/kind"), nested.clone()).expect_err(op);
        assert_eq!(
            (r.category, r.subject.as_str()),
            (Category::UncorroboratedHint, "policy:rule:gate"),
            "{op}: {}",
            r.detail
        );
        compiled(&trip, None, nested).unwrap();
        let whole = json!({ (op): "input:trip" });
        compiled(&stops, Some("*/kind"), whole).unwrap();
    }
}

/// Each check of a corroboration reads a value other than its claim; a part
/// of the claim, or a value that contains it, is not another value (spec 032,
/// I-2 and 3.7.3).
#[test]
fn a_check_reads_a_value_other_than_its_claim() {
    let lit = |b: bool| json!({"lit": {"bool": b}});
    let same = json!({"cmp": {"left": lit(true), "op": "eq", "right": lit(true)}});
    let past =
        json!({"cmp": {"left": {"ref": "now"}, "op": "ge", "right": {"lit": {"timestamp": 0}}}});
    let own_kind = kind_is_centre("input:district/kind");
    let name = json!({"cmp": {"left": {"ref": "input:district/name"}, "op": "eq",
        "right": {"lit": {"text": "old-town"}}}});
    let member = json!({"member_ref": {"value": {"ref": "input:district/name"},
        "set": "input:centre_subareas"}});
    let with = |claim: &str, predicates: &[&Value]| {
        let mut v = base();
        let mut c = corroborate("authoritative", "input:centre_subareas");
        c["body"]["corroborate"]["claim"] = json!(claim);
        c["body"]["corroborate"]["by"] = predicates
            .iter()
            .map(|p| json!({"predicate": p, "on_false": "contradicts"}))
            .collect();
        push_step(&mut v, c);
        v
    };
    let (whole, kind) = ("input:district", "input:district/kind");
    for (claim, predicates, check) in [
        (whole, vec![&own_kind], 0),
        (whole, vec![&name], 0),
        (whole, vec![&json!({"all": []})], 0),
        (whole, vec![&same], 0),
        (whole, vec![&past], 0),
        (whole, vec![&json!({"present": "input:district"})], 0),
        (kind, vec![&json!({"present": "input:district"})], 0),
        (kind, vec![&own_kind], 0),
        // Every check has one, not only the first.
        (whole, vec![&member, &own_kind], 1),
    ] {
        assert_refused(
            &with(claim, &predicates),
            Category::InvalidDefinition,
            "step:district_ok",
            &format!("check {check} reads no value other than the claim"),
        );
    }
    for (claim, predicates) in [
        (whole, vec![&member]),
        (whole, vec![&json!({"all": [own_kind, member]})]),
        (whole, vec![&member, &member]),
        // Another part of the same record is another value.
        (kind, vec![&name]),
    ] {
        if let Err(r) = try_compile(&with(claim, &predicates)) {
            panic!("{claim} {predicates:?}: {r}");
        }
    }
    // It is still held to `upgrade_to` (3.9.3).
    let mut v = with(kind, &[&name]);
    v["inputs"][2]["evidence"]["graded"]["caps"] = json!([{"path": "name", "max_grade": "cached"}]);
    assert_refused(
        &v,
        Category::GradeRequirement,
        "step:district_ok",
        "input:district/name with ceiling cached",
    );
}

/// A merged value has the combined ceiling of what it is made of, so a gate
/// on its presence or its items is judged as one on its base is (spec 032,
/// 3.6.3, 3.9.2 and 3.9.3).
#[test]
fn a_gate_on_a_merged_value_is_judged_on_its_ceiling() {
    let policy = |mut v: Value, op: &str, target: &str, reasons: Value| {
        v["policy"]["rules"].as_array_mut().unwrap().insert(
            0,
            json!({"id": "gate", "when": {op: target}, "then": {"escalate": {"reason": "met"}}}),
        );
        v["policy"]["on_unresolved"] =
            json!([{"target": target, "reasons": reasons, "action": "propagate"}]);
        v
    };
    let capped = |grade: &str| {
        let mut v = base();
        v["inputs"][0]["evidence"]["graded"]["caps"] = json!([{"path": "", "max_grade": grade}]);
        v
    };
    for target in ["input:hotels", "step:merged"] {
        for op in ["nonempty", "empty"] {
            assert!(try_compile(&policy(capped("estimated"), op, target, json!("any"))).is_ok());
            assert_refused(
                &policy(capped("hint"), op, target, json!("any")),
                Category::UncorroboratedHint,
                "policy:rule:gate",
                &format!("{target} has ceiling hint"),
            );
        }
        let present = |mut v: Value| {
            push_step(&mut v, compare_step("p", json!({"present": target})));
            v
        };
        assert!(try_compile(&present(capped("estimated"))).is_ok());
        assert_refused(
            &present(capped("hint")),
            Category::UncorroboratedHint,
            "step:p",
            &format!("{target} has ceiling hint"),
        );
    }
    // The gate can be `insufficient_grade`, so the policy handles it (3.9.4).
    let only = json!({"only": ["missing_evidence", "stale_evidence", "invalid_input", "conflict"]});
    assert_refused(
        &policy(base(), "nonempty", "step:merged", only),
        Category::UnhandledUnresolved,
        "policy:rule:gate",
        "insufficient_grade",
    );
}
