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
