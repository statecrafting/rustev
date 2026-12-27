//! Plan 3 evaluation (spec 032, increment 3): admission and the conflict
//! policy, presence, joins and merges, corroboration, grade requirements,
//! propagation and evidence 2. One test per row of section 5 in scope.
//! SYNTHETIC definitions, sources and snapshots only.

mod common;
mod eq;

use eq::*;
use rustev_contract::Document;
use rustev_contract::evidence::{
    CheckResult, CorroborationOutcome, Disposition, EvidenceRecord, InputEvidence, MatchStatus,
    MergedField, ResolutionRule, StepEvidence, UsedEntry,
};
use rustev_contract::grade::{AbsentReason, Basis, Grade, MergeSide, Presence, ValueGrade};
use rustev_contract::judgment::{Judgment, Unresolved};
use rustev_contract::output::RawOutput;
use rustev_contract::schema;
use rustev_contract::snapshot::Snapshot;
use rustev_contract::time::Timestamp;
use rustev_core::evaluate::StartError;
use rustev_core::value::Value as V;
use rustev_core::{Compiled, Evaluation, Supplied, compile_with_sources};
use serde_json::{Value, json};

const NOW: i64 = 2_000_000_000_000;

fn compiled(v: &Value) -> Compiled {
    compile_with_sources(&def(v), &common::descriptors(), &[], &sources(), None)
        .unwrap_or_else(|r| panic!("{r}"))
}

fn entry(field: &str, value: Value, provenance: &str, age: i64, source: &str) -> Value {
    json!({"field": field, "value": value, "provenance": provenance,
        "as_of_ms": NOW - age, "source": source})
}

fn claimed(mut e: Value, grade: &str) -> Value {
    e["grade"] = json!(grade);
    e
}

fn hotels() -> Value {
    entry(
        "hotels",
        json!([
            {"id": "h1", "price": "150", "description": "near"},
            {"id": "h2", "price": "120", "description": "far"},
            {"id": "h3", "price": "90", "description": "old"}
        ]),
        "system-of-record",
        5_000,
        "catalogue",
    )
}

fn quotes() -> Value {
    entry(
        "quotes",
        json!({"h1": {"price": "180", "unit_price": null}, "h2": {"price": null}}),
        "third-party",
        1_000,
        "live-quote",
    )
}

fn district(name: &str) -> Value {
    entry(
        "district",
        json!({"name": name, "kind": "centre"}),
        "third-party",
        1_000,
        "geocoder",
    )
}

fn subareas() -> Value {
    entry(
        "centre_subareas",
        json!(["old-town", "harbour"]),
        "third-party",
        1_000,
        "geocoder",
    )
}

fn all_entries() -> Vec<Value> {
    vec![hotels(), quotes(), district("old-town"), subareas()]
}

fn snapshot(schema: &str, entries: Vec<Value>) -> Snapshot {
    Snapshot::parse(
        json!({"schema": schema, "entries": entries})
            .to_string()
            .as_bytes(),
    )
    .unwrap()
}

/// Evaluate with no semantic requests outstanding.
fn finish(c: &Compiled, s: &Snapshot) -> (Judgment, EvidenceRecord) {
    Evaluation::start(c, s, Timestamp::from_ms(NOW).unwrap())
        .unwrap()
        .finish("d")
        .unwrap()
}

fn run(v: &Value, entries: Vec<Value>) -> (Judgment, EvidenceRecord) {
    finish(&compiled(v), &snapshot(schema::SNAPSHOT_V2, entries))
}

fn step<'e>(ev: &'e EvidenceRecord, id: &str) -> &'e StepEvidence {
    ev.steps.iter().find(|s| s.step == id).expect(id)
}

fn input<'e>(ev: &'e EvidenceRecord, name: &str) -> &'e InputEvidence {
    ev.inputs.iter().find(|i| i.field == name).expect(name)
}

fn unresolved(s: &StepEvidence) -> &Unresolved {
    match &s.status {
        rustev_contract::evidence::StepStatus::Unresolved(u) => u,
        other => panic!("{} resolved: {other:?}", s.step),
    }
}

fn push_step(v: &mut Value, step: Value) {
    v["steps"].as_array_mut().unwrap().push(step);
}

fn compare_step(id: &str, predicate: Value) -> Value {
    json!({"id": id, "body": {"exact": {"op": "compare", "version": 1,
        "args": {"predicate": predicate}}}})
}

fn corroborate(upgrade_to: &str, on_contradiction: &str) -> Value {
    json!({"id": "district_ok", "body": {"corroborate": {
        "claim": "input:district", "upgrade_to": upgrade_to,
        "by": [{"predicate": {"member_ref": {"value": {"ref": "input:district/name"},
            "set": "input:centre_subareas"}}, "on_false": "contradicts"}],
        "mode": "all", "on_contradiction": on_contradiction}}})
}

fn is_centre() -> Value {
    compare_step(
        "is_centre",
        json!({"cmp": {"left": {"ref": "step:district_ok/kind"}, "op": "eq",
            "right": {"lit": {"enum": "centre"}}}}),
    )
}

/// Filter over the merged records, reading the merged price.
fn merged_filter() -> Value {
    json!({"id": "merged_ok", "body": {"exact": {"op": "filter_with_reasons", "version": 1,
        "args": {"list": "step:merged", "id_field": "id", "rules": [
            {"name": "under_budget", "predicate": decimal_le("item:price", "200")}]}}}})
}

#[test]
fn joins_presence_and_merges() {
    let c = compiled(&{
        let mut v = base();
        push_step(&mut v, merged_filter());
        v
    });
    let s = snapshot(schema::SNAPSHOT_V2, all_entries());
    let e = Evaluation::start(&c, &s, Timestamp::from_ms(NOW).unwrap()).unwrap();
    // A quote whose prices are both null is matched_absent; no entry is
    // unmatched; both are excluded with their reason.
    let Some(V::Filtered(f)) = e.exact_value("affordable") else {
        panic!("affordable")
    };
    assert_eq!(f.eligible, ["h1"]);
    let reasons: Vec<(&str, &[String])> = f
        .excluded
        .iter()
        .map(|x| (x.id.as_str(), x.reasons.as_slice()))
        .collect();
    assert_eq!(
        reasons,
        [
            ("h2", &["predicate_failed".to_string()][..]),
            ("h3", &["unmatched".to_string()][..])
        ]
    );
    // An overlay_only price with no overlay is absent, never the cached
    // base price, and a rule reading it excludes the item missing:<path>.
    let Some(V::List(merged)) = e.exact_value("merged") else {
        panic!("merged")
    };
    let price = |i: usize| match &merged[i] {
        V::Record(r) => r["price"].clone(),
        other => panic!("{other:?}"),
    };
    assert_eq!(
        price(0),
        V::Decimal(rustev_contract::Decimal::parse("180").unwrap())
    );
    for i in [1, 2] {
        assert!(
            matches!(price(i), V::Absent(ref a) if a.reason == AbsentReason::OverlayMissing),
            "item {i}"
        );
    }
    let Some(V::Filtered(mf)) = e.exact_value("merged_ok") else {
        panic!("merged_ok")
    };
    assert_eq!(mf.eligible, ["h1"]);
    assert!(mf.excluded.iter().all(|x| x.reasons == ["missing:price"]));
    let (_, ev) = e.finish("d").unwrap();
    assert_eq!(ev.schema, schema::EVIDENCE_V2);
    let join = step(&ev, "joined").join.as_ref().unwrap();
    let statuses: Vec<MatchStatus> = join.iter().map(|j| j.status).collect();
    assert_eq!(
        statuses,
        [
            MatchStatus::Matched,
            MatchStatus::MatchedAbsent,
            MatchStatus::Unmatched
        ]
    );
    // Per-field grades, sides and as-of in the step value and evidence 2.
    let m = step(&ev, "merged");
    let first = &m.meta.as_ref().unwrap().items.as_ref().unwrap()[0];
    let fields = first.fields.as_ref().unwrap();
    assert_eq!(fields["price"].grade, ValueGrade::Authoritative);
    assert_eq!(
        fields["price"].basis,
        Basis::Merged {
            step: "merged".into(),
            side: MergeSide::Overlay
        }
    );
    assert_eq!(fields["description"].grade, ValueGrade::Cached);
    assert_eq!(
        fields["description"].as_of_ms,
        rustev_contract::grade::AsOf::Ms(Timestamp::from_ms(NOW - 5_000).unwrap())
    );
    let records = m.merge.as_ref().unwrap();
    let h1_price = records
        .iter()
        .find(|r| r.item == "h1" && r.field == "price")
        .unwrap();
    assert_eq!(
        h1_price.result,
        MergedField::Taken {
            side: MergeSide::Overlay,
            grade: ValueGrade::Authoritative
        }
    );
    let h3_price = records
        .iter()
        .find(|r| r.item == "h3" && r.field == "price")
        .unwrap();
    assert_eq!(
        h3_price.result,
        MergedField::Absent {
            reason: AbsentReason::OverlayMissing
        }
    );
    // Evidence carries values only as digests.
    let quotes = input(&ev, "quotes");
    assert_eq!(quotes.presence, Some(Presence::Present));
    let entries = quotes.entries.as_ref().unwrap();
    assert!(entries[0].digest.starts_with("sha256:"));
    assert_eq!(entries[0].disposition, Disposition::Used);
}

#[test]
fn merge_grade_rules() {
    // overlay_else_base_if_grade_at_least{authoritative} with a cached base
    // and no overlay: absent overlay_missing_base_below_grade.
    let mut v = base();
    v["steps"][1]["body"]["exact"]["args"]["rules"][1] = json!({"field": "price",
        "rule": {"overlay_else_base_if_grade_at_least": {"grade": "authoritative"}}});
    let (_, ev) = run(&v, all_entries());
    let rec = |item: &str| {
        step(&ev, "merged")
            .merge
            .as_ref()
            .unwrap()
            .iter()
            .find(|r| r.item == item && r.field == "price")
            .unwrap()
            .result
            .clone()
    };
    assert_eq!(
        rec("h3"),
        MergedField::Absent {
            reason: AbsentReason::OverlayMissingBaseBelowGrade
        }
    );
    // At cached, the cached base fills it.
    v["steps"][1]["body"]["exact"]["args"]["rules"][1] = json!({"field": "price",
        "rule": {"overlay_else_base_if_grade_at_least": {"grade": "cached"}}});
    let (_, ev) = run(&v, all_entries());
    let taken = |item: &str| {
        step(&ev, "merged")
            .merge
            .as_ref()
            .unwrap()
            .iter()
            .find(|r| r.item == item && r.field == "price")
            .unwrap()
            .result
            .clone()
    };
    assert_eq!(
        taken("h3"),
        MergedField::Taken {
            side: MergeSide::Base,
            grade: ValueGrade::Cached
        }
    );
    // A present overlay is taken even though the base also qualifies.
    assert_eq!(
        taken("h1"),
        MergedField::Taken {
            side: MergeSide::Overlay,
            grade: ValueGrade::Authoritative
        }
    );
    // A base record that fails its presence predicate yields
    // overlay_and_base_missing, never a grade reason.
    let mut v = base();
    v["inputs"][0]["type"]["list"]["item"]["record"]["fields"][1]["type"] =
        json!({"nullable": {"type": "decimal"}});
    v["inputs"][0]["type"]["list"]["item"]["record"]["present_when"] =
        json!({"all_non_null": ["price"]});
    v["steps"][1]["body"]["exact"]["args"]["rules"][1] = json!({"field": "price",
        "rule": {"overlay_else_base_if_grade_at_least": {"grade": "cached"}}});
    let mut es = all_entries();
    es[0]["value"][2]["price"] = json!(null);
    let (_, ev) = run(&v, es);
    // The absent base item has no readable id, so it is named by position.
    let r = step(&ev, "merged")
        .merge
        .as_ref()
        .unwrap()
        .iter()
        .find(|r| r.item == "#2" && r.field == "price")
        .unwrap()
        .result
        .clone();
    assert_eq!(
        r,
        MergedField::Absent {
            reason: AbsentReason::OverlayAndBaseMissing
        }
    );
}

#[test]
fn a_nested_presence_predicate_records_its_canonical_tree() {
    let mut v = base();
    v["inputs"]
        .as_array_mut()
        .unwrap()
        .push(json!({"name": "contact",
        "type": {"record": {"fields": [
            {"name": "c", "type": {"nullable": {"type": "integer"}}},
            {"name": "b", "type": {"nullable": {"type": "integer"}}},
            {"name": "a", "type": {"nullable": {"type": "integer"}}}],
            "present_when": {"all": [{"any_non_null": ["b", "a"]}, {"all_non_null": ["c"]}]}}},
        "provenance": ["user-supplied"], "freshness": "not_required"}));
    let mut es = all_entries();
    es.push(entry(
        "contact",
        json!({"a": null, "b": 1, "c": null}),
        "user-supplied",
        0,
        "form",
    ));
    let (_, ev) = run(&v, es);
    let contact = input(&ev, "contact");
    assert!(matches!(
        &contact.status,
        rustev_contract::evidence::InputStatus::Unresolved(Unresolved::MissingEvidence { fields })
            if fields == &["contact".to_string()]
    ));
    let Some(Presence::Absent { reason, predicate }) = &contact.presence else {
        panic!("{:?}", contact.presence)
    };
    assert_eq!(*reason, AbsentReason::PredicateFailed);
    assert_eq!(
        serde_json::to_value(predicate).unwrap(),
        json!({"all": [{"any_non_null": ["a", "b"]}, {"all_non_null": ["c"]}]})
    );
}

#[test]
fn a_check_reading_below_upgrade_to_is_no_evidence() {
    // The sub-area set is claimed only `cached` in the snapshot, below the
    // `authoritative` the corroboration upgrades to: the check supports no
    // upgrade, the claim stays `hint`, and the label cannot gate.
    let mut v = base();
    push_step(&mut v, corroborate("authoritative", "conflict"));
    push_step(&mut v, is_centre());
    let mut es = all_entries();
    es[3] = claimed(subareas(), "cached");
    let (_, ev) = run(&v, es);
    let rec = step(&ev, "district_ok").corroboration.clone().unwrap();
    assert_eq!(rec.checks[0].result, CheckResult::NoEvidence);
    assert_eq!(
        rec.checks[0].reason,
        rustev_contract::evidence::CheckReason::BelowGrade {
            read: "input:centre_subareas".into()
        }
    );
    assert_eq!(rec.outcome, CorroborationOutcome::Uncorroborated);
    assert_eq!(rec.grade_after, ValueGrade::Hint);
    assert_eq!(
        unresolved(step(&ev, "is_centre")),
        &Unresolved::insufficient(["step:district_ok/kind".to_string()])
    );
}

#[test]
fn corroboration_outcomes() {
    // A label gates once corroborated by sub-area membership.
    let mut v = base();
    push_step(&mut v, corroborate("authoritative", "conflict"));
    push_step(&mut v, is_centre());
    let (_, ev) = run(&v, all_entries());
    let s = step(&ev, "district_ok");
    let rec = s.corroboration.as_ref().unwrap();
    assert_eq!(rec.outcome, CorroborationOutcome::Corroborated);
    assert_eq!(rec.grade_before, ValueGrade::Hint);
    assert_eq!(rec.grade_after, ValueGrade::Authoritative);
    assert_eq!(rec.checks[0].result, CheckResult::Supports);
    assert!(matches!(
        step(&ev, "is_centre").status,
        rustev_contract::evidence::StepStatus::Resolved { .. }
    ));
    // Contradicted, on_contradiction: conflict names the claim and the
    // contradicting check's reads; evidence holds both digests and grades.
    let mut es = all_entries();
    es[2] = district("suburbia");
    let (_, ev) = run(&v, es.clone());
    let s = step(&ev, "district_ok");
    assert_eq!(
        unresolved(s),
        &Unresolved::conflict([
            "input:district".to_string(),
            "input:district/name".to_string(),
            "input:centre_subareas".to_string()
        ])
    );
    let check = &s.corroboration.as_ref().unwrap().checks[0];
    assert_eq!(check.result, CheckResult::Contradicts);
    assert!(check.reads.iter().all(|r| r.digest.is_some()));
    assert_eq!(check.reads[1].grade, ValueGrade::Authoritative);
    // treat_as_hint keeps the claim at hint, so the gate read is short.
    let mut hint = base();
    push_step(&mut hint, corroborate("authoritative", "treat_as_hint"));
    push_step(&mut hint, is_centre());
    let (_, ev) = run(&hint, es.clone());
    assert_eq!(
        step(&ev, "district_ok").meta.as_ref().unwrap().grade,
        ValueGrade::Hint
    );
    assert_eq!(
        unresolved(step(&ev, "is_centre")),
        &Unresolved::insufficient(["step:district_ok/kind".to_string()])
    );
    // abstain.
    let mut abstain = base();
    push_step(&mut abstain, corroborate("authoritative", "abstain"));
    let (_, ev) = run(&abstain, es);
    assert_eq!(
        unresolved(step(&ev, "district_ok")),
        &Unresolved::Abstained {
            rule: "district_ok".into()
        }
    );
    // A check reading an unresolved set is no_evidence; the claim stays
    // uncorroborated at hint and the gate read is insufficient_grade.
    let (_, ev) = run(&v, vec![hotels(), quotes(), district("old-town")]);
    let rec = step(&ev, "district_ok").corroboration.clone().unwrap();
    assert_eq!(rec.checks[0].result, CheckResult::NoEvidence);
    assert_eq!(rec.outcome, CorroborationOutcome::Uncorroborated);
    assert_eq!(rec.grade_after, ValueGrade::Hint);
    assert_eq!(
        unresolved(step(&ev, "is_centre")),
        &Unresolved::insufficient(["step:district_ok/kind".to_string()])
    );
}

#[test]
fn an_uncorroborated_estimated_claim_keeps_its_grade_and_basis() {
    let mut v = base();
    v["inputs"][2]["evidence"]["graded"]["caps"] = json!([{"path": "", "max_grade": "estimated"}]);
    v["inputs"][2]["evidence"]["graded"]["sources"] = json!(["geocoder"]);
    // Make the label reliable through the cap only: the claim is estimated.
    let mut srcs = sources();
    srcs[2].facts.as_mut().unwrap()[0].grades.pop();
    push_step(&mut v, corroborate("cached", "conflict"));
    let c = compile_with_sources(&def(&v), &[], &[], &srcs, None).unwrap();
    let (_, ev) = finish(
        &c,
        &snapshot(
            schema::SNAPSHOT_V2,
            vec![hotels(), quotes(), district("old-town")],
        ),
    );
    let s = step(&ev, "district_ok");
    let rec = s.corroboration.as_ref().unwrap();
    assert_eq!(rec.outcome, CorroborationOutcome::Uncorroborated);
    let meta = s.meta.as_ref().unwrap();
    assert_eq!(meta.grade, ValueGrade::Estimated);
    assert_eq!(
        meta.basis,
        Basis::Declared,
        "the claim's basis is unchanged"
    );
}

#[test]
fn requirements_freshness_and_claims() {
    let gate = |age_limit: u64| {
        compare_step(
            "has_hotels",
            json!({"cmp": {"left": {"len": {"graded": {"ref": "input:hotels",
                "require": {"min": "cached", "max_age_ms": {"ms": age_limit}}}}},
                "op": "gt", "right": {"lit": {"integer": 0}}}}),
        )
    };
    let mut v = base();
    push_step(&mut v, gate(600_000));
    let aged = |age: i64| {
        let mut h = hotels();
        h["as_of_ms"] = json!(NOW - age);
        vec![h, quotes(), district("old-town"), subareas()]
    };
    let (_, ev) = run(&v, aged(600_001));
    assert_eq!(
        unresolved(step(&ev, "has_hotels")),
        &Unresolved::stale(["input:hotels".to_string()])
    );
    let (_, ev) = run(&v, aged(600_000));
    assert!(matches!(
        step(&ev, "has_hotels").status,
        rustev_contract::evidence::StepStatus::Resolved { .. }
    ));
    // A snapshot 2 claim of hint on an authoritative path, read by a gate.
    let mut es = all_entries();
    es[1] = claimed(quotes(), "hint");
    let (_, ev) = run(&base(), es);
    assert_eq!(
        unresolved(step(&ev, "affordable")),
        &Unresolved::insufficient(["step:joined/*/match/price".to_string()])
    );
    let entry = &input(&ev, "quotes").entries.as_ref().unwrap()[0];
    assert_eq!(entry.claim, Some(Grade::Hint));
    assert_eq!(entry.ceiling, ValueGrade::Authoritative);
    assert_eq!(entry.effective, ValueGrade::Hint);
}

#[test]
fn propagation_takes_the_minimum_and_ungraded_never_raises() {
    let mut v = base();
    push_step(
        &mut v,
        json!({"id": "total", "body": {"exact": {"op": "arith", "version": 1,
        "args": {"expr": {"add": {"left": {"len": {"ref": "input:centre_subareas"}},
            "right": {"len": {"ref": "input:hotels"}}}}}}}}),
    );
    let mut es = all_entries();
    es[0] = claimed(hotels(), "hint");
    let (_, ev) = run(&v, es);
    assert_eq!(
        step(&ev, "total").meta.as_ref().unwrap().grade,
        ValueGrade::Hint,
        "authoritative plus hint is hint"
    );
    let (_, ev) = run(&v, all_entries());
    let m = step(&ev, "total").meta.clone().unwrap();
    assert_eq!(m.grade, ValueGrade::Cached);
    assert_eq!(m.sources, ["catalogue", "geocoder"]);
}

/// Every exact operator of `rustev.exact/1`, and the join and merge of
/// `rustev.exact/2`, over a catalogue claimed `hint`: a hard gate reading it
/// is `insufficient_grade`, and every other result is at most `hint`. With
/// the catalogue at its `cached` ceiling every result is `cached`: the
/// ungraded rates table and the authoritative quotes never raise it.
#[test]
fn propagation_through_every_exact_operator() {
    let mut v = base();
    let fields = v["inputs"][0]["type"]["list"]["item"]["record"]["fields"]
        .as_array_mut()
        .unwrap();
    fields.push(json!({"name": "listed_at", "type": "timestamp"}));
    fields.push(json!({"name": "currency", "type": {"enum": {"options": ["USD", "EUR"]}}}));
    let rules = v["steps"][1]["body"]["exact"]["args"]["rules"]
        .as_array_mut()
        .unwrap();
    rules.push(json!({"field": "listed_at", "rule": "base_only"}));
    rules.push(json!({"field": "currency", "rule": "base_only"}));
    v["inputs"]
        .as_array_mut()
        .unwrap()
        .push(json!({"name": "rates",
        "type": {"list": {"max_items": 4, "item": {"record": {"fields": [
            {"name": "currency", "type": {"enum": {"options": ["USD", "EUR"]}}},
            {"name": "rate", "type": "decimal"}]}}}},
        "provenance": ["system-of-record"], "freshness": "not_required"}));
    let exact = |id: &str, op: &str, args: Value| json!({"id": id, "body": {"exact": {"op": op, "version": 1, "args": args}}});
    let cheap = decimal_le("item:price", "200");
    let len_positive = json!({"cmp": {"left": {"len": {"ref": "input:hotels"}}, "op": "gt",
        "right": {"lit": {"integer": 0}}}});
    for step in [
        exact(
            "count",
            "count_where",
            json!({"list": "input:hotels", "predicate": cheap}),
        ),
        exact(
            "recent",
            "window_filter",
            json!({"list": "input:hotels", "field": "listed_at", "within_ms": 86_400_000u64,
                "predicate": cheap}),
        ),
        exact(
            "latest",
            "extremum",
            json!({"list": "input:hotels", "field": "listed_at", "which": "max"}),
        ),
        exact(
            "age",
            "timestamp_diff",
            json!({"later": {"ref": "now"}, "earlier": {"ref": "step:latest"}, "unit_ms": 1000}),
        ),
        exact("any", "compare", json!({"predicate": len_positive})),
        exact(
            "count_dec",
            "arith",
            json!({"expr": {"to_decimal": {"len": {"ref": "input:hotels"}}}}),
        ),
        exact(
            "in_eur",
            "fx_convert",
            json!({"amount": {"ref": "step:count_dec"}, "from": {"lit": {"enum": "USD"}},
                "to": {"lit": {"enum": "EUR"}}, "rates": "input:rates", "scale": 2}),
        ),
        exact(
            "three",
            "member_of",
            json!({"value": {"len": {"ref": "input:hotels"}}, "set": [{"integer": 3}]}),
        ),
        exact(
            "present",
            "field_presence",
            json!({"inputs": ["input:hotels"]}),
        ),
        exact(
            "cheap",
            "filter_with_reasons",
            json!({"list": "input:hotels", "id_field": "id",
                "rules": [{"name": "cheap", "predicate": cheap}]}),
        ),
        exact(
            "top",
            "top_k",
            json!({"list": "input:hotels", "id_field": "id", "among": "step:cheap",
                "key": {"ref": "item:price"}, "direction": "ascending", "k": 2}),
        ),
        exact(
            "ranked",
            "weighted_rank",
            json!({"candidates": "step:top", "components": [
                {"name": "price", "source": "shortlist_position", "weight": "1"}]}),
        ),
    ] {
        push_step(&mut v, step);
    }
    let hotels = |grade: Option<&str>| {
        let e = entry(
            "hotels",
            json!([
                {"id": "h1", "price": "150", "description": "near",
                 "listed_at": NOW - 1_000, "currency": "USD"},
                {"id": "h2", "price": "120", "description": "far",
                 "listed_at": NOW - 2_000, "currency": "EUR"}
            ]),
            "system-of-record",
            5_000,
            "catalogue",
        );
        grade.map_or(e.clone(), |g| claimed(e, g))
    };
    let rates = entry(
        "rates",
        json!([{"currency": "USD", "rate": "1"}, {"currency": "EUR", "rate": "0.8"}]),
        "system-of-record",
        0,
        "bank",
    );
    let entries = |grade| {
        let mut es = all_entries();
        es[0] = hotels(grade);
        es.push(rates.clone());
        es
    };
    let ops = [
        "joined",
        "merged",
        "count",
        "recent",
        "latest",
        "age",
        "any",
        "count_dec",
        "in_eur",
        "three",
        "present",
        "cheap",
        "top",
        "ranked",
    ];
    let (_, ev) = run(&v, entries(Some("hint")));
    for id in ops {
        let s = step(&ev, id);
        match &s.status {
            rustev_contract::evidence::StepStatus::Unresolved(u) => assert!(
                matches!(u, Unresolved::InsufficientGrade { .. }),
                "{id}: {u:?}"
            ),
            _ => assert_eq!(
                s.meta.as_ref().map(|m| m.grade),
                Some(ValueGrade::Hint),
                "{id}: a hint operand makes the result at most hint"
            ),
        }
    }
    // Every hard gate over the hint is refused, none resolves (3.9.2).
    for id in ["count", "recent", "any", "three", "cheap"] {
        assert!(
            matches!(
                unresolved(step(&ev, id)),
                Unresolved::InsufficientGrade { .. }
            ),
            "{id}"
        );
    }
    // The operators that gate nothing resolve, at `hint`.
    for id in ["joined", "merged", "latest", "age", "count_dec", "in_eur"] {
        assert_eq!(
            step(&ev, id).meta.as_ref().map(|m| m.grade),
            Some(ValueGrade::Hint),
            "{id}"
        );
    }
    let (_, ev) = run(&v, entries(None));
    for id in ops {
        let s = step(&ev, id);
        assert_eq!(
            s.meta.as_ref().map(|m| m.grade),
            Some(ValueGrade::Cached),
            "{id}: {:?}",
            s.status
        );
    }
}

/// `field_presence@1` lists an input whose value fails its presence
/// predicate as missing, and `top_k@1` excludes an absent list item with
/// its reason instead of reading it (spec 032, 3.4.4).
#[test]
fn field_presence_and_top_k_over_absent_values() {
    let mut v = base();
    let nullable = |t: Value| json!({"nullable": {"type": t}});
    v["inputs"].as_array_mut().unwrap().extend([
        json!({"name": "contact", "type": {"record": {"fields": [
            {"name": "email", "type": nullable(json!({"text": {"max_bytes": 32}}))},
            {"name": "phone", "type": nullable(json!({"text": {"max_bytes": 16}}))}],
            "present_when": {"any_non_null": ["email", "phone"]}}},
            "provenance": ["user-supplied"], "freshness": "not_required"}),
        json!({"name": "rooms", "type": {"list": {"max_items": 8, "item": {"record": {
            "fields": [
                {"name": "id", "type": {"text": {"max_bytes": 8}}},
                {"name": "rate", "type": nullable(json!("decimal"))}],
            "present_when": {"any_non_null": ["rate"]}}}}},
            "provenance": ["user-supplied"], "freshness": "not_required"}),
    ]);
    for step in [
        json!({"id": "who", "body": {"exact": {"op": "field_presence", "version": 1,
            "args": {"inputs": ["input:contact", "input:hotels"]}}}}),
        json!({"id": "open", "body": {"exact": {"op": "filter_with_reasons", "version": 1,
            "args": {"list": "input:rooms", "id_field": "id", "rules": [
                {"name": "affordable", "predicate": decimal_le("item:rate", "300")}]}}}}),
        json!({"id": "best", "body": {"exact": {"op": "top_k", "version": 1,
            "args": {"list": "input:rooms", "id_field": "id", "among": "step:open",
                "key": {"ref": "item:rate"}, "direction": "ascending", "k": 2}}}}),
    ] {
        push_step(&mut v, step);
    }
    let mut es = all_entries();
    es.push(entry(
        "contact",
        json!({"email": null, "phone": null}),
        "user-supplied",
        0,
        "form",
    ));
    es.push(entry(
        "rooms",
        json!([{"id": "r1", "rate": "100"}, {"id": "r2", "rate": null},
            {"id": "r3", "rate": "50"}]),
        "user-supplied",
        0,
        "form",
    ));
    let c = compiled(&v);
    let s = snapshot(schema::SNAPSHOT_V2, es);
    let e = Evaluation::start(&c, &s, Timestamp::from_ms(NOW).unwrap()).unwrap();
    assert_eq!(
        e.exact_value("who"),
        Some(&V::List(vec![V::Text("contact".into())])),
        "an input failing its presence predicate is missing; hotels is present"
    );
    let Some(V::Filtered(open)) = e.exact_value("open") else {
        panic!("open")
    };
    assert_eq!(open.eligible, ["r1", "r3"]);
    assert_eq!(open.excluded.len(), 1);
    assert_eq!(open.excluded[0].reasons, ["predicate_failed"]);
    let Some(V::Shortlist(best)) = e.exact_value("best") else {
        panic!("best")
    };
    assert_eq!(best.ids, ["r3", "r1"], "the absent room is never ranked");
}

/// No cached catalogue price reaches an output, the judgment or a proposal
/// parameter once the merge takes prices from the live quotes only: the
/// proposal carries the merged records and the filter over them, and none
/// of the catalogue's prices (150, 120, 90) appears anywhere in the
/// judgment.
#[test]
fn no_cached_price_reaches_a_proposal() {
    let mut v = base();
    push_step(&mut v, merged_filter());
    v["policy"]["rules"] = json!([{"id": "offer", "when": "always", "then": {"propose": {
        "action": "offer", "params": [
            {"name": "merged", "value": {"ref": "step:merged"}},
            {"name": "eligible", "value": {"ref": "step:merged_ok"}}]}}}]);
    v["policy"]["on_unresolved"] = json!([
        {"action": "propagate", "reasons": "any", "target": "step:merged"},
        {"action": "propagate", "reasons": "any", "target": "step:merged_ok"}]);
    let (judgment, _) = run(&v, all_entries());
    let json = serde_json::to_value(&judgment).unwrap();
    assert!(
        json.to_string().contains("\"offer\""),
        "the proposal was made: {json}"
    );
    fn leaves(v: &Value, out: &mut Vec<String>) {
        match v {
            Value::Array(a) => a.iter().for_each(|x| leaves(x, out)),
            Value::Object(o) => o.values().for_each(|x| leaves(x, out)),
            Value::String(s) => out.push(s.clone()),
            Value::Number(n) => out.push(n.to_string()),
            _ => {}
        }
    }
    let mut all = Vec::new();
    leaves(&json, &mut all);
    for cached in ["150", "120", "90"] {
        assert!(
            !all.iter().any(|l| l == cached),
            "cached price {cached} reached the judgment"
        );
    }
    assert!(all.iter().any(|l| l == "180"), "the live price is proposed");
}

/// A `cached` claim on a value whose ceiling is `authoritative` is
/// `insufficient_grade` where `authoritative` is required; unclaimed, the
/// same value meets the requirement.
#[test]
fn a_cached_claim_on_an_authoritative_ceiling_falls_short_of_authoritative() {
    let mut v = base();
    push_step(
        &mut v,
        compare_step(
            "quoted",
            json!({"cmp": {"left": {"graded": {"ref": "input:district/name",
                "require": {"min": "authoritative", "max_age_ms": "not_required"}}},
                "op": "eq", "right": {"lit": {"text": "old-town"}}}}),
        ),
    );
    let (_, ev) = run(&v, all_entries());
    assert!(matches!(
        step(&ev, "quoted").status,
        rustev_contract::evidence::StepStatus::Resolved { .. }
    ));
    let mut es = all_entries();
    es[2] = claimed(district("old-town"), "cached");
    let (_, ev) = run(&v, es);
    assert_eq!(
        unresolved(step(&ev, "quoted")),
        &Unresolved::insufficient(["input:district/name".to_string()])
    );
}

#[test]
fn semantic_steps_are_at_most_estimated() {
    let semantic = |project: &str| {
        json!({"id": "tone", "body": {"semantic": {"operation": "classify",
            "task": "synthetic.tone", "question": "Which tone?", "options": ["calm", "busy"],
            "candidates": "none", "requires": "label", "project": [project], "for_each": [],
            "backend": {"min_determinism": "unspecified", "artifact": "any",
                "binding": {"backend": "synthetic-label-only"}},
            "calibration": "none", "fallback": "none"}}})
    };
    let with = |project: &[&str]| {
        let mut v = base();
        v["inputs"]
            .as_array_mut()
            .unwrap()
            .push(json!({"name": "note",
            "type": {"text": {"max_bytes": 64}}, "provenance": ["user-supplied"],
            "freshness": "not_required"}));
        let mut s = semantic(project[0]);
        s["body"]["semantic"]["project"] = json!(project);
        push_step(&mut v, s);
        v["limits"]["max_semantic_requests"] = json!(1);
        v["limits"]["max_projection_bytes"] = json!(100_000);
        v
    };
    let eval_with = |v: &Value, claim: Option<&str>| {
        let c = compiled(v);
        let mut es = all_entries();
        if let Some(g) = claim {
            es[3] = claimed(subareas(), g);
        }
        es.push(entry("note", json!("hello"), "user-supplied", 0, "form"));
        let s = snapshot(schema::SNAPSHOT_V2, es);
        let mut e = Evaluation::start(&c, &s, Timestamp::from_ms(NOW).unwrap()).unwrap();
        e.supply(
            "tone",
            &[],
            Supplied::Output(RawOutput::Label("calm".into())),
        )
        .unwrap();
        e.finish("d").unwrap()
    };
    let eval = |v: &Value| eval_with(v, None).1;
    let ev = eval(&with(&["input:note"]));
    assert_eq!(
        step(&ev, "tone").meta.as_ref().unwrap().grade,
        ValueGrade::Ungraded
    );
    let mut v = with(&["input:note", "input:centre_subareas"]);
    let ev = eval(&v);
    assert_eq!(
        step(&ev, "tone").meta.as_ref().unwrap().grade,
        ValueGrade::Estimated
    );
    // Over a hint it stays a hint, and an atomic policy condition reading it
    // is a hard gate (3.9.2).
    v["policy"]["rules"].as_array_mut().unwrap().insert(
        0,
        json!({"id": "calm", "when": {"top_label": {"step": "tone", "label": "calm"}},
            "then": {"escalate": {"reason": "calm"}}}),
    );
    v["policy"]["on_unresolved"] =
        json!([{"target": "step:tone", "reasons": "any", "action": "propagate"}]);
    let outcome = |claim| {
        let (j, ev) = eval_with(&v, claim);
        (
            serde_json::to_value(j.outcome).unwrap(),
            step(&ev, "tone").meta.as_ref().unwrap().grade,
        )
    };
    assert_eq!(
        outcome(None),
        (
            json!({"escalate": {"reason": "calm"}}),
            ValueGrade::Estimated
        )
    );
    assert_eq!(
        outcome(Some("hint")),
        (
            json!({"unresolved": {"insufficient_grade": {"fields": ["step:tone"]}}}),
            ValueGrade::Hint
        )
    );
}

#[test]
fn admission_and_the_conflict_policy() {
    // An entry from a source the input does not name is ignored; with no
    // other entry the input is missing.
    let mut es = all_entries();
    es[3] = entry(
        "centre_subareas",
        json!(["x"]),
        "third-party",
        0,
        "catalogue",
    );
    let (_, ev) = run(&base(), es);
    let s = input(&ev, "centre_subareas");
    assert!(matches!(
        &s.status,
        rustev_contract::evidence::InputStatus::Unresolved(Unresolved::MissingEvidence { .. })
    ));
    assert_eq!(
        s.entries.as_ref().unwrap()[0].disposition,
        Disposition::Ignored {
            reason: "unbound_source".into()
        }
    );
    // A provenance different from the source's fact is invalid.
    let mut es = all_entries();
    es[3] = entry(
        "centre_subareas",
        json!(["x"]),
        "user-supplied",
        0,
        "geocoder",
    );
    let mut v = base();
    v["inputs"][3]["provenance"] = json!(["third-party", "user-supplied"]);
    let (_, ev) = run(&v, es);
    assert!(matches!(
        &input(&ev, "centre_subareas").status,
        rustev_contract::evidence::InputStatus::Unresolved(Unresolved::InvalidInput { detail, .. })
            if detail == "source-provenance-mismatch"
    ));
    // Two sources disagree.
    let mut srcs = sources();
    let second = json!({"schema": "rustev.source/1", "name": "atlas", "version": "1.0.0",
        "facts": [{"name": "centre_subareas", "provenance": "third-party", "grades": [
            {"path": "", "max_grade": "cached", "reliability": "reliable"}]}]});
    srcs.push(
        rustev_contract::source::SourceDescriptor::parse(second.to_string().as_bytes()).unwrap(),
    );
    let with_rule = |rule: Value| {
        let mut v = base();
        v["inputs"][3]["evidence"]["graded"]["sources"] = json!(["atlas", "geocoder"]);
        v["inputs"][3]["on_disagreement"] = rule;
        compile_with_sources(&def(&v), &[], &[], &srcs, None).unwrap()
    };
    let disagreeing = |extra: Value| {
        let mut es = all_entries();
        es.push(extra);
        snapshot(schema::SNAPSHOT_V2, es)
    };
    let atlas = entry(
        "centre_subareas",
        json!(["harbour"]),
        "third-party",
        2_000,
        "atlas",
    );
    // prefer: the first listed source's value is used; both are recorded.
    let c = with_rule(json!({"prefer": {"sources": ["geocoder", "atlas"]}}));
    let (_, ev) = finish(&c, &disagreeing(atlas.clone()));
    let s = input(&ev, "centre_subareas");
    let r = s.resolution.as_ref().unwrap();
    assert_eq!(r.rule, ResolutionRule::Prefer);
    let entries = s.entries.as_ref().unwrap();
    let UsedEntry::Entry(i) = r.used else {
        panic!("{r:?}")
    };
    assert_eq!(entries[i as usize].source, "geocoder");
    assert_eq!(entries.len(), 2);
    assert_ne!(entries[0].digest, entries[1].digest);
    assert_eq!(
        s.meta.as_ref().unwrap().basis,
        Basis::Resolved {
            input: "centre_subareas".into()
        }
    );
    // treat_as_hint: the used value is lowered to hint.
    let c = with_rule(json!({"treat_as_hint": {"sources": ["atlas", "geocoder"]}}));
    let (_, ev) = finish(&c, &disagreeing(atlas.clone()));
    let s = input(&ev, "centre_subareas");
    assert_eq!(s.meta.as_ref().unwrap().grade, ValueGrade::Hint);
    assert_eq!(s.meta.as_ref().unwrap().sources, ["atlas"]);
    // abstain and require_agreement.
    let c = with_rule(json!("abstain"));
    let (_, ev) = finish(&c, &disagreeing(atlas.clone()));
    assert!(matches!(
        &input(&ev, "centre_subareas").status,
        rustev_contract::evidence::InputStatus::Unresolved(Unresolved::Abstained { rule })
            if rule == "disagreement:centre_subareas"
    ));
    let c = with_rule(json!("require_agreement"));
    let (_, ev) = finish(&c, &disagreeing(atlas));
    assert!(matches!(
        &input(&ev, "centre_subareas").status,
        rustev_contract::evidence::InputStatus::Unresolved(Unresolved::Conflict { .. })
    ));
    // One source with two differing entries is a conflict under prefer.
    let c = with_rule(json!({"prefer": {"sources": ["geocoder", "atlas"]}}));
    let twice = entry(
        "centre_subareas",
        json!(["elsewhere"]),
        "third-party",
        3_000,
        "geocoder",
    );
    let (_, ev) = finish(&c, &disagreeing(twice));
    assert!(matches!(
        &input(&ev, "centre_subareas").status,
        rustev_contract::evidence::InputStatus::Unresolved(Unresolved::Conflict { .. })
    ));
}

#[test]
fn snapshot_versions_follow_the_plan() {
    // A snapshot 2 to a plan 2 is refused, so no claim is dropped.
    let plan2 = rustev_core::compile(
        &common::support_routing(),
        &common::descriptors(),
        &[common::topic_calibration("1.5")],
    )
    .unwrap();
    let s2 = snapshot(schema::SNAPSHOT_V2, vec![]);
    match Evaluation::start(&plan2, &s2, Timestamp::from_ms(NOW).unwrap()) {
        Err(StartError::Schema(d)) => assert!(d.starts_with("snapshot_version"), "{d}"),
        other => panic!("{:?}", other.err()),
    }
    // A plan 3 accepts a snapshot 1, which claims nothing.
    let (_, ev) = finish(
        &compiled(&base()),
        &snapshot(schema::SNAPSHOT, all_entries()),
    );
    assert_eq!(
        input(&ev, "quotes").entries.as_ref().unwrap()[0].claim,
        None
    );
}

/// A supplier's claim lowers a grade and never raises one: the ceiling
/// stands on every node, and evidence records claim and effective grade
/// (spec 032, 3.3.5).
#[test]
fn a_claim_above_the_ceiling_raises_nothing() {
    let mut es = all_entries();
    es[0] = claimed(hotels(), "authoritative");
    es[2] = claimed(district("old-town"), "authoritative");
    let (_, ev) = run(&base(), es);
    let hotels = input(&ev, "hotels");
    let meta = hotels.meta.as_ref().unwrap();
    assert_eq!(meta.grade, ValueGrade::Cached);
    let items = meta.items.as_ref().unwrap();
    assert!(items.iter().all(|i| i.grade == ValueGrade::Cached));
    let e = &hotels.entries.as_ref().unwrap()[0];
    assert_eq!(e.claim, Some(Grade::Authoritative));
    assert_eq!(e.effective, ValueGrade::Cached);
    let district = input(&ev, "district").meta.as_ref().unwrap();
    let fields = district.fields.as_ref().unwrap();
    assert_eq!(fields["kind"].grade, ValueGrade::Hint, "known unreliable");
    assert_eq!(fields["name"].grade, ValueGrade::Authoritative);
    assert_eq!(
        district.grade,
        ValueGrade::Hint,
        "a whole is its weakest part"
    );
}

/// A policy condition is a hard gate at evaluation too: a value claimed
/// below its ceiling is unresolved for the policy (spec 032, 3.9.2).
#[test]
fn a_policy_condition_is_judged_on_the_grade_at_evaluation() {
    let mut v = base();
    v["policy"]["rules"].as_array_mut().unwrap().insert(
        0,
        json!({"id": "some", "when": {"exact": {"cmp": {"left": {"len": {"ref": "input:hotels"}},
            "op": "gt", "right": {"lit": {"integer": 0}}}}},
            "then": {"escalate": {"reason": "some"}}}),
    );
    v["policy"]["on_unresolved"] =
        json!([{"target": "input:hotels", "reasons": "any", "action": "propagate"}]);
    for (grade, want) in [
        ("cached", json!({"escalate": {"reason": "some"}})),
        ("estimated", json!({"escalate": {"reason": "some"}})),
        (
            "hint",
            json!({"unresolved": {"insufficient_grade": {"fields": ["input:hotels"]}}}),
        ),
    ] {
        let mut es = all_entries();
        es[0] = claimed(hotels(), grade);
        let (j, _) = run(&v, es);
        assert_eq!(serde_json::to_value(j.outcome).unwrap(), want, "{grade}");
    }
}

/// An ungraded value never meets `upgrade_to`, so a check reading one is
/// `no_evidence` (spec 032, 3.2.3 and 3.7.3).
#[test]
fn a_check_reading_an_ungraded_set_is_no_evidence() {
    let mut v = base();
    v["inputs"][3].as_object_mut().unwrap().remove("evidence");
    push_step(&mut v, corroborate("estimated", "conflict"));
    push_step(&mut v, is_centre());
    let (_, ev) = run(&v, all_entries());
    let rec = step(&ev, "district_ok").corroboration.as_ref().unwrap();
    assert_eq!(
        rec.checks[0].reason,
        rustev_contract::evidence::CheckReason::BelowGrade {
            read: "input:centre_subareas".into()
        }
    );
    assert_eq!(rec.outcome, CorroborationOutcome::Uncorroborated);
    assert_eq!(rec.grade_after, ValueGrade::Hint);
    assert_eq!(
        unresolved(step(&ev, "is_centre")),
        &Unresolved::insufficient(["step:district_ok/kind".to_string()])
    );
}

/// `all` needs every check, `any` one of them, and one contradiction wins
/// over support; `on_false` decides what a false check is (3.7.3, 3.7.4).
#[test]
fn corroboration_modes_and_false_checks() {
    use CorroborationOutcome::{Contradicted, Corroborated, Uncorroborated};
    // The district's name is in the set; "elsewhere" is not.
    let holds = json!({"ref": "input:district/name"});
    let fails = json!({"lit": {"text": "elsewhere"}});
    let check = |value: &Value, on_false: &str| {
        json!({"predicate": {"member_ref": {"value": value, "set": "input:centre_subareas"}},
            "on_false": on_false})
    };
    let yes = check(&holds, "contradicts");
    let no = check(&fails, "no_evidence");
    let against = check(&fails, "contradicts");
    for (mode, by, want) in [
        ("all", vec![&yes, &yes], Corroborated),
        ("all", vec![&yes, &no], Uncorroborated),
        ("any", vec![&no, &yes], Corroborated),
        ("any", vec![&no, &no], Uncorroborated),
        ("all", vec![&yes, &against], Contradicted),
        ("any", vec![&yes, &against], Contradicted),
    ] {
        let mut v = base();
        let mut c = corroborate("authoritative", "treat_as_hint");
        c["body"]["corroborate"]["mode"] = json!(mode);
        c["body"]["corroborate"]["by"] = json!(by);
        push_step(&mut v, c);
        let (_, ev) = run(&v, all_entries());
        let rec = step(&ev, "district_ok").corroboration.as_ref().unwrap();
        assert_eq!(rec.outcome, want, "{mode} {by:?}");
        let after = if want == Corroborated {
            ValueGrade::Authoritative
        } else {
            ValueGrade::Hint
        };
        assert_eq!(rec.grade_after, after, "{mode} {by:?}");
    }
}

/// Corroborating a model-derived claim raises its grade and leaves its
/// derivation class, provenance and sources (spec 032, 2.1 and 3.7.5).
#[test]
fn a_corroborated_model_claim_stays_model_derived() {
    let mut v = base();
    v["inputs"][2]["provenance"] = json!(["model-derived"]);
    push_step(&mut v, corroborate("authoritative", "conflict"));
    let mut srcs = sources();
    srcs[2].facts.as_mut().unwrap()[0].provenance =
        rustev_contract::definition::ProvenanceClass::ModelDerived;
    let c = compile_with_sources(&def(&v), &[], &[], &srcs, None).unwrap();
    let mut es = all_entries();
    es[2]["provenance"] = json!("model-derived");
    let (_, ev) = finish(&c, &snapshot(schema::SNAPSHOT_V2, es));
    let s = step(&ev, "district_ok");
    assert!(matches!(
        s.status,
        rustev_contract::evidence::StepStatus::Resolved {
            derivation: rustev_contract::judgment::Derivation::ModelDerived,
            ..
        }
    ));
    let meta = s.meta.as_ref().unwrap();
    assert_eq!(meta.grade, ValueGrade::Authoritative);
    assert_eq!(
        meta.provenance,
        [rustev_contract::definition::ProvenanceClass::ModelDerived]
    );
    assert_eq!(meta.sources, ["geocoder"]);
}

/// Each disagreement rule over two sources, and over one source that
/// contradicts itself: which entry is used, at its own source's grade, what
/// evidence records, and freshness judged on the used entry (spec 032, 3.8).
#[test]
fn disagreements_are_resolved_and_recorded_by_rule() {
    let mut srcs = sources();
    let atlas = json!({"schema": "rustev.source/1", "name": "atlas", "version": "1.0.0",
        "facts": [{"name": "centre_subareas", "provenance": "third-party", "grades": [
            {"path": "", "max_grade": "cached", "reliability": "reliable"}]}]});
    srcs.push(
        rustev_contract::source::SourceDescriptor::parse(atlas.to_string().as_bytes()).unwrap(),
    );
    // The geocoder's entry is 1 000 ms old; `extra` is the second one.
    let eval = |rule: &Value, freshness: Value, extra: Value| {
        let mut v = base();
        v["inputs"][3]["evidence"]["graded"]["sources"] = json!(["atlas", "geocoder"]);
        v["inputs"][3]["on_disagreement"] = rule.clone();
        v["inputs"][3]["freshness"] = freshness;
        let c = compile_with_sources(&def(&v), &[], &[], &srcs, None).unwrap();
        let mut es = all_entries();
        es.push(extra);
        let (_, ev) = finish(&c, &snapshot(schema::SNAPSHOT_V2, es));
        input(&ev, "centre_subareas").clone()
    };
    let second = |source: &str, age: i64| {
        entry(
            "centre_subareas",
            json!(["harbour"]),
            "third-party",
            age,
            source,
        )
    };
    let reason = |i: &InputEvidence| match &i.status {
        rustev_contract::evidence::InputStatus::Unresolved(u) => Some(u.kind().name()),
        _ => None,
    };
    let listed = |rule: &str, first: &str, last: &str| json!({rule: {"sources": [first, last]}});
    let prefer_atlas = listed("prefer", "atlas", "geocoder");
    let any_age = || json!("not_required");
    // (rule, recorded rule, unresolved reason, used entry and its grade)
    for (rule, name, unresolved, used) in [
        (
            prefer_atlas.clone(),
            ResolutionRule::Prefer,
            None,
            Some((1, ValueGrade::Cached)),
        ),
        (
            listed("prefer", "geocoder", "atlas"),
            ResolutionRule::Prefer,
            None,
            Some((0, ValueGrade::Authoritative)),
        ),
        (
            listed("treat_as_hint", "geocoder", "atlas"),
            ResolutionRule::TreatAsHint,
            None,
            Some((0, ValueGrade::Hint)),
        ),
        (
            json!("require_agreement"),
            ResolutionRule::RequireAgreement,
            Some("conflict"),
            None,
        ),
        (
            json!("abstain"),
            ResolutionRule::Abstain,
            Some("abstained"),
            None,
        ),
    ] {
        let i = eval(&rule, any_age(), second("atlas", 2_000));
        assert_eq!(reason(&i), unresolved, "{rule}");
        let r = i.resolution.as_ref().unwrap();
        assert_eq!(r.rule, name, "{rule}");
        let want = used.map_or(UsedEntry::None, |(n, _)| UsedEntry::Entry(n));
        assert_eq!(r.used, want, "{rule}");
        let entries = i.entries.as_ref().unwrap();
        for (n, e) in entries.iter().enumerate() {
            let want = if used.is_some_and(|(u, _)| u == n as u64) {
                Disposition::Used
            } else {
                Disposition::Outvoted
            };
            assert_eq!(e.disposition, want, "{rule} entry {n}");
        }
        assert_eq!(entries[0].ceiling, ValueGrade::Authoritative);
        assert_eq!(entries[1].ceiling, ValueGrade::Cached);
        assert_eq!(i.meta.as_ref().map(|m| m.grade), used.map(|(_, g)| g));
        // One source that contradicts itself is a conflict under any rule.
        let i = eval(&rule, any_age(), second("geocoder", 2_000));
        assert_eq!(reason(&i), Some("conflict"), "{rule} within one source");
        assert_eq!(i.resolution.as_ref().unwrap().used, UsedEntry::None);
    }
    // The preferred entry is stale, whatever the age of the outvoted one.
    let limit = || json!({"max_age_ms": 1_500});
    let i = eval(&prefer_atlas, limit(), second("atlas", 1_501));
    assert_eq!(reason(&i), Some("stale_evidence"));
    let i = eval(&prefer_atlas, limit(), second("atlas", 1_500));
    assert_eq!(reason(&i), None);
}

/// `top_k@1` excludes an eligible item whose key is `null`, naming the path
/// it could not read (spec 032, 3.4.4).
#[test]
fn top_k_excludes_an_item_whose_key_is_null() {
    let mut v = base();
    v["inputs"].as_array_mut().unwrap().push(
        json!({"name": "rooms", "type": {"list": {"max_items": 8, "item": {"record": {"fields": [
            {"name": "id", "type": {"text": {"max_bytes": 8}}},
            {"name": "rate", "type": {"nullable": {"type": "decimal"}}}]}}}},
            "provenance": ["user-supplied"], "freshness": "not_required"}),
    );
    for s in [
        json!({"id": "open", "body": {"exact": {"op": "filter_with_reasons", "version": 1,
            "args": {"list": "input:rooms", "id_field": "id", "rules": []}}}}),
        json!({"id": "best", "body": {"exact": {"op": "top_k", "version": 1,
            "args": {"list": "input:rooms", "id_field": "id", "among": "step:open",
                "key": {"ref": "item:rate"}, "direction": "ascending", "k": 2}}}}),
    ] {
        push_step(&mut v, s);
    }
    let mut es = all_entries();
    es.push(entry(
        "rooms",
        json!([{"id": "r1", "rate": "100"}, {"id": "r2", "rate": null}]),
        "user-supplied",
        0,
        "form",
    ));
    let c = compiled(&v);
    let s = snapshot(schema::SNAPSHOT_V2, es);
    let e = Evaluation::start(&c, &s, Timestamp::from_ms(NOW).unwrap()).unwrap();
    let Some(V::Shortlist(best)) = e.exact_value("best") else {
        panic!("{:?}", e.exact_value("best"))
    };
    assert_eq!(best.ids, ["r1"]);
    assert_eq!(best.excluded.len(), 1);
    assert_eq!(best.excluded[0].id, "r2");
    assert_eq!(best.excluded[0].reasons, ["missing:rate"]);
}

/// A join item with no entry is excluded `unmatched` whether or not another
/// item matched, also under an explicit requirement, and any other operator
/// reads it as missing evidence (spec 032, 3.4.4 and 3.5.4). The result still
/// has the weakest grade the join read.
#[test]
fn a_join_without_any_entry_excludes_every_item_as_unmatched() {
    let mut v = base();
    push_step(
        &mut v,
        json!({"id": "live", "body": {"exact": {"op": "filter_with_reasons", "version": 1,
            "args": {"list": "step:joined", "id_field": "id", "rules": [
                {"name": "under_budget", "predicate": {"cmp": {
                    "left": {"graded": {"ref": "item:match/price",
                        "require": {"min": "authoritative", "max_age_ms": {"ms": 1000}}}},
                    "op": "le", "right": {"lit": {"decimal": "200"}}}}}]}}}}),
    );
    push_step(
        &mut v,
        json!({"id": "count", "body": {"exact": {"op": "count_where", "version": 1,
            "args": {"list": "step:joined", "predicate": decimal_le("item:match/price", "200")}}}}),
    );
    let c = compiled(&v);
    for (claim, grade) in [(None, ValueGrade::Cached), (Some("hint"), ValueGrade::Hint)] {
        let mut es = all_entries();
        es[1]["value"] = json!({});
        if let Some(g) = claim {
            es[1] = claimed(es[1].clone(), g);
        }
        let s = snapshot(schema::SNAPSHOT_V2, es);
        let e = Evaluation::start(&c, &s, Timestamp::from_ms(NOW).unwrap()).unwrap();
        for id in ["affordable", "live"] {
            let Some(V::Filtered(list)) = e.exact_value(id) else {
                panic!("{id}: {:?}", e.status_of(&format!("step:{id}")))
            };
            assert!(list.eligible.is_empty(), "{id}");
            let excluded: Vec<_> = list
                .excluded
                .iter()
                .map(|x| (x.id.as_str(), x.reasons.clone()))
                .collect();
            let unmatched = || vec!["unmatched".to_string()];
            assert_eq!(
                excluded,
                [
                    ("h1", unmatched()),
                    ("h2", unmatched()),
                    ("h3", unmatched())
                ],
                "{id}"
            );
        }
        let (_, ev) = e.finish("d").unwrap();
        assert_eq!(
            step(&ev, "affordable").meta.as_ref().unwrap().grade,
            grade,
            "{claim:?}"
        );
        assert_eq!(
            unresolved(step(&ev, "count")),
            &Unresolved::missing(["joined/*".to_string()])
        );
    }
}

/// The plan states a corroboration step's derivation class as its claim's,
/// the worst case over the classes its input accepts (spec 032, 2.1; spec
/// 002, 3.12.3), and evidence agrees.
#[test]
fn a_corroboration_step_has_its_claims_derivation_in_plan_and_evidence() {
    use rustev_contract::definition::ProvenanceClass;
    use rustev_contract::evidence::StepStatus;
    use rustev_contract::judgment::Derivation;
    for (accepted, attested, want) in [
        (
            json!(["third-party"]),
            ProvenanceClass::ThirdParty,
            Derivation::ExactDerived,
        ),
        (
            json!(["model-derived"]),
            ProvenanceClass::ModelDerived,
            Derivation::ModelDerived,
        ),
        (
            json!(["model-derived", "third-party"]),
            ProvenanceClass::ModelDerived,
            Derivation::ModelDerived,
        ),
    ] {
        let mut v = base();
        v["inputs"][2]["provenance"] = accepted.clone();
        push_step(&mut v, corroborate("authoritative", "conflict"));
        // A step computed from the corroborated value is mixed. It reads the
        // claim, which a check accepts (spec 038, 3.9.2).
        push_step(&mut v, is_centre());
        v["actionability"] = json!({"caller_controlled": [], "remediations": [],
            "questions": [], "constraint_groups": [], "checks": [{"id": "district",
                "subject": "district", "on_fail": {"by_provenance": {}, "default": "abstain"},
                "test": {"cmp": {"left": {"len": {"ref": "input:centre_subareas"}}, "op": "ge",
                    "right": {"lit": {"integer": 0}}}}}]});
        let mut srcs = sources();
        srcs[2].facts.as_mut().unwrap()[0].provenance = attested;
        let c = compile_with_sources(&def(&v), &[], &[], &srcs, None).unwrap();
        let planned = |id: &str| c.plan.steps.iter().find(|s| s.id == id).unwrap().derivation;
        assert_eq!(planned("district_ok"), want, "{accepted}");
        let read = if want == Derivation::ExactDerived {
            Derivation::ExactDerived
        } else {
            Derivation::MixedDerived
        };
        assert_eq!(planned("is_centre"), read, "{accepted}");
        let mut es = all_entries();
        es[2]["provenance"] = json!(attested);
        let (_, ev) = finish(&c, &snapshot(schema::SNAPSHOT_V2, es));
        for id in ["district_ok", "is_centre"] {
            let StepStatus::Resolved { derivation, .. } = &step(&ev, id).status else {
                panic!("{id} resolves")
            };
            assert_eq!(*derivation, planned(id), "{id} {accepted}");
        }
    }
}

/// A base definition with a first policy rule and its handler.
fn gated(when: Value, target: &str) -> Value {
    let mut v = base();
    v["policy"]["rules"].as_array_mut().unwrap().insert(
        0,
        json!({"id": "gate", "when": when, "then": {"escalate": {"reason": "met"}}}),
    );
    v["policy"]["on_unresolved"] =
        json!([{"target": target, "reasons": "any", "action": "propagate"}]);
    v
}

fn over_merged(id: &str) -> Value {
    json!({"id": id, "body": {"exact": {"op": "filter_with_reasons", "version": 1,
        "args": {"list": "step:merged", "id_field": "id", "rules": [
            {"name": "under_budget", "predicate": decimal_le("item:price", "200")}]}}}})
}

/// A merged list has the lowest grade of its fields and of the two lists its
/// items come from, and a gate on its items is judged on it (spec 032, 3.2.3,
/// 3.6.3 and 3.9.2).
#[test]
fn a_gate_on_a_merged_list_is_judged_on_its_combined_grade() {
    let met = json!({"escalate": {"reason": "met"}});
    let not_met = json!({"escalate": {"reason": "review"}});
    let low = json!({"unresolved": {"insufficient_grade": {"fields": ["step:merged"]}}});
    let none = json!([]);
    let all = hotels()["value"].clone();
    for (op, items, claims, want, grade) in [
        (
            "nonempty",
            &all,
            ["cached", "authoritative"],
            &met,
            ValueGrade::Cached,
        ),
        (
            "empty",
            &all,
            ["cached", "authoritative"],
            &not_met,
            ValueGrade::Cached,
        ),
        (
            "nonempty",
            &all,
            ["hint", "authoritative"],
            &low,
            ValueGrade::Hint,
        ),
        (
            "empty",
            &all,
            ["hint", "authoritative"],
            &low,
            ValueGrade::Hint,
        ),
        // Which items matched is read from the overlay.
        ("nonempty", &all, ["cached", "hint"], &low, ValueGrade::Hint),
        // An empty list keeps the grade of what was found empty.
        (
            "empty",
            &none,
            ["cached", "authoritative"],
            &met,
            ValueGrade::Cached,
        ),
        (
            "nonempty",
            &none,
            ["estimated", "authoritative"],
            &not_met,
            ValueGrade::Estimated,
        ),
        (
            "empty",
            &none,
            ["hint", "authoritative"],
            &low,
            ValueGrade::Hint,
        ),
    ] {
        let mut es = all_entries();
        es[0]["value"] = items.clone();
        es[0] = claimed(es[0].clone(), claims[0]);
        es[1] = claimed(es[1].clone(), claims[1]);
        let (j, ev) = run(&gated(json!({op: "step:merged"}), "step:merged"), es);
        assert_eq!(
            &serde_json::to_value(j.outcome).unwrap(),
            want,
            "{op} {claims:?}"
        );
        assert_eq!(
            step(&ev, "merged").meta.as_ref().unwrap().grade,
            grade,
            "{op} {claims:?}"
        );
    }
}

/// When every item of a merged list lacks a field, a filter excludes each
/// `missing:<field>`; the result has the grade of the merged list, so a gate
/// on it is judged on what was found missing (spec 032, 3.4.4 and 3.6.2).
#[test]
fn a_field_missing_from_every_merged_item_is_named_as_missing() {
    let mut v = gated(json!({"empty": "step:merged_ok"}), "step:merged_ok");
    push_step(&mut v, over_merged("merged_ok"));
    let c = compiled(&v);
    for (claim, grade, want) in [
        (
            "authoritative",
            ValueGrade::Cached,
            json!({"escalate": {"reason": "met"}}),
        ),
        (
            "hint",
            ValueGrade::Hint,
            json!({"unresolved": {"insufficient_grade": {"fields": ["step:merged_ok"]}}}),
        ),
    ] {
        let mut es = all_entries();
        es[1]["value"] = json!({});
        es[1] = claimed(es[1].clone(), claim);
        let s = snapshot(schema::SNAPSHOT_V2, es);
        let e = Evaluation::start(&c, &s, Timestamp::from_ms(NOW).unwrap()).unwrap();
        let Some(V::Filtered(f)) = e.exact_value("merged_ok") else {
            panic!("{:?}", e.status_of("step:merged_ok"))
        };
        assert!(f.eligible.is_empty());
        let reasons: Vec<_> = f.excluded.iter().map(|x| x.reasons.join(",")).collect();
        assert_eq!(reasons, ["missing:price"; 3]);
        let (j, ev) = e.finish("d").unwrap();
        assert_eq!(
            step(&ev, "merged_ok").meta.as_ref().unwrap().grade,
            grade,
            "{claim}"
        );
        assert_eq!(serde_json::to_value(j.outcome).unwrap(), want, "{claim}");
    }
}

/// Reading an absent field of one merged record is missing evidence in a
/// step and in the policy, and the record has the grade of the side that
/// lacks it (spec 032, 3.4.4, 3.6.2 and 3.6.3).
#[test]
fn an_absent_field_of_a_merged_record_is_missing_evidence() {
    let mut v = gated(
        json!({"exact": decimal_le("step:offer/price", "200")}),
        "step:offer",
    );
    v["inputs"].as_array_mut().unwrap().extend([
        json!({"name": "listing", "type": {"record": {"fields": [
            {"name": "id", "type": {"text": {"max_bytes": 8}}},
            {"name": "price", "type": "decimal"}]}},
            "provenance": ["user-supplied"], "freshness": "not_required"}),
        json!({"name": "live", "type": {"record": {"fields": [
            {"name": "price", "type": {"nullable": {"type": "decimal"}}}]}},
            "provenance": ["third-party"], "freshness": "not_required",
            "evidence": {"graded": {"sources": ["live-quote"], "caps": []}}}),
    ]);
    push_step(
        &mut v,
        json!({"id": "offer", "body": {"exact": {"op": "merge_fields", "version": 1, "args": {
            "base": "input:listing", "overlay": "input:live", "rules": [
                {"field": "id", "rule": "base_only"},
                {"field": "price", "rule": "overlay_only"}]}}}}),
    );
    push_step(
        &mut v,
        compare_step("cheap", decimal_le("step:offer/price", "200")),
    );
    let mut srcs = sources();
    let mut fact = srcs[1].facts.as_ref().unwrap()[0].clone();
    fact.name = "live".into();
    srcs[1].facts.as_mut().unwrap().push(fact);
    let c = compile_with_sources(&def(&v), &[], &[], &srcs, None).unwrap();
    let missing = Unresolved::missing(["step:offer/price".to_string()]);
    for (price, claim, grade, want) in [
        (
            json!("180"),
            "authoritative",
            ValueGrade::Authoritative,
            None,
        ),
        (
            json!(null),
            "authoritative",
            ValueGrade::Authoritative,
            Some(&missing),
        ),
        (json!(null), "hint", ValueGrade::Hint, Some(&missing)),
    ] {
        let mut es = all_entries();
        es.push(entry(
            "listing",
            json!({"id": "h1", "price": "150"}),
            "user-supplied",
            0,
            "form",
        ));
        es.push(claimed(
            entry(
                "live",
                json!({"price": price}),
                "third-party",
                0,
                "live-quote",
            ),
            claim,
        ));
        let (j, ev) = finish(&c, &snapshot(schema::SNAPSHOT_V2, es));
        assert_eq!(step(&ev, "offer").meta.as_ref().unwrap().grade, grade);
        let outcome = serde_json::to_value(j.outcome).unwrap();
        match want {
            None => {
                assert!(step(&ev, "cheap").meta.is_some());
                assert_eq!(outcome, json!({"escalate": {"reason": "met"}}));
            }
            Some(u) => {
                assert_eq!(unresolved(step(&ev, "cheap")), u, "{claim}");
                assert_eq!(outcome, json!({"unresolved": u}), "{claim}");
            }
        }
    }
}

/// Entries that agree and have one time are used in an order the snapshot
/// does not decide: the lowest grade, then the first source name (spec 032,
/// 3.8.3).
#[test]
fn agreeing_entries_of_one_time_are_used_in_a_fixed_order() {
    let mut srcs = sources();
    let mut second = |name: &str, grade: &str| {
        let doc = json!({"schema": "rustev.source/1", "name": name, "version": "1.0.0",
            "facts": [{"name": "centre_subareas", "provenance": "third-party", "grades": [
                {"path": "", "max_grade": grade, "reliability": "reliable"}]}]});
        srcs.push(
            rustev_contract::source::SourceDescriptor::parse(doc.to_string().as_bytes()).unwrap(),
        );
    };
    second("atlas", "authoritative");
    second("survey", "cached");
    let mut v = base();
    v["inputs"][3]["evidence"]["graded"]["sources"] = json!(["atlas", "geocoder", "survey"]);
    let c = compile_with_sources(&def(&v), &[], &[], &srcs, None).unwrap();
    let from = |source: &str, age: i64, claim: Option<&str>| {
        let mut e = subareas();
        e["source"] = json!(source);
        e["as_of_ms"] = json!(NOW - age);
        claim.map_or(e.clone(), |g| claimed(e, g))
    };
    for (entries, source, grade) in [
        // The newest decides first.
        (
            [from("atlas", 10, None), from("survey", 20, None)],
            "atlas",
            ValueGrade::Authoritative,
        ),
        (
            [from("atlas", 10, None), from("survey", 10, None)],
            "survey",
            ValueGrade::Cached,
        ),
        (
            [from("atlas", 10, None), from("geocoder", 10, None)],
            "atlas",
            ValueGrade::Authoritative,
        ),
        (
            [from("atlas", 10, None), from("geocoder", 10, Some("hint"))],
            "geocoder",
            ValueGrade::Hint,
        ),
        (
            [
                from("atlas", 10, None),
                from("atlas", 10, Some("estimated")),
            ],
            "atlas",
            ValueGrade::Estimated,
        ),
    ] {
        for reversed in [false, true] {
            let mut es = all_entries();
            es.pop();
            es.extend(entries.iter().cloned());
            if reversed {
                es.reverse();
            }
            let (_, ev) = finish(&c, &snapshot(schema::SNAPSHOT_V2, es));
            let i = input(&ev, "centre_subareas");
            let meta = i.meta.as_ref().unwrap();
            assert_eq!(
                (meta.sources.as_slice(), meta.grade),
                (&[source.to_string()][..], grade),
                "reversed {reversed}"
            );
        }
    }
}
