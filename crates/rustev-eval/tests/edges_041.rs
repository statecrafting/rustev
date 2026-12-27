//! Spec 041, 3.3.2, 3.4.5 to 3.4.7, 3.5.2, 3.7.5 and 3.8.3: the edges of
//! gold bounds, constraint references, origin metrics, scores and judge
//! levels. Hand-computed over synthetic evidence.

mod common;

use std::collections::BTreeMap;

use common::{
    Probe, config_for, decision, embedded, run_and_capture, scope, support_fixture, support_rules,
    support_snapshot, unlimited,
};
use rustev_contract::eval_report::Split;
use rustev_contract::evidence::EvidenceRecord;
use rustev_contract::ids::SnapshotId;
use rustev_contract::judgment::{Derivation, OutValue, Shortlist};
use rustev_contract::plan::Plan;
use rustev_eval::bundle::BundleInput;
use rustev_eval::dataset::{DatasetCase, Label};
use rustev_eval::eval_cases::CaseMeasure;
use rustev_eval::gold::Gold;
use rustev_eval::judge::judge_scores;
use rustev_eval::measured::{NewMetric, Scope, metrics};
use rustev_eval::measures::{FieldDecl, Measures};
use rustev_eval::origin::{OriginCase, origin_metrics};
use rustev_eval::resolve::NoExternal;
use rustev_eval::scores::{ScoreOutcome, checked, score_ok};
use rustev_eval::scoring::{OriginFamily, ScorerDescriptor, ScorerOutput};
use serde_json::{Value, json};

const GOLDEN: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../rustev-core/tests/golden/");

fn golden(name: &str) -> Value {
    serde_json::from_slice(&std::fs::read(format!("{GOLDEN}{name}")).unwrap()).unwrap()
}
fn plan(v: Value) -> Plan {
    serde_json::from_value(v).unwrap()
}
fn evidence(v: Value) -> EvidenceRecord {
    serde_json::from_value(v).unwrap()
}
fn case(gold: Option<Value>) -> DatasetCase {
    DatasetCase {
        id: "c".into(),
        source: "c".into(),
        snapshot: SnapshotId::parse(&format!("sha256:{}", "0".repeat(64))).unwrap(),
        split: Split::FinalTest,
        label: Label::Missing,
        subgroups: vec![],
        gold: gold.map(|g| serde_json::from_value(g).unwrap()),
    }
}
fn find<'a>(out: &'a [NewMetric], name: &str) -> &'a NewMetric {
    out.iter()
        .find(|m| m.metric.name == name)
        .unwrap_or_else(|| panic!("no {name}"))
}
fn breakdown(m: &NewMetric) -> Vec<(&str, u64)> {
    m.count
        .breakdown
        .iter()
        .map(|(k, v)| (k.as_str(), *v))
        .collect()
}
fn count(num: u64, den: u64) -> Option<CaseMeasure> {
    Some(CaseMeasure::Count { num, den })
}

// Constraints.

/// One `all_at_k` constraint on `city` over the shortlist `list` of one
/// case: its measure, and what it excluded.
fn constraint(
    test: Value,
    against: Value,
    items: Value,
    list: &[&str],
    allowed: Option<OutValue>,
) -> NewMetric {
    let m: Measures = serde_json::from_value(json!({
        "rankings": [{"name": "r", "param": "list", "relevant_at_least": 1,
                      "gain": "linear", "metrics": [], "backfill_positions": 0}],
        "constraints": [{"name": "c", "ranking": "r", "k": 5, "attribute": "city",
                         "test": test, "against": against, "aggregate": "all_at_k"}],
        "fields": []
    }))
    .unwrap();
    m.check().unwrap();
    let c = case(Some(json!({"items": items, "requested": {}})));
    let mut params = BTreeMap::from([(
        "list".to_string(),
        OutValue::Shortlist(Shortlist {
            ids: list.iter().map(|s| (*s).into()).collect(),
            truncated: 0,
            excluded: vec![],
        }),
    )]);
    params.extend(allowed.map(|v| ("allowed".to_string(), v)));
    let scope = [Scope::Proposal {
        case: &c,
        params: &params,
    }];
    metrics(&m, &scope)
        .into_iter()
        .find(|m| m.metric.name == "constraint/c")
        .unwrap()
}

#[test]
fn unknown_items_name_their_exclusion_in_order() {
    let items = json!({"bad": {"city": 1}, "none": {"other": 1}, "ok": {"city": "a"}});
    let value = json!({"value": "a"});
    // One reason per case, whichever item comes first in the list.
    for list in [["bad", "none"], ["none", "bad"]] {
        let m = constraint(json!("equals"), value.clone(), items.clone(), &list, None);
        assert_eq!(m.cases, [None]);
        assert_eq!(breakdown(&m), [("type_mismatch", 1)], "{list:?}");
    }
    let m = constraint(json!("equals"), value, items.clone(), &["ok", "none"], None);
    assert_eq!(breakdown(&m), [("unknown_attribute", 1)]);
    // An absent reference comes before an absent attribute.
    let m = constraint(
        json!("equals"),
        json!({"param": "allowed"}),
        items,
        &["none", "ok"],
        None,
    );
    assert_eq!(breakdown(&m), [("no_reference", 1)]);
}

#[test]
fn a_proposal_list_of_text_is_a_path() {
    let text =
        |all: &[&str]| OutValue::List(all.iter().map(|t| OutValue::Text((*t).into())).collect());
    let mixed = OutValue::List(vec![OutValue::Text("a".into()), OutValue::Integer(1)]);
    let one = json!({"x": {"city": "a"}});
    let path = json!({"x": {"city": ["FR", "Paris"]}});
    let member = json!("member_of");
    let prefix = json!({"path_prefix": 2});
    for (test, items, allowed, measure) in [
        (&member, &one, text(&["b", "a"]), count(1, 1)),
        (&member, &one, text(&["b"]), count(0, 1)),
        (&member, &one, mixed.clone(), None),
        (&member, &one, OutValue::Text("a".into()), None),
        (&prefix, &path, text(&["FR", "Paris", "x"]), count(1, 1)),
        (&prefix, &path, text(&["FR", "Lyon"]), count(0, 1)),
        (&prefix, &path, mixed, None),
    ] {
        let m = constraint(
            test.clone(),
            json!({"param": "allowed"}),
            items.clone(),
            &["x"],
            Some(allowed.clone()),
        );
        assert_eq!(m.cases, [measure], "{test} {allowed:?}");
        if m.cases == [None] {
            assert_eq!(breakdown(&m), [("type_mismatch", 1)]);
        }
    }
}

// Scores.

#[test]
fn a_score_is_a_level_index_or_inside_its_range() {
    let output = |v: Value| -> ScorerOutput { serde_json::from_value(v).unwrap() };
    let levels = output(json!({"ordinal": {"levels": ["low", "mid", "high"]}}));
    let range = output(json!({"bounded": {"min": "-1.5", "max": "2"}}));
    for (output, value, ok) in [
        (&levels, 0.0, true),
        (&levels, 2.0, true),
        (&levels, 3.0, false),
        (&levels, 0.5, false),
        (&levels, -1.0, false),
        (&levels, f64::NAN, false),
        (&range, -1.5, true),
        (&range, 2.0, true),
        (&range, 0.25, true),
        (&range, -1.75, false),
        (&range, 2.25, false),
        (&range, f64::NAN, false),
        (&range, f64::INFINITY, false),
        (&range, f64::NEG_INFINITY, false),
    ] {
        assert_eq!(score_ok(output, value), ok, "{output:?} {value}");
        let d: ScorerDescriptor = serde_json::from_value(json!({
            "id": "s", "version": "1", "kind": "deterministic", "output": output,
            "rules": "opaque", "reads_gold": false
        }))
        .unwrap();
        let expected = if ok {
            ScoreOutcome::Score(value)
        } else {
            ScoreOutcome::Unscored("invalid_score".into())
        };
        assert_eq!(checked(&d, ScoreOutcome::Score(value)), expected);
    }
}

// Origin metrics.

/// `family` over these cases, each a plan, its evidence and its gold.
fn origin(
    family: OriginFamily,
    fields: &[FieldDecl],
    cases: &[(Plan, EvidenceRecord, Option<Value>)],
) -> Vec<NewMetric> {
    let data: Vec<_> = cases.iter().map(|(.., gold)| case(gold.clone())).collect();
    let params = BTreeMap::new();
    let scope: Vec<_> = data
        .iter()
        .map(|case| Scope::Proposal {
            case,
            params: &params,
        })
        .collect();
    let origin: Vec<_> = cases
        .iter()
        .map(|(plan, evidence, _)| {
            Some(OriginCase {
                plan,
                evidence: Some(evidence),
            })
        })
        .collect();
    origin_metrics(&[family], fields, &scope, &origin)
}

#[test]
fn each_backstop_reason_has_its_own_rate() {
    const REASONS: [&str; 8] = [
        "screen_blocked",
        "screen_unavailable",
        "deadline",
        "retries_exhausted",
        "invalid_output",
        "backend_unavailable",
        "budget_exhausted",
        "not_attempted",
    ];
    let digest = format!("sha256:{}", "a".repeat(64));
    let p = plan(golden("generation.plan.json"));
    for reason in REASONS {
        let mut e = golden("screening.eval.pass.json");
        e["generation"] = json!([{"step": "item_text", "state": "ran", "text_origin": "partial",
            "items": [{"id": [], "context": {}, "generated": {
                "a": {"origin": {"backstop": {"reason": reason}}, "truncated": false,
                      "source": "fresh", "byte_length": 1, "value_digest": digest},
                "b": {"origin": "generated", "truncated": false, "source": "fresh",
                      "byte_length": 1, "value_digest": digest}}}],
            "counts": {"generated": 1, "repaired": 0, "backstop": 1, "absent": 0,
                       "reasons": {reason: 1}}}]);
        let out = origin(
            OriginFamily::TextBackstop,
            &[],
            &[(p.clone(), evidence(e), None)],
        );
        for r in REASONS {
            let m = find(&out, &format!("origin/text_backstop/backstop_rate/{r}"));
            assert_eq!(m.cases, [count(u64::from(r == reason), 2)], "{reason}: {r}");
        }
    }
}

#[test]
fn each_screener_counts_its_own_verdicts() {
    let mut p = golden("screening.plan.json");
    let one = plan(p.clone());
    p["screening"]["steps"][1]["binding"]["backend_id"] = json!("other");
    let two = plan(p);
    // Verdicts: pass, blocked, blocked, pass; `other` gave the second.
    let e = golden("screening.eval.drop-item.json");
    let mut both = e.clone();
    both["screening"][1]["backend_id"] = json!("other");
    let out = origin(
        OriginFamily::Screening,
        &[],
        &[(two, evidence(both), None), (one, evidence(e), None)],
    );
    let names: Vec<_> = out.iter().map(|m| m.metric.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "origin/screening/other/block_rate",
            "origin/screening/other/unavailable_rate",
            "origin/screening/screen/block_rate",
            "origin/screening/screen/unavailable_rate",
        ]
    );
    let other = find(&out, "origin/screening/other/block_rate");
    assert_eq!(other.cases, [count(1, 1), None]);
    assert_eq!(breakdown(other), [("not_in_plan", 1)]);
    let screen = find(&out, "origin/screening/screen/block_rate");
    assert_eq!(screen.cases, [count(1, 3), count(2, 4)]);
}

#[test]
fn each_widening_step_counts_its_own_tiers() {
    let mut p = golden("acquisition-widen.plan.json");
    let mut second = p["acquisitions"][0].clone();
    second["step"] = json!("again");
    p["acquisitions"].as_array_mut().unwrap().push(second);
    let tier = |outcome: &str| {
        json!({"name": "t", "outcome": outcome, "relaxation": 0, "source": "s",
               "operation": "o", "request_constructed": true, "items_received": 0,
               "unique_items_added": 0, "duplicates": 0, "pages": []})
    };
    let record = |step: &str, stopped_by: &str, tiers: &[&str]| {
        json!({"step": step, "kind": "widen", "outcome": "resolved", "stopped_by": stopped_by,
               "truncated": 0, "request_constructed": true, "items": [],
               "tiers": tiers.iter().map(|t| tier(t)).collect::<Vec<_>>()})
    };
    let mut e = golden("screening.eval.pass.json");
    e["acquisitions"] = json!([
        record("lookup", "stop_condition", &["ok"]),
        record("again", "tiers_exhausted", &["empty", "ok"]),
    ]);
    let out = origin(
        OriginFamily::AcquisitionTier,
        &[],
        &[(plan(p), evidence(e), None)],
    );
    let all: Vec<_> = out
        .iter()
        .map(|m| (m.metric.name.as_str(), m.cases[0].clone()))
        .collect();
    assert_eq!(
        all,
        [
            ("origin/acquisition_tier/lookup/tier/0", count(1, 1)),
            ("origin/acquisition_tier/lookup/exhausted", count(0, 1)),
            ("origin/acquisition_tier/again/tier/0", count(0, 1)),
            ("origin/acquisition_tier/again/tier/1", count(1, 1)),
            ("origin/acquisition_tier/again/exhausted", count(1, 1)),
        ]
    );
}

#[test]
fn extraction_accuracy_counts_a_fallback_value_by_its_origin() {
    let p = plan(golden("extraction.plan.json"));
    let base = golden("extraction.evidence.json");
    let mut fallback = base.clone();
    let field = &mut fallback["extraction"][0]["fields"][1];
    assert_eq!(field["name"], "party_size");
    field["origin"] = json!("fallback");
    field["derivation"] = json!("exact-derived");
    let gold = |size: i64| Some(json!({"fields": {"size": size}}));
    let fields = [FieldDecl {
        name: "size".into(),
        step: "request_filters".into(),
        field: "party_size".into(),
    }];
    let out = origin(
        OriginFamily::Extraction,
        &fields,
        &[
            (p.clone(), evidence(base), gold(4)),
            (p.clone(), evidence(fallback.clone()), gold(4)),
            (p, evidence(fallback), gold(5)),
        ],
    );
    let m = find(&out, "origin/extraction/size/accuracy");
    assert_eq!(m.cases, [count(1, 1), count(1, 1), count(0, 1)]);
    assert_eq!(
        breakdown(m),
        [("origin:extracted", 1), ("origin:fallback", 2)]
    );
}

// Gold.

#[test]
fn every_gold_map_is_bounded() {
    let map = |n: usize, value: &Value| {
        let all: serde_json::Map<_, _> = (0..n).map(|i| (format!("n{i}"), value.clone())).collect();
        Value::Object(all)
    };
    let named = |bytes: usize, value: &Value| json!({"n".repeat(bytes): value});
    let gold = |member: &str, map: Value| -> Gold {
        serde_json::from_value(match member {
            "attributes" => json!({"items": {"item": map}}),
            m => json!({m: map}),
        })
        .unwrap()
    };
    for (member, value) in [
        ("relevance", json!(1)),
        ("items", json!({})),
        ("attributes", json!("v")),
        ("requested", json!("v")),
        ("fields", json!("v")),
        ("rubric", json!("v")),
    ] {
        for (map, ok) in [
            (map(1000, &value), true),
            (map(1001, &value), false),
            (named(256, &value), true),
            (named(257, &value), false),
            (named(0, &value), false),
        ] {
            assert_eq!(gold(member, map).check().is_ok(), ok, "{member}");
        }
    }
    let path = |n: usize| json!(vec!["p"; n]);
    for member in ["attributes", "requested", "fields"] {
        for (n, ok) in [(0, false), (1, true), (16, true), (17, false)] {
            let g = gold(member, json!({"n": path(n)}));
            assert_eq!(g.check().is_ok(), ok, "{member} {n}");
        }
    }
}

// Judges.

#[tokio::test]
async fn a_level_outside_the_scale_is_an_invalid_score() {
    let id = |c: &str| format!("sha256:{}", c.repeat(64));
    let probe = Probe::passing(support_rules());
    // A sharp calibration, so that the judge proposes.
    let fixture = support_fixture(&[&probe], &unlimited(), "0.1");
    let plan = fixture.compiled.id.clone();
    let proposal = json!({"action": "reply", "params": {},
        "derivation": Derivation::ModelDerived, "notices": []});
    let mut views = json!({"schema": "rustev.score-views/1", "dataset": id("1"),
        "split": "final_test", "config": id("2"), "plan": id("3"),
        "cases": [{"case": "j", "case_view": {"id": "j", "label": case(None).label,
                   "gold": null, "subgroups": []},
                   "proposal_view": proposal, "subject": id("4")}]});
    let typed: rustev_eval::scores::ProposalView = serde_json::from_value(proposal).unwrap();
    let subject = typed.subject().unwrap().to_string();
    views["cases"][0]["subject"] = json!(subject);
    let views = serde_json::from_value(views).unwrap();
    let mut snapshot = support_snapshot("pro", &[2, 5], 0);
    for e in &mut snapshot.entries {
        if e.field == "ticket.message" {
            e.value = json!(subject);
        }
    }
    let r = run_and_capture(&[&probe], fixture, decision("j", snapshot), scope()).await;
    let bundles = BTreeMap::from([("j".to_string(), BundleInput::from(embedded(&r)))]);
    let score = |levels: &[&str], param: &str| {
        let d: ScorerDescriptor = serde_json::from_value(json!({
            "id": "judge", "version": "1", "kind": "model",
            "output": {"ordinal": {"levels": levels}}, "rules": "opaque", "reads_gold": false,
            "judge": {"plan": plan, "artifacts": [], "level_param": param,
                      "subject_field": "ticket.message"}
        }))
        .unwrap();
        let replay = config_for(&scope());
        let s = judge_scores(&views, &d, &plan, &bundles, &NoExternal, &replay).unwrap();
        // The judgment was reproduced, whatever its level.
        assert!(s.entries[0].judge_run.is_some());
        s.entries[0].outcome.clone()
    };
    let invalid = ScoreOutcome::Unscored("invalid_score".into());
    // The judge proposes the priority `normal`.
    assert_eq!(
        score(&["high", "normal"], "priority"),
        ScoreOutcome::Score(1.0)
    );
    assert_eq!(score(&["high", "urgent"], "priority"), invalid);
    assert_eq!(score(&["high", "normal"], "unknown"), invalid);
}
