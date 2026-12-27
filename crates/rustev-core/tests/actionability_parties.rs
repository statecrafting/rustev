//! Spec 033, 3.4.3, 3.5.2, 3.5.6 and 3.8.2: every input a reason depends on
//! is among its causes, so the caller is addressed only when each of them is
//! the caller's. SYNTHETIC definitions only.

mod common;
mod eq;

use rustev_contract::Document;
use rustev_contract::actionability::{
    Action, Cause, CauseProvenance, Party, Remediation, RemediationValue,
};
use rustev_contract::definition::{Definition, ProvenanceClass as P};
use rustev_contract::judgment::{Outcome, Unresolved};
use rustev_contract::snapshot::Snapshot;
use rustev_contract::time::Timestamp;
use rustev_core::{Compiled, Evaluation, compile, compile_with_sources};
use serde_json::{Value, json};

const NOW: i64 = 1_800_000_000_000;

/// `a.x` and `c.z` come from the caller, `b.y` and `p.rec` from a partner.
fn base() -> Value {
    let input = |n: &str, t: Value, p: &str| json!({"name": n, "type": t, "provenance": [p], "freshness": "not_required"});
    let record = json!({"record": {"fields": [
        {"name": "n", "type": {"nullable": {"type": "integer"}}}]}});
    json!({
        "schema": "rustev.definition/2", "name": "s", "version": "1.0.0", "package": "synthetic",
        "inputs": [
            input("a.x", json!("integer"), "user-supplied"),
            input("b.y", json!("integer"), "third-party"),
            input("c.z", json!("integer"), "user-supplied"),
            input("p.rec", record, "third-party")],
        "steps": [],
        "policy": {
            "on_unresolved": [{"target": "input:a.x", "reasons": "any", "action": "propagate"}],
            "rules": [{"id": "go", "when": "always",
                "then": {"propose": {"action": "go", "params": []}}}],
            "adjustments": []},
        "limits": {"max_semantic_requests": 0, "on_excess": "refuse", "max_projection_bytes": 1024,
            "distribution_tolerance": "0.01", "deadline_ms": 1000},
        "actionability": {"caller_controlled": ["user-supplied"],
            "remediations": [{"code": "send_x", "for": "caller", "params": []}],
            "questions": [], "constraint_groups": [], "checks": []}
    })
}

fn positive(left: Value) -> Value {
    json!({"cmp": {"left": left, "op": "gt", "right": {"lit": {"integer": 0}}}})
}

fn of(op: &str, left: &str, right: &str) -> Value {
    json!({op: {"left": {"ref": left}, "right": {"ref": right}}})
}

fn check(id: &str, subject: &str, test: Value) -> Value {
    json!({"id": id, "subject": subject, "test": test,
        "on_fail": {"by_provenance": {}, "default": "abstain"}})
}

fn entry(field: &str, value: Value, provenance: &str, source: &str) -> Value {
    json!({"field": field, "value": value, "provenance": provenance, "as_of_ms": NOW - 10,
        "source": source})
}

fn definition(v: &Value) -> Definition {
    Definition::parse(v.to_string().as_bytes()).unwrap()
}

fn decide(c: &Compiled, entries: Vec<Value>) -> (Unresolved, Action) {
    let s = json!({"schema": "rustev.snapshot/2", "entries": entries});
    let s = Snapshot::parse(s.to_string().as_bytes()).unwrap();
    let ev = Evaluation::start(c, &s, Timestamp::from_ms(NOW).unwrap()).unwrap();
    match ev.finish("d").unwrap().0.outcome {
        Outcome::UnresolvedAction { reason, action } => (reason, action),
        other => panic!("{other:?}"),
    }
}

fn observed(field: &str, class: P) -> Cause {
    Cause::Input {
        field: field.into(),
        provenance: CauseProvenance::Observed { class },
    }
}

fn accepted(field: &str, classes: &[P]) -> Cause {
    Cause::Input {
        field: field.into(),
        provenance: CauseProvenance::Accepted {
            classes: classes.to_vec(),
        },
    }
}

#[test]
fn an_unevaluable_check_names_every_unresolved_read() {
    let mut v = base();
    v["actionability"]["checks"] = json!([check(
        "c",
        "c.z",
        positive(of("add", "input:a.x", "input:b.y"))
    )]);
    v["policy"]["on_unresolved"][0]["target"] = json!("input:c.z");
    let c = compile(&definition(&v), &[], &[]).unwrap();
    let z = entry("c.z", json!(1), "user-supplied", "form");
    let (reason, a) = decide(&c, vec![z.clone()]);
    assert_eq!(
        reason,
        Unresolved::missing(["a.x".to_string(), "b.y".to_string()])
    );
    assert_eq!(
        a.caused_by,
        [
            accepted("a.x", &[P::UserSupplied]),
            accepted("b.y", &[P::ThirdParty])
        ]
    );
    assert_eq!(a.addressed_to, Party::Upstream);
    // Only the caller's input is missing: the caller is addressed.
    let y = entry("b.y", json!(1), "third-party", "partner");
    let (reason, a) = decide(&c, vec![z, y]);
    assert_eq!(reason, Unresolved::missing(["a.x".to_string()]));
    assert_eq!(a.addressed_to, Party::Caller);
}

#[test]
fn a_faulting_check_names_every_input_its_test_reads() {
    let x = entry("a.x", json!(1), "user-supplied", "form");
    for (test, partner, field) in [
        (
            positive(of("mul", "input:b.y", "input:b.y")),
            entry("b.y", json!(4_000_000_000_000_i64), "third-party", "p"),
            "b.y",
        ),
        (
            positive(json!({"ref": "input:p.rec/n"})),
            entry("p.rec", json!({"n": null}), "third-party", "p"),
            "p.rec",
        ),
    ] {
        let mut v = base();
        v["actionability"]["checks"] = json!([check("c", "a.x", test)]);
        let c = compile(&definition(&v), &[], &[]).unwrap();
        let (reason, a) = decide(&c, vec![x.clone(), partner]);
        let Unresolved::InvalidInput { fields, .. } = reason else {
            panic!("{reason:?}")
        };
        assert_eq!(fields, ["a.x", field]);
        assert_eq!(
            a.caused_by,
            [
                observed("a.x", P::UserSupplied),
                observed(field, P::ThirdParty)
            ]
        );
        assert_eq!(a.addressed_to, Party::Upstream);
    }
}

#[test]
fn a_caller_remediation_needs_every_reachable_cause_to_be_the_callers() {
    let own = positive(json!({"ref": "input:a.x"}));
    let callers = positive(of("add", "input:a.x", "input:c.z"));
    let partners = positive(of("add", "input:a.x", "input:b.y"));
    let copy = json!([{"id": "copy", "body": {"exact": {"op": "arith", "version": 1,
        "args": {"expr": {"add": {"left": {"ref": "input:a.x"},
            "right": {"lit": {"integer": 1}}}}}}}}]);
    let chain = [
        check(
            "first",
            "c.z",
            positive(of("add", "input:c.z", "input:b.y")),
        ),
        check("second", "a.x", callers.clone()),
    ];
    for (checks, steps, target, compiles) in [
        (
            json!([check("c", "a.x", own.clone())]),
            json!([]),
            "input:a.x",
            true,
        ),
        (
            json!([check("c", "a.x", callers)]),
            json!([]),
            "input:a.x",
            true,
        ),
        (
            json!([check("c", "a.x", own)]),
            copy.clone(),
            "step:copy",
            true,
        ),
        (
            json!([check("c", "a.x", partners.clone())]),
            json!([]),
            "input:a.x",
            false,
        ),
        (
            json!([check("c", "a.x", partners)]),
            copy,
            "step:copy",
            false,
        ),
        (json!(chain), json!([]), "input:a.x", false),
    ] {
        let mut v = base();
        v["actionability"]["checks"] = checks;
        v["steps"] = steps;
        v["policy"]["on_unresolved"] = json!([{"target": target, "reasons": "any",
            "action": {"propagate_with": {"remediation": "send_x"}}}]);
        match compile(&definition(&v), &[], &[]) {
            Ok(_) => assert!(compiles, "{v}"),
            Err(e) => {
                assert!(!compiles, "{e}");
                assert_eq!(e.category as u8, 17, "{e}");
                assert_eq!(e.subject, "policy:on_unresolved[0]");
            }
        }
    }
}

#[test]
fn an_ignored_entry_is_not_an_observed_one() {
    let mut v = eq::base();
    v["inputs"][2]["provenance"] = json!(["third-party", "user-supplied"]);
    v["actionability"] = base()["actionability"].clone();
    v["policy"]["on_unresolved"] =
        json!([{"target": "input:district", "reasons": "any", "action": "propagate"}]);
    let c = compile_with_sources(&definition(&v), &[], &[], &eq::sources(), None).unwrap();
    let place = json!({"name": "old-town", "kind": "centre"});
    let ignored = entry("district", place, "user-supplied", "unknown");
    for entries in [vec![], vec![ignored]] {
        let (reason, a) = decide(&c, entries);
        assert_eq!(reason, Unresolved::missing(["district".to_string()]));
        assert_eq!(
            a.caused_by,
            [accepted("district", &[P::UserSupplied, P::ThirdParty])]
        );
        assert_eq!(a.addressed_to, Party::Upstream);
    }
}

#[test]
fn a_required_grade_names_the_input_of_its_path() {
    let mut v = eq::base();
    v["steps"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": "named", "body": {"exact": {
        "op": "compare", "version": 1, "args": {"predicate": {"cmp": {
            "left": {"ref": "input:district/name"}, "op": "eq",
            "right": {"lit": {"text": "old-town"}}}}}}}}));
    v["actionability"] = base()["actionability"].clone();
    v["policy"]["on_unresolved"] =
        json!([{"target": "step:named", "reasons": "any", "action": "propagate"}]);
    let c = compile_with_sources(&definition(&v), &[], &[], &eq::sources(), None).unwrap();
    let place = json!({"name": "old-town", "kind": "centre"});
    let mut e = entry("district", place, "third-party", "geocoder");
    e["grade"] = json!("hint");
    let (reason, a) = decide(&c, vec![e]);
    assert_eq!(
        reason,
        Unresolved::insufficient(["input:district/name".to_string()])
    );
    assert_eq!(a.caused_by, [observed("district", P::ThirdParty)]);
    assert_eq!(a.addressed_to, Party::Upstream);
}

#[test]
fn a_remediation_parameter_reading_an_unresolved_input_is_none() {
    let mut v = base();
    v["actionability"]["remediations"] =
        json!([{"code": "send_x", "for": "host", "params": [{"name": "n", "type": "integer"}]}]);
    let mut second = check("second", "c.z", positive(json!({"ref": "input:c.z"})));
    second["on_fail"]["default"] = json!({"refuse": {"remediation": {
        "code": "send_x", "params": {"n": {"ref": "input:a.x"}}}}});
    v["actionability"]["checks"] = json!([
        check(
            "first",
            "a.x",
            positive(of("add", "input:a.x", "input:b.y"))
        ),
        second
    ]);
    let c = compile(&definition(&v), &[], &[]).unwrap();
    let mut entries = vec![
        entry("a.x", json!(777), "user-supplied", "form"),
        entry("c.z", json!(0), "user-supplied", "form"),
    ];
    let action = |entries: &[Value]| {
        let s = json!({"schema": "rustev.snapshot/2", "entries": entries});
        let s = Snapshot::parse(s.to_string().as_bytes()).unwrap();
        let ev = Evaluation::start(&c, &s, Timestamp::from_ms(NOW).unwrap()).unwrap();
        match ev.finish("d").unwrap().0.outcome {
            Outcome::Refused { refusals, .. } => refusals[0].action.clone(),
            other => panic!("{other:?}"),
        }
    };
    // `b.y` is missing: `first` is unevaluable and `a.x` unresolved.
    let unresolved = action(&entries);
    assert_eq!(unresolved.remediation, Remediation::None);
    entries.push(entry("b.y", json!(1), "third-party", "partner"));
    let resolved = action(&entries);
    assert_eq!(
        resolved.remediation,
        Remediation::with("send_x", [("n".into(), RemediationValue::Integer(777))])
    );
    assert_eq!(unresolved.caused_by, resolved.caused_by);
    assert_eq!(unresolved.computed, resolved.computed);
}

#[test]
fn a_caller_remediation_covers_no_abstention() {
    let sources: Vec<_> = ["form", "profile"]
        .iter()
        .map(|name| {
            let doc = json!({"schema": "rustev.source/1", "name": name, "version": "1.0.0",
                "facts": [{"name": "size", "provenance": "user-supplied", "grades": [
                    {"path": "", "max_grade": "authoritative", "reliability": "reliable"}]}]});
            rustev_contract::source::SourceDescriptor::parse(doc.to_string().as_bytes()).unwrap()
        })
        .collect();
    let mut v = base();
    v["inputs"].as_array_mut().unwrap().push(json!({
        "name": "size", "type": "integer", "provenance": ["user-supplied"],
        "freshness": "not_required", "on_disagreement": "abstain",
        "evidence": {"graded": {"sources": ["form", "profile"], "caps": []}}}));
    let entries = vec![
        entry("size", json!(1), "user-supplied", "form"),
        entry("size", json!(2), "user-supplied", "profile"),
    ];
    let mut handle = |handlers: Value| {
        v["policy"]["on_unresolved"] = handlers;
        compile_with_sources(&definition(&v), &[], &[], &sources, None)
    };
    let send = json!({"propagate_with": {"remediation": "send_x"}});
    for reasons in [json!("any"), json!({"only": ["abstained"]})] {
        match handle(json!([{"target": "input:size", "reasons": reasons, "action": send}])) {
            Ok(c) => panic!("compiled: {:?}", decide(&c, entries).1),
            Err(e) => {
                assert_eq!(e.category as u8, 17, "{e}");
                assert_eq!(e.subject, "policy:on_unresolved[0]");
            }
        }
    }
    // The abstention handled apart, the named reason is the caller's.
    let c = handle(json!([
        {"target": "input:size", "reasons": {"only": ["abstained"]}, "action": "propagate"},
        {"target": "input:size", "reasons": {"only": ["missing_evidence"]}, "action": send},
        {"target": "input:size", "reasons": "any", "action": "propagate"}]))
    .unwrap();
    assert_eq!(decide(&c, entries).1.addressed_to, Party::None);
    assert_eq!(decide(&c, vec![]).1.addressed_to, Party::Caller);
}
