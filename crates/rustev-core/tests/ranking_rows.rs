//! Spec 039, 3.2 to 3.12: compile refusals and evaluation rows beyond
//! `ranking_compile.rs` and `ranking_evaluate.rs`. SYNTHETIC only.
mod common;
use common::rank::{fixture, snapshot};
use rustev_contract::definition::{Definition, Operation};
use rustev_contract::descriptor::{BackendDescriptor, OutputKind};
use rustev_contract::evidence::{EvidenceRecord, StepEvidence, StepStatus};
use rustev_contract::judgment::{Judgment, NoticeKind, Unresolved};
use rustev_contract::output::{RankingScores, RawOutput};
use rustev_contract::ranking_result::{
    DropReason, SelectionBackfill, SelectionModel, SelectionOrigin,
};
use rustev_core::compile::ShortfallReason as S;
use rustev_core::{Category as C, Evaluation, Refusal, SemanticRequest, Supplied, compile};
use serde_json::{Value as Json, json};

/// The fixture after `edit` changed its JSON.
fn edited(edit: impl FnOnce(&mut Json)) -> (Definition, BackendDescriptor) {
    let (d, b) = fixture();
    let mut v = serde_json::to_value(&d).unwrap();
    edit(&mut v);
    (serde_json::from_value(v).unwrap(), b)
}
fn refused(edit: impl FnOnce(&mut Json)) -> Refusal {
    let (d, b) = edited(edit);
    compile(&d, &[b], &[]).unwrap_err()
}
fn push(v: &mut Json, step: Json) {
    v["steps"].as_array_mut().unwrap().push(step);
}
fn when(v: &mut Json, cond: Json) {
    v["policy"]["rules"].as_array_mut().unwrap().insert(
        0,
        json!({"id":"first","when":cond,"then":{"propose":{"action":"recommend","params":[]}}}),
    );
}
/// `top_k` over the pool, by `item:n`, largest first.
fn by_n() -> Json {
    json!({"id":"by_n","body":{"exact":{"op":"top_k","version":1,"args":{"list":"input:items","id_field":"id",
        "among":"step:pool","key":{"ref":"item:n"},"direction":"descending","k":5}}}})
}
fn number_field(v: &mut Json) {
    v["inputs"][0]["type"]["list"]["item"]["record"]["fields"]
        .as_array_mut()
        .unwrap()
        .push(json!({"name":"n","type":"integer"}));
}
fn step<'a>(e: &'a EvidenceRecord, id: &str) -> &'a StepEvidence {
    e.steps.iter().find(|s| s.step == id).unwrap()
}
/// Evaluate over `items`, answering every request through `answer`.
fn evaluate(
    d: &Definition,
    b: BackendDescriptor,
    items: Json,
    mut answer: impl FnMut(&SemanticRequest) -> Supplied,
) -> (Judgment, EvidenceRecord) {
    let c = compile(d, &[b], &[]).unwrap();
    let mut snap = snapshot();
    snap.entries[0].value = items;
    let mut ev = Evaluation::start(&c, &snap, common::ts(common::NOW)).unwrap();
    while !ev.pending().is_empty() {
        for r in ev.pending() {
            let a = answer(&r);
            ev.supply(&r.step, &r.instance, a).unwrap();
        }
    }
    ev.finish("rows").unwrap()
}
fn ids(e: &EvidenceRecord) -> Vec<(&str, SelectionOrigin)> {
    let s = step(e, "chosen").selection.as_ref().unwrap();
    s.entries
        .iter()
        .map(|x| (x.id.as_str(), x.origin))
        .collect()
}
fn listwise(ids: &[&str]) -> Supplied {
    Supplied::Output(RawOutput::Ranking {
        ids: ids.iter().map(|i| i.to_string()).collect(),
        scores: RankingScores::None,
    })
}
fn score(r: &SemanticRequest, of: impl Fn(&str) -> f64) -> Supplied {
    let p: Json = serde_json::from_slice(&r.projection).unwrap();
    let id = p["candidates"][0].as_str().unwrap();
    Supplied::Output(RawOutput::Scores([(id.to_string(), of(id))].into()))
}

/// 3.12, category 3, phase e: no parameter reads a rank step and no semantic
/// condition reads a selection, refused before a missing backend (phase f).
#[test]
fn what_the_policy_may_not_read_is_refused_before_binding() {
    let refused = |edit: &dyn Fn(&mut Json)| {
        let (d, mut b) = edited(edit);
        b.ranking = None;
        let e = compile(&d, &[b], &[]).unwrap_err();
        (e.category, e.subject)
    };
    let param = |v: &mut Json| {
        v["policy"]["rules"][0]["then"]["propose"]["params"] =
            json!([{"name":"r","value":{"ref":"step:ranked"}}]);
    };
    assert_eq!(
        refused(&param),
        (C::KindMismatch, "policy:rule:default".into())
    );
    for cond in [
        json!({"expectation_at_least":{"step":"chosen","value":"1"}}),
        json!({"top_mass_below":{"step":"chosen","threshold":"0.5","uncalibrated_threshold":{"declared":{"reason":"t"}}}}),
        json!({"not":{"any":[{"top_label":{"step":"chosen","label":"a"}}]}}),
    ] {
        assert_eq!(
            refused(&|v| when(v, cond.clone())),
            (C::KindMismatch, "policy:rule:first".into()),
            "{cond}"
        );
    }
    assert_eq!(refused(&|_| ()).0, C::NoCapableBackend);
}

/// 3.12, category 11: the declaration's own rows.
#[test]
fn rank_declarations_that_are_not_well_formed_are_refused() {
    for (field, value) in [
        ("task", json!("")),
        ("question", json!("")),
        ("bind", json!("")),
        ("bind", json!("a b")),
        ("candidates", json!("step:chosen")),
    ] {
        let e = refused(|v| {
            v["steps"][1]["body"]["rank"][field] = value.clone();
            // A candidates cycle would be another refusal.
            if field == "candidates" {
                v["steps"][2]["body"]["select"]["from"] = json!("step:pool");
            }
        });
        assert_eq!(
            (e.category, e.subject.as_str()),
            (C::InvalidDefinition, "step:ranked"),
            "{field} {value}: {e}"
        );
    }
}

/// 3.12, category 5: a rank step is held to the existing backend checks, and
/// an unknown named backend is a shortfall. Category 7: its projection bound.
#[test]
fn a_rank_step_is_held_to_the_existing_backend_checks() {
    let pinned = format!("sha256:{}", "e".repeat(64));
    let shortfall = |edit: &dyn Fn(&mut Json), max_bytes: Option<u64>| {
        let (d, mut b) = edited(|v| edit(&mut v["steps"][1]["body"]["rank"]["backend"]));
        if let Some(n) = max_bytes {
            b.input_limit.max_bytes = n;
        }
        let e = compile(&d, &[b], &[]).unwrap_err();
        assert_eq!(
            (e.category, e.subject.as_str()),
            (C::NoCapableBackend, "step:ranked")
        );
        assert_eq!(e.shortfalls.len(), 1);
        assert_eq!(e.shortfalls[0].reasons.len(), 1);
        e.shortfalls[0].reasons[0].clone()
    };
    assert!(matches!(
        shortfall(&|b| b["artifact"] = json!({"pinned":pinned}), None),
        S::ArtifactPin { .. }
    ));
    assert!(matches!(
        shortfall(&|b| b["min_determinism"] = json!("bitwise"), None),
        S::Determinism { .. }
    ));
    assert!(matches!(
        shortfall(&|b| b["binding"] = json!({"backend":"absent"}), None),
        S::UnknownBackend
    ));
    assert!(matches!(
        shortfall(&|_| (), Some(16)),
        S::InputLimit { max: 16, .. }
    ));
    let e = refused(|v| v["limits"]["max_projection_bytes"] = json!(16));
    assert_eq!(
        (e.category, e.subject.as_str()),
        (C::Budget, "step:ranked"),
        "{e}"
    );
}

/// 3.10.8: under `backfill_all` the backend failures are absorbed, so a
/// handler need not name them; under `propagate` it must.
#[test]
fn a_handler_names_the_failures_that_can_reach_it() {
    let with = |policy: &str| {
        edited(|v| {
            v["steps"][2]["body"]["select"]["on_backend_failure"] = json!(policy);
            v["policy"]["on_unresolved"] = json!([{"target":"step:chosen",
                "reasons":{"only":["missing_evidence","invalid_input","conflict"]},
                "action":{"escalate":{"reason":"missing"}}}]);
            v["policy"]["rules"][0]["then"]["propose"]["params"] =
                json!([{"name":"chosen","value":{"ref":"step:chosen"}}]);
        })
    };
    let (d, b) = with("backfill_all");
    compile(&d, &[b], &[]).unwrap();
    let (d, b) = with("propagate");
    let e = compile(&d, &[b], &[]).unwrap_err();
    assert_eq!(e.category, C::UnhandledUnresolved);
    for reason in [
        "backend_unavailable",
        "invalid_backend_output",
        "budget_exhausted",
        "deadline_exceeded",
    ] {
        assert!(e.detail.contains(reason), "{e}");
    }
}

/// 3.12: under `truncate_visible`, a request over the budget is a
/// `budget_exhausted` failure of that candidate (3.6).
#[test]
fn a_request_over_the_budget_is_a_failed_candidate() {
    let (d, b) = edited(|v| {
        v["steps"][1]["body"]["rank"]["mode"] = json!("pointwise");
        v["limits"]["max_semantic_requests"] = json!(2);
        v["limits"]["on_excess"] = json!("truncate_visible");
    });
    let mut asked = vec![];
    let (_, e) = evaluate(&d, b, json!([{"id":"a"},{"id":"b"},{"id":"c"}]), |r| {
        asked.push(r.instance[0].clone());
        score(r, |id| if id == "b" { 2.0 } else { 1.0 })
    });
    assert_eq!(asked, ["cand/a", "cand/b"]);
    let ranking = step(&e, "ranked").ranking.as_ref().unwrap();
    let ranking = ranking.ranking.as_ref().unwrap();
    assert!(ranking.partial);
    let [dropped] = &ranking.dropped[..] else {
        panic!("{:?}", ranking.dropped)
    };
    assert_eq!(dropped.id, "c");
    assert_eq!(
        dropped.reason,
        DropReason::Failed {
            reason: Unresolved::BudgetExhausted {
                resource: "semantic_requests".into()
            }
        }
    );
    use SelectionOrigin::{Backfill, Model};
    assert_eq!(ids(&e), [("b", Model), ("a", Model), ("c", Backfill)]);
}

/// 3.4: the request holds the presented items, the bound items and the
/// projected values, and nothing else.
#[test]
fn the_whole_request_of_a_pointwise_and_a_pairwise_step() {
    for (mode, presented, options, asked) in [
        (json!("pointwise"), &["a"][..], json!([]), 2),
        (
            json!({"pairwise":{"schedule":"round_robin@1","max_comparisons":64}}),
            &["a", "b"][..],
            json!(["first", "second"]),
            1,
        ),
    ] {
        let (d, b) = edited(|v| {
            number_field(v);
            let rank = &mut v["steps"][1]["body"]["rank"];
            rank["mode"] = mode.clone();
            rank["items"] = json!({"list":{"list":"input:items","id_field":"id"}});
            rank["project"] = json!(["bind:candidate", "input:items"]);
        });
        let item = |id: &str| json!({"id":id,"n":if id == "a" {1} else {2}});
        let all = json!([item("a"), item("b")]);
        let mut first = None;
        let mut count = 0;
        evaluate(&d, b, all.clone(), |r| {
            count += 1;
            first.get_or_insert_with(|| serde_json::from_slice::<Json>(&r.projection).unwrap());
            Supplied::Failed(Unresolved::DeadlineExceeded)
        });
        assert_eq!(count, asked);
        let mode = mode.as_str().unwrap_or("pairwise");
        let items: Vec<Json> = presented.iter().map(|id| item(id)).collect();
        assert_eq!(
            first.unwrap(),
            json!({
                "operation":"rank","mode":mode,"task":"fit","question":"Which fits?",
                "candidates":presented,"options":options,"instance":{},
                "presented":presented.iter().map(|id| json!({"id":id,"item":item(id)})).collect::<Vec<_>>(),
                "values":{"bind:candidate":items,"input:items":all}
            })
        );
    }
}

/// 3.5.3: an id the filter excluded is `outside_pool`; any other is unknown.
#[test]
fn an_excluded_id_is_outside_the_pool() {
    let (d, b) = edited(|v| {
        number_field(v);
        v["steps"][0]["body"]["exact"]["args"]["rules"] = json!([{"name":"small",
            "predicate":{"cmp":{"left":{"ref":"item:n"},"op":"le","right":{"lit":{"integer":2}}}}}]);
    });
    let items = json!([{"id":"a","n":1},{"id":"b","n":2},{"id":"c","n":3}]);
    let (_, e) = evaluate(&d, b, items, |_| listwise(&["c", "b", "zz"]));
    let ranking = step(&e, "ranked").ranking.as_ref().unwrap();
    let dropped: Vec<_> = ranking.ranking.as_ref().unwrap().dropped.iter().collect();
    assert_eq!(dropped.len(), 2);
    assert_eq!(
        (dropped[0].id.as_str(), &dropped[0].reason),
        ("c", &DropReason::OutsidePool)
    );
    assert_eq!(
        (dropped[1].id.as_str(), &dropped[1].reason),
        ("zz", &DropReason::UnknownId)
    );
    use SelectionOrigin::{Backfill, Model};
    assert_eq!(ids(&e), [("b", Model), ("a", Backfill)]);
}

/// 3.2.1 and 3.11.1: equal scores follow the `order_of` step, whose lineage
/// the ranking carries.
#[test]
fn equal_scores_follow_the_order_of_step() {
    for order in [false, true] {
        let (d, b) = edited(|v| {
            number_field(v);
            push(v, by_n());
            let rank = &mut v["steps"][1]["body"]["rank"];
            rank["mode"] = json!("pointwise");
            if order {
                rank["tie_break"] = json!({"order_of":"step:by_n"});
            }
        });
        let items = json!([{"id":"a","n":1},{"id":"b","n":3},{"id":"c","n":2}]);
        let (_, e) = evaluate(&d, b, items, |r| score(r, |_| 1.0));
        let selection = step(&e, "chosen").selection.as_ref().unwrap();
        let got: Vec<&str> = selection.entries.iter().map(|x| x.id.as_str()).collect();
        assert_eq!(
            got,
            if order {
                ["b", "c", "a"]
            } else {
                ["a", "b", "c"]
            }
        );
        let steps = &selection.entries[0].lineage.steps;
        assert_eq!(steps.iter().any(|s| s.contains("by_n")), order, "{steps:?}");
    }
}

/// 3.10.1: a semantic `rank` step is a source too: highest score first, ties
/// by id.
#[test]
fn a_selection_reads_a_semantic_rank_step() {
    let (d, mut b) = edited(|v| {
        v["steps"][1]["body"] = json!({"semantic":{"operation":"rank","task":"fit","question":"Which fits?",
            "options":[],"candidates":{"from":"step:pool"},"requires":"scores","project":[],"for_each":[],
            "backend":{"min_determinism":"unspecified","artifact":"any","binding":"auto"},
            "calibration":"none","fallback":"none"}});
        v["steps"][2]["body"]["select"]["k"] = json!(2);
    });
    b.operations
        .push(common::support(Operation::Rank, OutputKind::Scores, 16));
    let items = json!([{"id":"a"},{"id":"c"},{"id":"b"}]);
    let (_, e) = evaluate(&d, b, items, |_| {
        Supplied::Output(RawOutput::Scores(
            [("a", 1.0), ("b", 2.0), ("c", 2.0)]
                .map(|(k, v)| (k.to_string(), v))
                .into(),
        ))
    });
    use SelectionOrigin::Model;
    assert_eq!(ids(&e), [("b", Model), ("c", Model)]);
}

/// 3.2.1 and 3.10.3: with `fallback: unsupported` and no ranking backend the
/// selection is the backfill, and a notice says so.
#[test]
fn an_unsupported_rank_step_is_backfilled_with_a_notice() {
    let (d, mut b) = edited(|v| v["steps"][1]["body"]["rank"]["fallback"] = json!("unsupported"));
    b.ranking = None;
    let (j, e) = evaluate(&d, b, json!([{"id":"b"},{"id":"a"}]), |_| {
        panic!("no request is made")
    });
    let reason = Unresolved::Unsupported {
        capability: "rank".into(),
    };
    assert_eq!(
        step(&e, "ranked").status,
        StepStatus::Unresolved(reason.clone())
    );
    let selection = step(&e, "chosen").selection.as_ref().unwrap();
    assert_eq!(selection.model, SelectionModel::Failed { reason });
    assert!(matches!(
        selection.backfill,
        SelectionBackfill::Used { taken: 2, .. }
    ));
    use SelectionOrigin::Backfill;
    assert_eq!(ids(&e), [("b", Backfill), ("a", Backfill)]);
    // The selection's own notice, not the one the plan carries for the rank.
    assert!(j.notices.iter().any(|n| {
        (n.kind, n.subject.as_str(), n.reason.as_str())
            == (NoticeKind::Fallback, "step:chosen", "unsupported")
    }));
}
