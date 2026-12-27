//! Spec 033, 3.3 to 3.7 and section 5's evaluation rows: checks and their
//! consequences, terminal precedence, `provenance_within`, `needs_input`,
//! and the action of every outcome and notice in `rustev.judgment/2`.
//! SYNTHETIC definitions and snapshots only.

use rustev_contract::Document;
use rustev_contract::actionability::{
    Action, Cause, CauseProvenance, CheckStatus, Override, OverrideBasis, Party, Remediation,
};
use rustev_contract::definition::{Definition, ProvenanceClass as P};
use rustev_contract::evidence::EvidenceRecord;
use rustev_contract::judgment::{Judgment, NoticeKind, Outcome, Unresolved};
use rustev_contract::snapshot::Snapshot;
use rustev_contract::time::Timestamp;
use rustev_core::{Evaluation, compile};

const NOW: i64 = 1_800_000_000_000;
const PAST: i64 = NOW - 86_400_000;
const FUTURE: i64 = NOW + 86_400_000;

fn base() -> serde_json::Value {
    serde_json::json!({
        "schema": "rustev.definition/2",
        "name": "trip-search", "version": "1.0.0", "package": "synthetic",
        "inputs": [
            { "name": "trip.window",
              "type": { "record": { "fields": [{ "name": "start", "type": "timestamp" }] } },
              "provenance": ["user-supplied", "model-derived"], "freshness": "not_required" },
            { "name": "account.region", "type": { "text": { "max_bytes": 16 } },
              "provenance": ["system-of-record"], "freshness": { "max_age_ms": 1000 } },
            { "name": "trip.party", "type": "integer",
              "provenance": ["user-supplied", "third-party"], "freshness": "not_required" }
        ],
        "steps": [],
        "policy": {
            "on_unresolved": [
                { "target": "input:trip.window", "reasons": "any", "action": "as_unmet" }],
            "rules": [
                { "id": "dated", "when": { "exact": { "present": "input:trip.window" } },
                  "then": { "propose": { "action": "search_dated", "params": [] } } },
                { "id": "undated", "when": "always",
                  "then": { "propose": { "action": "search_undated", "params": [] } } }
            ],
            "adjustments": []
        },
        "limits": { "max_semantic_requests": 0, "on_excess": "refuse", "max_projection_bytes": 1024,
                    "distribution_tolerance": "0.01", "deadline_ms": 1000 },
        "actionability": {
            "caller_controlled": ["user-supplied"],
            "remediations": [{ "code": "send_future_window", "for": "caller", "params": [] }],
            "questions": [{ "id": "ask_window", "fields": ["trip.window"], "text": "When do you travel?" }],
            "constraint_groups": [],
            "checks": [{
                "id": "future_window", "subject": "trip.window",
                "test": { "cmp": { "left": { "ref": "input:trip.window/start" }, "op": "gt",
                                   "right": { "ref": "now" } } },
                "on_fail": {
                    "by_provenance": {
                        "user-supplied": { "refuse": { "remediation": "send_future_window" } },
                        "model-derived": { "drop_field": { "notice": "inferred_window_dropped" } } },
                    "default": "none" } }]
        }
    })
}

fn window(start: i64, class: &str) -> serde_json::Value {
    serde_json::json!({ "field": "trip.window", "value": { "start": start }, "provenance": class,
                        "as_of_ms": NOW - 10, "source": "s" })
}

fn region(age: i64) -> serde_json::Value {
    serde_json::json!({ "field": "account.region", "value": "eu", "provenance": "system-of-record",
                        "as_of_ms": NOW - age, "source": "crm" })
}

fn decide(def: &serde_json::Value, entries: Vec<serde_json::Value>) -> (Judgment, EvidenceRecord) {
    let def = Definition::parse(&serde_json::to_vec(def).unwrap()).unwrap();
    let compiled = compile(&def, &[], &[]).expect("compiles");
    let snapshot = Snapshot::parse(
        &serde_json::to_vec(
            &serde_json::json!({ "schema": "rustev.snapshot/2", "entries": entries }),
        )
        .unwrap(),
    )
    .unwrap();
    let ev = Evaluation::start(&compiled, &snapshot, Timestamp::from_ms(NOW).unwrap()).unwrap();
    assert!(ev.pending().is_empty(), "no semantic request");
    let (j, e) = ev.finish("d-1").unwrap();
    assert_eq!(j.schema, "rustev.judgment/2");
    // Both documents parse back from their canonical bytes.
    Judgment::parse(&j.record_canonical().unwrap()).unwrap();
    EvidenceRecord::parse(&e.record_canonical().unwrap()).unwrap();
    (j, e)
}

fn observed(field: &str, class: P) -> Cause {
    Cause::Input {
        field: field.into(),
        provenance: CauseProvenance::Observed { class },
    }
}

#[test]
fn a_caller_supplied_past_window_is_refused_and_addressed_to_the_caller() {
    let (j, e) = decide(&base(), vec![window(PAST, "user-supplied")]);
    let Outcome::Refused {
        refusals,
        addressed_to,
    } = &j.outcome
    else {
        panic!("{:?}", j.outcome)
    };
    assert_eq!(*addressed_to, Party::Caller);
    let r = &refusals[0];
    assert_eq!(
        (r.check.as_str(), r.subject.as_str()),
        ("future_window", "trip.window")
    );
    assert_eq!(
        (r.action.addressed_to, r.action.computed),
        (Party::Caller, Party::Caller)
    );
    assert_eq!(
        r.action.remediation,
        Remediation::code("send_future_window")
    );
    assert_eq!(
        r.action.caused_by,
        vec![observed("trip.window", P::UserSupplied)]
    );
    assert!(!r.action.transient);
    assert_eq!(r.action.override_, Override::None);
    // No step ran and the policy did not run.
    assert_eq!(j.trace, ["check:future_window"]);
    let checks = e.checks.unwrap();
    assert!(
        matches!(&checks[0].status, CheckStatus::Failed { class: P::UserSupplied, consequence } if consequence == "refuse")
    );
}

#[test]
fn a_model_derived_past_window_is_dropped_and_the_decision_continues() {
    let (j, e) = decide(&base(), vec![window(PAST, "model-derived")]);
    assert!(matches!(&j.outcome, Outcome::Propose { action, .. } if action == "search_undated"));
    let n = j
        .notices
        .iter()
        .find(|n| n.kind == NoticeKind::FieldDropped)
        .unwrap();
    assert_eq!(
        (n.subject.as_str(), n.reason.as_str()),
        ("input:trip.window", "inferred_window_dropped")
    );
    let a = n.action.as_ref().unwrap();
    assert_eq!(a.addressed_to, Party::Host);
    assert_eq!(a.caused_by, vec![observed("trip.window", P::ModelDerived)]);
    let input = e.inputs.iter().find(|i| i.field == "trip.window").unwrap();
    assert_eq!(
        input.dropped.as_ref().map(|d| d.check.as_str()),
        Some("future_window")
    );
}

#[test]
fn a_future_window_passes() {
    let (j, e) = decide(&base(), vec![window(FUTURE, "user-supplied")]);
    assert!(matches!(&j.outcome, Outcome::Propose { action, .. } if action == "search_dated"));
    assert_eq!(e.checks.unwrap()[0].status, CheckStatus::Passed);
}

#[test]
fn a_missing_subject_is_not_evaluated() {
    let (j, e) = decide(&base(), vec![]);
    assert!(matches!(&j.outcome, Outcome::Propose { action, .. } if action == "search_undated"));
    assert!(matches!(
        &e.checks.unwrap()[0].status,
        CheckStatus::NotEvaluated {
            reason: Unresolved::MissingEvidence { .. }
        }
    ));
}

#[test]
fn a_test_reading_a_stale_input_is_unevaluable_and_its_subject_stale() {
    let mut def = base();
    def["actionability"]["checks"][0]["test"] = serde_json::json!({ "all": [
        { "cmp": { "left": { "ref": "input:trip.window/start" }, "op": "gt", "right": { "ref": "now" } } },
        { "present": "input:account.region" } ] });
    def["actionability"]["remediations"][0]["for"] = serde_json::json!("upstream");
    def["policy"]["on_unresolved"] = serde_json::json!([
        { "target": "input:trip.window", "reasons": "any", "action": "propagate" }]);
    let (j, e) = decide(&def, vec![window(FUTURE, "user-supplied"), region(5000)]);
    assert!(matches!(&e.checks.unwrap()[0].status,
        CheckStatus::Unevaluable { reason: Unresolved::StaleEvidence { fields } } if fields == &["account.region"]));
    let Outcome::UnresolvedAction { reason, action } = &j.outcome else {
        panic!("{:?}", j.outcome)
    };
    assert_eq!(reason, &Unresolved::stale(["account.region".to_string()]));
    assert_eq!(action.addressed_to, Party::Upstream);
    assert_eq!(
        action.caused_by,
        vec![observed("account.region", P::SystemOfRecord)]
    );
}

#[test]
fn the_first_terminal_check_decides_and_refusals_are_all_listed() {
    let mut def = base();
    let check = |id: &str, k: serde_json::Value| {
        serde_json::json!({
        "id": id, "subject": "trip.window",
        "test": { "cmp": { "left": { "ref": "input:trip.window/start" }, "op": "gt", "right": { "ref": "now" } } },
        "on_fail": {
            "by_provenance": {
                "user-supplied": k,
                "model-derived": { "continue_with_notice": { "notice": "inferred" } } },
            "default": "none" } })
    };
    def["actionability"]["checks"] = serde_json::json!([
        check(
            "noted",
            serde_json::json!({ "continue_with_notice": { "notice": "past_window" } })
        ),
        check(
            "second",
            serde_json::json!({ "refuse": { "remediation": "send_future_window" } })
        ),
        check(
            "third",
            serde_json::json!({ "refuse": { "remediation": "send_future_window" } })
        ),
    ]);
    let (j, _) = decide(&def, vec![window(PAST, "user-supplied")]);
    let Outcome::Refused { refusals, .. } = &j.outcome else {
        panic!("{:?}", j.outcome)
    };
    let ids: Vec<&str> = refusals.iter().map(|r| r.check.as_str()).collect();
    assert_eq!(ids, ["second", "third"]);
    assert!(
        j.notices
            .iter()
            .any(|n| n.kind == NoticeKind::CheckNotice && n.reason == "past_window")
    );
}

#[test]
fn an_abstain_consequence_is_addressed_to_no_one() {
    let mut def = base();
    def["actionability"]["checks"][0]["on_fail"]["by_provenance"]["user-supplied"] =
        serde_json::json!("abstain");
    let (j, _) = decide(&def, vec![window(PAST, "user-supplied")]);
    let Outcome::UnresolvedAction { reason, action } = &j.outcome else {
        panic!("{:?}", j.outcome)
    };
    assert_eq!(
        reason,
        &Unresolved::Abstained {
            rule: "future_window".into()
        }
    );
    assert_eq!(
        action.caused_by,
        vec![Cause::Policy {
            site: "check:future_window".into()
        }]
    );
    assert_eq!(action.addressed_to, Party::None);
    assert!(!action.transient);
}

#[test]
fn a_declared_override_is_recorded_beside_the_computed_party() {
    let mut def = base();
    def["actionability"]["checks"][0]["on_fail"]["by_provenance"]["model-derived"] = serde_json::json!(
        { "drop_field": { "notice": "inferred_window_dropped",
                          "address": { "to": "upstream", "reason": "partner_outage" } } });
    let (j, _) = decide(&def, vec![window(PAST, "model-derived")]);
    let a = j
        .notices
        .iter()
        .find(|n| n.kind == NoticeKind::FieldDropped)
        .unwrap()
        .action
        .clone()
        .unwrap();
    assert_eq!((a.addressed_to, a.computed), (Party::Upstream, Party::Host));
    assert_eq!(
        a.override_,
        Override::Applied {
            to: Party::Upstream,
            basis: OverrideBasis::Declared,
            reason: "partner_outage".into()
        }
    );
}

#[test]
fn needs_input_carries_literal_questions_and_a_reproducible_continuation() {
    let mut def = base();
    def["policy"]["rules"] = serde_json::json!([
        { "id": "ask", "when": "always",
          "then": { "needs_input": { "fields": ["trip.window"], "questions": ["ask_window"] } } }]);
    let (j, _) = decide(&def, vec![]);
    let Outcome::NeedsInput(n) = &j.outcome else {
        panic!("{:?}", j.outcome)
    };
    assert_eq!(n.questions[0].text, "When do you travel?");
    assert_eq!(n.action.addressed_to, Party::Caller);
    // Recomputed independently from 3.7.4's definition.
    let bytes = rustev_contract::canonical::record_canonical_bytes(&serde_json::json!({
        "plan_id": j.plan_id.to_string(), "snapshot_id": j.snapshot_id.to_string(),
        "evaluation_time_ms": NOW, "site": "rule:ask",
        "fields": ["trip.window"], "questions": ["ask_window"] }))
    .unwrap();
    let want = rustev_contract::canonical::tagged_digest("rustev.continuation/1", &bytes);
    assert_eq!(n.continuation.to_string(), want);
}

#[test]
fn provenance_within_branches_on_the_accepted_entry() {
    let mut def = base();
    def["actionability"]["checks"] = serde_json::json!([]);
    def["policy"]["rules"] = serde_json::json!([
        { "id": "from_caller",
          "when": { "provenance_within": { "ref": "input:trip.window", "classes": ["user-supplied"] } },
          "then": { "propose": { "action": "caller_window", "params": [] } } },
        { "id": "other", "when": "always", "then": { "propose": { "action": "other", "params": [] } } }]);
    def["policy"]["on_unresolved"] = serde_json::json!([
        { "target": "input:trip.window", "reasons": "any", "action": "as_unmet" }]);
    let (j, _) = decide(&def, vec![window(FUTURE, "user-supplied")]);
    assert!(matches!(&j.outcome, Outcome::Propose { action, .. } if action == "caller_window"));
    let (j, _) = decide(&def, vec![window(FUTURE, "model-derived")]);
    assert!(matches!(&j.outcome, Outcome::Propose { action, .. } if action == "other"));
}

#[test]
fn a_remediation_parameter_reading_an_unresolved_input_is_none() {
    let mut def = base();
    def["actionability"]["remediations"] = serde_json::json!([
        { "code": "send_future_window", "for": "caller", "params": [{ "name": "party", "type": "integer" }] }]);
    def["actionability"]["checks"][0]["on_fail"]["by_provenance"]["user-supplied"] = serde_json::json!(
        { "refuse": { "remediation": { "code": "send_future_window",
                                       "params": { "party": { "ref": "input:trip.party" } } } } });
    let (j, _) = decide(&def, vec![window(PAST, "user-supplied")]);
    let Outcome::Refused { refusals, .. } = &j.outcome else {
        panic!("{:?}", j.outcome)
    };
    assert_eq!(refusals[0].action.remediation, Remediation::None);
    assert_eq!(
        refusals[0].action.addressed_to,
        Party::Caller,
        "the action is otherwise unchanged"
    );
}

/// `base` with the caller's branch of `future_window` replaced by `k`.
fn on_user_window(k: serde_json::Value) -> serde_json::Value {
    let mut def = base();
    def["actionability"]["checks"][0]["on_fail"]["by_provenance"]["user-supplied"] = k;
    def
}

fn party(value: serde_json::Value, class: &str) -> serde_json::Value {
    serde_json::json!({ "field": "trip.party", "value": value, "provenance": class,
                        "as_of_ms": NOW - 10, "source": class })
}

fn unresolved(def: &serde_json::Value, entries: Vec<serde_json::Value>) -> (Unresolved, Action) {
    match decide(def, entries).0.outcome {
        Outcome::UnresolvedAction { reason, action } => (reason, action),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_refusal_names_every_input_its_check_read() {
    // 3.5.6: the caller's window and the system's region both decided it.
    let mut def = on_user_window(serde_json::json!({ "refuse": { "remediation": "retry" } }));
    let test = def["actionability"]["checks"][0]["test"].take();
    def["actionability"]["checks"][0]["test"] = serde_json::json!({ "all": [test,
        { "cmp": { "left": { "ref": "input:account.region" }, "op": "eq",
                   "right": { "lit": { "text": "us" } } } }] });
    let (j, _) = decide(&def, vec![window(FUTURE, "user-supplied"), region(10)]);
    let Outcome::Refused {
        refusals,
        addressed_to,
    } = &j.outcome
    else {
        panic!("{:?}", j.outcome)
    };
    let a = &refusals[0].action;
    // Sorted by their canonical bytes (3.5.2).
    assert_eq!(
        a.caused_by,
        [
            observed("account.region", P::SystemOfRecord),
            observed("trip.window", P::UserSupplied)
        ]
    );
    assert_eq!(
        (a.computed, a.addressed_to, *addressed_to),
        (Party::Upstream, Party::Upstream, Party::Upstream)
    );
}

#[test]
fn a_refused_outcome_combines_the_parties_of_its_refusals() {
    // 3.5.1: the strongest effective party, wherever its refusal stands.
    for (address, want) in [
        (None, Party::Caller),
        (Some("none"), Party::Caller),
        (Some("host"), Party::Host),
        (Some("upstream"), Party::Upstream),
    ] {
        let mut def = base();
        let mut second = def["actionability"]["checks"][0].clone();
        second["id"] = serde_json::json!("second");
        if let Some(to) = address {
            second["on_fail"]["by_provenance"]["user-supplied"]["refuse"]["address"] =
                serde_json::json!({ "to": to, "reason": "moved" });
        }
        def["actionability"]["checks"]
            .as_array_mut()
            .unwrap()
            .push(second);
        for swap in [false, true] {
            if swap {
                def["actionability"]["checks"]
                    .as_array_mut()
                    .unwrap()
                    .reverse();
            }
            let (j, _) = decide(&def, vec![window(PAST, "user-supplied")]);
            let Outcome::Refused {
                refusals,
                addressed_to,
            } = &j.outcome
            else {
                panic!("{:?}", j.outcome)
            };
            assert_eq!(refusals.len(), 2);
            assert_eq!(*addressed_to, want, "{address:?} swapped {swap}");
        }
    }
}

#[test]
fn a_remediation_for_another_party_moves_the_outcome() {
    // 3.5.3: basis `remediation`, unless the author gave an override.
    let mut def = base();
    def["actionability"]["remediations"][0]["for"] = serde_json::json!("host");
    for declared in [false, true] {
        if declared {
            def["actionability"]["checks"][0]["on_fail"]["by_provenance"]["user-supplied"]["refuse"]
                ["address"] = serde_json::json!({ "to": "upstream", "reason": "partner_outage" });
        }
        let (j, _) = decide(&def, vec![window(PAST, "user-supplied")]);
        let Outcome::Refused { refusals, .. } = &j.outcome else {
            panic!("{:?}", j.outcome)
        };
        let a = &refusals[0].action;
        let (to, basis, reason) = if declared {
            (Party::Upstream, OverrideBasis::Declared, "partner_outage")
        } else {
            (
                Party::Host,
                OverrideBasis::Remediation,
                "send_future_window",
            )
        };
        assert_eq!((a.computed, a.addressed_to), (Party::Caller, to));
        assert_eq!(
            a.override_,
            Override::Applied {
                to,
                basis,
                reason: reason.into()
            }
        );
        assert_eq!(a.remediation, Remediation::code("send_future_window"));
    }
}

#[test]
fn propagate_with_applies_its_remediation_and_address() {
    // 3.5.5, on a missing window whose computed party is the host.
    let mut def = base();
    def["actionability"]["remediations"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({ "code": "ask_partner", "for": "upstream", "params": [] }));
    let fields = Remediation::with(
        "provide_fields",
        [(
            "fields".to_string(),
            Remediation::texts(["trip.window".to_string()]),
        )],
    );
    for (action, remediation, basis, reason) in [
        (
            serde_json::json!({ "propagate_with": { "remediation": "ask_partner" } }),
            Remediation::code("ask_partner"),
            OverrideBasis::Remediation,
            "ask_partner",
        ),
        (
            serde_json::json!({ "propagate_with": {
                "address": { "to": "upstream", "reason": "partner_outage" } } }),
            fields,
            OverrideBasis::Declared,
            "partner_outage",
        ),
    ] {
        def["policy"]["on_unresolved"][0]["action"] = action;
        let (reason_got, a) = unresolved(&def, vec![]);
        assert_eq!(reason_got, Unresolved::missing(["trip.window".to_string()]));
        assert_eq!((a.computed, a.addressed_to), (Party::Host, Party::Upstream));
        assert_eq!(a.remediation, remediation);
        assert_eq!(
            a.override_,
            Override::Applied {
                to: Party::Upstream,
                basis,
                reason: reason.into()
            }
        );
    }
}

#[test]
fn each_input_reason_names_its_causes_and_computed_remediation() {
    // 3.5.6 and 3.6.2; a conflict lists every entry's observed class.
    let user = || observed("trip.party", P::UserSupplied);
    for (target, entries, code, key, causes, computed) in [
        (
            "trip.party",
            vec![
                party(1.into(), "user-supplied"),
                party(2.into(), "third-party"),
            ],
            "resolve_conflict",
            "facts",
            vec![observed("trip.party", P::ThirdParty), user()],
            Party::Upstream,
        ),
        (
            "trip.party",
            vec![party("two".into(), "user-supplied")],
            "correct_fields",
            "fields",
            vec![user()],
            Party::Caller,
        ),
        (
            "account.region",
            vec![region(5000)],
            "refresh_fields",
            "fields",
            vec![observed("account.region", P::SystemOfRecord)],
            Party::Upstream,
        ),
    ] {
        let mut def = base();
        def["policy"]["on_unresolved"][0] = serde_json::json!(
            { "target": format!("input:{target}"), "reasons": "any", "action": "propagate" });
        def["policy"]["rules"] = serde_json::json!([{ "id": "only", "when": "always",
            "then": { "propose": { "action": "go", "params": [] } } }]);
        let (_, a) = unresolved(&def, entries);
        assert_eq!(a.caused_by, causes, "{code}");
        assert_eq!((a.computed, a.addressed_to), (computed, computed), "{code}");
        assert_eq!(
            a.remediation,
            Remediation::with(
                code,
                [(key.to_string(), Remediation::texts([target.to_string()]))]
            )
        );
        assert!(!a.transient, "{code}");
    }
}

#[test]
fn the_first_failing_terminal_check_decides_across_kinds() {
    // 3.4.6: outcome, trace and lineage are the first failing check's.
    let kinds = [
        serde_json::json!({ "refuse": { "remediation": "retry" } }),
        serde_json::json!("abstain"),
        serde_json::json!({ "escalate": { "reason": "past" } }),
    ];
    for (i, first) in kinds.iter().enumerate() {
        for (n, second) in kinds.iter().enumerate().filter(|(n, _)| *n != i) {
            let mut def = on_user_window(first.clone());
            let mut later = def["actionability"]["checks"][0].clone();
            later["id"] = serde_json::json!("later");
            later["on_fail"]["by_provenance"]["user-supplied"] = second.clone();
            later["test"] = serde_json::json!({ "all": [
                { "present": "input:trip.party" }, later["test"].take()] });
            def["actionability"]["checks"]
                .as_array_mut()
                .unwrap()
                .push(later);
            let (j, e) = decide(
                &def,
                vec![
                    window(PAST, "user-supplied"),
                    party(1.into(), "user-supplied"),
                ],
            );
            let decided = match &j.outcome {
                Outcome::Refused { refusals, .. } => {
                    assert_eq!(refusals.len(), 1);
                    0
                }
                Outcome::UnresolvedAction { .. } => 1,
                Outcome::Escalate { .. } => 2,
                other => panic!("{other:?}"),
            };
            assert_eq!(decided, i, "then {n}");
            assert_eq!(j.trace, ["check:future_window"]);
            assert_eq!(j.lineage.inputs, ["trip.window"]);
            // The later check still ran and is in evidence.
            assert!(matches!(
                e.checks.unwrap()[1].status,
                CheckStatus::Failed { .. }
            ));
        }
    }
}

#[test]
fn a_checks_subject_is_a_cause_though_its_test_does_not_read_it() {
    // 3.5.6 and 3.8.3: the region decided it, and the window is its subject.
    let mut def = base();
    def["actionability"]["checks"][0]["on_fail"]["by_provenance"]["user-supplied"] =
        serde_json::json!({ "refuse": { "remediation": "retry" } });
    def["actionability"]["checks"][0]["test"] = serde_json::json!({ "cmp": {
        "left": { "ref": "input:account.region" }, "op": "eq",
        "right": { "lit": { "text": "us" } } } });
    let (j, _) = decide(&def, vec![window(FUTURE, "user-supplied"), region(10)]);
    let Outcome::Refused { refusals, .. } = &j.outcome else {
        panic!("{:?}", j.outcome)
    };
    assert_eq!(
        refusals[0].action.caused_by,
        [
            observed("account.region", P::SystemOfRecord),
            observed("trip.window", P::UserSupplied)
        ]
    );
}
