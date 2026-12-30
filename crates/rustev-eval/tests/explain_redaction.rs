//! Spec 040, 3.13, with 028, 3.3.2: what an explanation shows under a policy.
//! SYNTHETIC only.
mod common;
mod explain_support;
use common::Retained;
use explain_support::*;
use rustev_contract::Document;
use rustev_contract::explanation::*;
use rustev_contract::redaction::{Action, FieldClass, RedactionPolicy};
use rustev_eval::explain::render_markdown;
use serde_json::{Value, json};

const TEXT: &str = "SYNTHETIC-PAGE-TEXT";

fn shows(e: &Explanation, token: &str) -> bool {
    let json = String::from_utf8(e.record_canonical().unwrap()).unwrap();
    json.contains(token) || render_markdown(e).contains(token)
}

/// `r`'s record proposing one text read from an acquired page through a
/// further step, whose item states `provenance`; the judgment read `inputs`.
fn acquired(r: &Retained, provenance: &str, inputs: Value) -> Value {
    let mut v = value(r);
    let digest = format!("sha256:{}", "1".repeat(64));
    let meta = json!({"grade": "cached", "provenance": [provenance], "sources": ["catalog"],
        "as_of_ms": {"ms": 900}, "basis": {"acquired": {"step": "lookup"}}});
    v["schema"] = json!("rustev.run/3");
    let core = &mut v["core"]["recorded"];
    core["schema"] = json!("rustev.evidence/2");
    core["acquisitions"] = json!([{"step": "lookup", "kind": "acquire", "outcome": "resolved",
        "stopped_by": "exhausted", "truncated": 0, "request_constructed": false,
        "items": [{"digest": digest, "meta": meta}],
        "tiers": [{"name": "lookup", "outcome": "ok", "relaxation": 0, "source": "catalog",
            "operation": "search", "request_constructed": false, "items_received": 1,
            "unique_items_added": 1, "duplicates": 0, "pages": []}]}]);
    for step in ["lookup", "filter"] {
        core["steps"]
            .as_array_mut()
            .unwrap()
            .push(json!({"step": step, "instance": [],
            "status": {"resolved": {"kind": "record", "derivation": "exact-derived"}}}));
    }
    core["judgment"]["lineage"] = json!({"inputs": inputs, "steps": ["filter", "lookup"]});
    *v.pointer_mut(PARAMS).unwrap() = json!({"note": {"text": TEXT}});
    v
}

fn class_of(e: &Explanation, claim: Claim) -> Option<FieldClass> {
    match &fact(e, claim).availability {
        Availability::NotAvailable(Unavailable::Redacted { field_class, .. }) => Some(*field_class),
        _ => None,
    }
}

#[tokio::test]
async fn acquired_text_takes_the_class_of_its_page() {
    let r = lodging().await;
    let field = value(&r)["core"]["recorded"]["inputs"][0]["field"].clone();
    let queries = [
        (Query::WhyOutcome, Claim::Outcome),
        (Query::TextOrigin, Claim::TextField),
    ];
    for (query, claim) in queries {
        // The default policy withholds every provenance class.
        let default = RedactionPolicy::default();
        let v = acquired(&r, "third-party", json!([]));
        let e = record_value(&r, &v, false, query.clone(), Some(&default));
        assert!(!shows(&e, TEXT), "{query:?}");
        assert_eq!(class_of(&e, claim), Some(FieldClass::ThirdParty));
        // Without a policy, and under one that allows the page's class, it
        // is shown.
        let v = acquired(&r, "system-of-record", json!([]));
        let allow = policy(FieldClass::Id, Action::Allow);
        for p in [None, Some(&allow)] {
            assert!(shows(&record_value(&r, &v, false, query.clone(), p), TEXT));
        }
        // An allowed input does not lift the class of what a page supplied.
        let mut v = acquired(&r, "third-party", json!([field]));
        v["core"]["recorded"]["inputs"][0]["status"]["resolved"]["provenance"] =
            json!("system-of-record");
        let e = record_value(&r, &v, false, query.clone(), Some(&allow));
        assert!(!shows(&e, TEXT));
        assert_eq!(class_of(&e, claim), Some(FieldClass::ThirdParty));
        // A lineage step the record does not hold.
        v["core"]["recorded"]["judgment"]["lineage"] = json!({"inputs": [], "steps": ["gone"]});
        let e = record_value(&r, &v, false, query.clone(), Some(&allow));
        assert_eq!(class_of(&e, claim), Some(FieldClass::AttributedClaim));
        // A literal the plan wrote has no source and stays shown.
        v["core"]["recorded"]["judgment"]["lineage"] = json!({"inputs": [], "steps": []});
        assert!(shows(
            &record_value(&r, &v, false, query, Some(&default)),
            TEXT
        ));
    }
}

#[tokio::test]
async fn a_comparison_takes_the_class_of_the_page_on_each_side() {
    let r = lodging().await;
    let run = |v: &Value| {
        let bytes = rustev_contract::canonical::record_canonical_bytes(v).unwrap();
        rustev_contract::run::RunRecord::parse(&bytes).unwrap()
    };
    let a = acquired(&r, "third-party", json!([]));
    let mut b = a.clone();
    *b.pointer_mut(PARAMS).unwrap() = json!({"note": {"text": "OTHER-PAGE-TEXT"}});
    let default = RedactionPolicy::default();
    for (redaction, shown) in [(None, true), (Some(&default), false)] {
        let options = rustev_eval::explain::ExplainOptions { redaction };
        let e = records(&run(&a), &run(&b), None, &options);
        assert_eq!(shows(&e, TEXT), shown);
        assert_eq!(shows(&e, "OTHER-PAGE-TEXT"), shown);
    }
}

/// Every class as in [`policy`], with `classes` set on top.
fn with(classes: &[(FieldClass, Action)]) -> RedactionPolicy {
    let mut p = policy(FieldClass::Id, Action::Allow);
    p.classes.extend(classes.iter().copied());
    p
}

/// The lodging record with every input from a system of record, whose class
/// these policies allow, one excluded candidate and one candidate cut by k.
async fn ranked() -> (Retained, Value) {
    let r = lodging().await;
    let mut v = value(&r);
    for i in v["core"]["recorded"]["inputs"].as_array_mut().unwrap() {
        i["status"]["resolved"]["provenance"] = json!("system-of-record");
    }
    for s in v["core"]["recorded"]["steps"].as_array_mut().unwrap() {
        if let Some(d) = s.pointer_mut("/status/resolved/derivation") {
            *d = json!("exact-derived");
        }
    }
    let params = v.pointer_mut(PARAMS).unwrap();
    params["eligibility"]["filtered"]["excluded"] =
        json!([{"id": "c-out", "reasons": ["no_step_free"]}]);
    params["eligibility"]["filtered"]["eligible"]
        .as_array_mut()
        .unwrap()
        .push(json!("c-cut"));
    params["shortlist"]["shortlist"]["truncated"] = json!(1);
    (r, v)
}

fn queries() -> Vec<Query> {
    vec![
        Query::WhyOutcome,
        Query::TextOrigin,
        Query::Models,
        selected("c-1"),
        excluded("c-out"),
        excluded("c-cut"),
        order("c-1", "c-2"),
    ]
}

fn cites(e: &Explanation) -> Vec<&str> {
    e.facts
        .iter()
        .flat_map(|f| &f.cites)
        .map(EvidencePath::as_str)
        .collect()
}

fn withheld_as(e: &Explanation, class: FieldClass) {
    let a = answer(e);
    assert_eq!(a["kind"], "not_available", "{a}");
    let id = a["outcome"].as_str().unwrap();
    let f = e.facts.iter().find(|f| f.id == id).unwrap();
    assert_eq!(f.claim, Claim::Outcome);
    assert!(
        matches!(&f.availability, Availability::NotAvailable(Unavailable::Redacted { field_class, .. }) if *field_class == class)
    );
}

#[tokio::test]
async fn an_answer_that_would_state_a_withheld_kind_is_not_available() {
    let (r, v) = ranked().await;
    let mut escalated = v.clone();
    escalated["core"]["recorded"]["judgment"]["outcome"] = json!({"escalate": {"reason": "r"}});
    for action in [Action::Drop, Action::Digest] {
        let p = with(&[(FieldClass::Enum, action)]);
        for v in [&v, &escalated] {
            for query in queries() {
                if matches!(query, Query::Models | Query::TextOrigin) {
                    continue;
                }
                let e = record_value(&r, v, true, query, Some(&p));
                withheld_as(&e, FieldClass::Enum);
                for c in cites(&e) {
                    assert!(!c.contains("/outcome/"), "{c}");
                }
                for word in [
                    "proposal,",
                    "is a proposal",
                    "escalation",
                    "\"first\"",
                    "\"by\"",
                ] {
                    assert!(!shows(&e, word), "{word}");
                }
            }
        }
        // An allowed value stays: the positions and the scores.
        let e = record_value(&r, &v, true, order("c-1", "c-2"), Some(&p));
        for claim in [
            Claim::PositionA,
            Claim::PositionB,
            Claim::ScoreA,
            Claim::ScoreB,
        ] {
            assert_eq!(fact(&e, claim).availability, Availability::Available);
        }
    }
    // The comparison's own class decides: numbers alone leave it shown.
    let p = with(&[(FieldClass::Number, Action::Drop)]);
    let e = record_value(&r, &v, true, order("c-1", "c-2"), Some(&p));
    assert_eq!(answer(&e)["kind"], "ordered");
    assert_eq!(answer(&e)["scopes"][0]["first"], "c-2");
}

#[tokio::test]
async fn names_the_plan_authored_are_withheld_everywhere() {
    let (r, v) = ranked().await;
    let p = with(&[(FieldClass::PlanMetadata, Action::Drop)]);
    let plain = policy(FieldClass::Id, Action::Allow);
    let rules = [
        "eligibility",
        "shortlist\"",
        "ranking\"",
        "no_step_free",
        "preference",
        "rule:",
        "policy/rules/",
        "/steps/",
        "/inputs/",
        "trip.",
    ];
    for query in queries() {
        for plan in [false, true] {
            let e = record_value(&r, &v, plan, query.clone(), Some(&p));
            let text = String::from_utf8(e.record_canonical().unwrap()).unwrap();
            for name in rules {
                assert!(!text.contains(name), "{query:?}: {name}");
            }
            let named = !matches!(query, Query::WhyOutcome | Query::TextOrigin | Query::Models);
            if named {
                withheld_as(&e, FieldClass::PlanMetadata);
            }
        }
    }
    // Under a policy that allows them they are there to be withheld.
    let e = record_value(&r, &v, true, selected("c-1"), Some(&plain));
    assert_eq!(answer(&e)["kind"], "selected");
    assert!(shows(&e, "ranking") && shows(&e, "policy/rules/"));
    // An allowed value stays: the score, with a path that stops at the names.
    let e = record_value(&r, &v, true, selected("c-1"), Some(&p));
    let score = fact(&e, Claim::Score);
    assert_eq!(score.availability, Availability::Available);
    assert!(score.value.is_number());
    assert!(
        score
            .cites
            .iter()
            .any(|c| c.as_str() == format!("record:{PARAMS}"))
    );
    // The components carry their names as keys, so they go as a whole.
    assert!(!e.facts.iter().any(|f| f.claim == Claim::Components));
}

#[tokio::test]
async fn numbers_are_withheld_inside_values_and_paths() {
    let (r, v) = ranked().await;
    let p = with(&[(FieldClass::Number, Action::Drop)]);
    for query in queries() {
        let e = record_value(&r, &v, true, query.clone(), Some(&p));
        for c in cites(&e) {
            let index = c
                .split('/')
                .skip(1)
                .any(|s| s.bytes().all(|b| b.is_ascii_digit()) && !s.is_empty());
            assert!(!index, "{query:?}: {c}");
        }
        for key in ["\"position\":1", "\"truncated\":1", "\"counts\":{"] {
            let text = String::from_utf8(e.record_canonical().unwrap()).unwrap();
            assert!(!text.contains(key), "{query:?}: {key}");
        }
    }
    // A request's own observations, in a request with no other number.
    let mut v = v;
    v["schema"] = json!("rustev.run/3");
    let i = v["requests"]
        .as_array()
        .unwrap()
        .iter()
        .position(|r| r["instance"] == json!([]));
    let i = i.unwrap_or(0);
    let request = &mut v["requests"][i];
    let step = request["step"].clone();
    let instance = request["instance"].clone();
    request["result"] = json!("not_supplied");
    request["attempts"] = json!([]);
    request["transitions"] = json!([]);
    request["optimization"] = json!({"mechanism": "memory_cache", "key_schema_version": 1,
        "outcome": "refused", "age_ms": 777_777, "invalidation_generation": 99,
        "charge_owner": false, "allocated_charge_units": 0, "shared_liability_units": 0});
    let core = &mut v["core"]["recorded"];
    let step = format!("step:{}", step.as_str().unwrap());
    core["judgment"]["outcome"] = json!({"unresolved": {"missing_evidence": {"fields": [step]}}});
    core["judgment"]["trace"] = json!([]);
    let plain = policy(FieldClass::Id, Action::Allow);
    for (p, shown) in [(&plain, true), (&p, false)] {
        let e = record_value(&r, &v, false, Query::WhyOutcome, Some(p));
        assert_eq!(shows(&e, "777777"), shown, "{instance}");
    }
}

#[tokio::test]
async fn names_inside_an_unresolved_reason_are_withheld() {
    let (r, mut v) = ranked().await;
    let p = with(&[(FieldClass::PlanMetadata, Action::Drop)]);
    let plain = policy(FieldClass::Id, Action::Allow);
    for reason in [
        json!({"abstained": {"rule": "AUTHORED-NAME"}}),
        json!({"unsupported": {"capability": "AUTHORED-NAME"}}),
        json!({"conflict": {"facts": ["AUTHORED-NAME"]}}),
        json!({"budget_exhausted": {"resource": "AUTHORED-NAME"}}),
        json!({"missing_evidence": {"fields": ["AUTHORED-NAME"]}}),
    ] {
        v["core"]["recorded"]["judgment"]["outcome"] = json!({"unresolved": reason});
        for (p, shown) in [(&plain, true), (&p, false)] {
            let e = record_value(&r, &v, false, Query::WhyOutcome, Some(p));
            assert_eq!(shows(&e, "AUTHORED-NAME"), shown, "{reason}");
        }
    }
}

#[tokio::test]
async fn a_cut_leaves_names_cut_and_digests_whole_or_withheld() {
    let (r, v) = ranked().await;
    let plan_id = v["plan_id"].as_str().unwrap();
    for bytes in [1, 4, 70, 71] {
        let p = with(&[
            (FieldClass::PlanMetadata, Action::Truncate { bytes }),
            (FieldClass::ContentDigest, Action::Truncate { bytes }),
            (FieldClass::Id, Action::Truncate { bytes }),
        ]);
        for query in queries() {
            // `record_value` also proves the document parses and its paths
            // resolve.
            let e = record_value(&r, &v, true, query.clone(), Some(&p));
            let whole = bytes >= 71;
            let side = &e.sides[0];
            assert_eq!(shows(&e, plan_id), whole, "{query:?} {bytes}");
            assert_eq!(side.plan.is_some(), whole);
            assert_eq!(matches!(side.plan_id, Item::String(_)), whole);
            assert_eq!(matches!(side.record, DigestRef::Digest(_)), whole);
            // No part of a digest is shown either.
            if !whole {
                assert!(!shows(&e, &plan_id[..12]), "{query:?} {bytes}");
            }
            for l in e.facts.iter().filter_map(|f| f.lineage.as_ref()) {
                assert!(
                    l.inputs
                        .iter()
                        .chain(&l.steps)
                        .all(|n| n.len() <= bytes as usize)
                );
            }
        }
        let e = record_value(&r, &v, true, selected("c-1"), Some(&p));
        let params: Vec<String> = answer(&e)["scopes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s["param"].as_str().unwrap().to_string())
            .collect();
        assert!(
            !params.is_empty()
                && params
                    .iter()
                    .all(|p| !p.is_empty() && p.len() <= bytes as usize)
        );
        assert_eq!(
            cites(&e).iter().any(|c| c.contains("/params/")),
            bytes >= 11,
            "{bytes}"
        );
    }
}

#[tokio::test]
async fn a_parameter_named_like_a_record_member_takes_its_own_class() {
    let (r, mut v) = ranked().await;
    let p = with(&[(FieldClass::SystemOfRecord, Action::Truncate { bytes: 4 })]);
    for name in ["description", "subject", "to", "kind", "record"] {
        *v.pointer_mut(PARAMS).unwrap() = json!({name: {"text": "SYNTHETIC-TEXT"},
            "nested": {"list": [{"record": {name: {"text": "SYNTHETIC-TEXT"}}}]}});
        for query in [Query::WhyOutcome, Query::TextOrigin] {
            let e = record_value(&r, &v, false, query, Some(&p));
            assert!(!shows(&e, "SYNTH-") && !shows(&e, "SYNTHETIC"), "{name}");
            assert!(shows(&e, "\"SYNT\""), "{name}");
        }
    }
}

#[tokio::test]
async fn a_comparison_withholds_names_and_numbers_in_its_paths() {
    let (_, v) = ranked().await;
    let run = |v: &Value| {
        let bytes = rustev_contract::canonical::record_canonical_bytes(v).unwrap();
        rustev_contract::run::RunRecord::parse(&bytes).unwrap()
    };
    let mut w = v.clone();
    w.pointer_mut(&format!("{PARAMS}/ranking/ranking/entries/0"))
        .unwrap()["score"] = json!(0.9);
    w["requests"][0]["attempts"][0]["ended_ms"] = json!(9_999);
    for class in [FieldClass::PlanMetadata, FieldClass::Number] {
        let p = with(&[(class, Action::Drop)]);
        let options = rustev_eval::explain::ExplainOptions {
            redaction: Some(&p),
        };
        let e = records(&run(&v), &run(&w), None, &options);
        assert_eq!(answer(&e)["kind"], "diverged");
        for c in cites(&e) {
            if class == FieldClass::Number {
                assert!(
                    !c.split('/')
                        .any(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())),
                    "{c}"
                );
            } else {
                assert!(!c.contains("/steps/") && !c.contains("/inputs/"), "{c}");
            }
        }
        let text = String::from_utf8(e.record_canonical().unwrap()).unwrap();
        assert!(!text.contains("\"position\":") && !text.contains("\"ranking\":"));
        // The subject of an attempt names its step and counts the attempt.
        assert!(!text.contains("#/0/ended_ms"), "{text}");
        assert!(e.facts.iter().any(|f| {
            f.claim == Claim::ObservationDifference
                && f.value["subject"]["not_available"]["field_class"] == json!(class)
        }));
    }
}

#[tokio::test]
async fn the_label_of_an_input_source_is_an_identifier() {
    let v = value(&lodging().await);
    let run = |v: &Value| {
        let bytes = rustev_contract::canonical::record_canonical_bytes(v).unwrap();
        rustev_contract::run::RunRecord::parse(&bytes).unwrap()
    };
    let (mut a, mut b) = (v.clone(), v);
    for (v, label) in [(&mut a, "SYNTHETIC-LABEL-A"), (&mut b, "SYNTHETIC-LABEL-B")] {
        v["core"]["recorded"]["inputs"][0]["status"]["resolved"]["source"] = json!(label);
    }
    let status = |redaction: Option<&RedactionPolicy>| {
        let options = rustev_eval::explain::ExplainOptions { redaction };
        let e = records(&run(&a), &run(&b), None, &options);
        let f = e.facts.iter().find(|f| {
            f.claim == Claim::Difference && f.cites.iter().any(|c| c.as_str().contains("/inputs/"))
        });
        (f.unwrap().clone(), e)
    };
    // Shown without a policy and where the policy allows an id.
    for p in [None, Some(&policy(FieldClass::Id, Action::Allow))] {
        let (f, e) = status(p);
        assert_eq!(
            f.value["a"]["resolved"]["source"],
            json!("SYNTHETIC-LABEL-A")
        );
        assert!(shows(&e, "SYNTHETIC-LABEL-B"));
    }
    // An id is digested by default, which an explanation withholds; the
    // difference is still stated.
    for (p, action) in [
        (RedactionPolicy::default(), "digest"),
        (policy(FieldClass::Id, Action::Drop), "drop"),
    ] {
        let (f, e) = status(Some(&p));
        assert!(!shows(&e, "SYNTHETIC-LABEL"), "{action}");
        for side in ["a_state", "b_state"] {
            assert_eq!(f.value[side]["not_available"]["field_class"], json!("id"));
            assert_eq!(f.value[side]["not_available"]["action"], json!(action));
        }
    }
    // Cut as an id is.
    let p = policy(FieldClass::Id, Action::Truncate { bytes: 4 });
    let (f, e) = status(Some(&p));
    assert_eq!(f.value["a"]["resolved"]["source"], json!("SYNT"));
    assert!(f.truncated.is_some() && !shows(&e, "SYNTHETIC-LABEL"));
}
