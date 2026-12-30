mod common;
use common::rank::*;
use rustev_contract::{
    Document,
    definition::StepBody,
    judgment::Unresolved,
    output::{RankingScores, RawOutput},
    ranking::*,
};
use rustev_core::{Evaluation, Supplied, compile};

#[test]
fn supplied_modes_and_backfill_pin_evidence() {
    for (name, mode) in [
        (
            "listwise",
            RankMode::Listwise {
                scores: RankScores::Optional,
            },
        ),
        ("pointwise", RankMode::Pointwise),
        (
            "round",
            RankMode::Pairwise {
                schedule: PairwiseSchedule::RoundRobin,
                max_comparisons: 64,
            },
        ),
        (
            "merge",
            RankMode::Pairwise {
                schedule: PairwiseSchedule::MergeSort,
                max_comparisons: 64,
            },
        ),
    ] {
        let (mut d, b) = fixture();
        let StepBody::Rank(r) = &mut d.steps[1].body else {
            panic!()
        };
        r.mode = mode;
        let c = compile(&d, &[b], &[]).unwrap();
        let snapshot = snapshot();
        let mut ev = Evaluation::start(&c, &snapshot, common::ts(common::NOW)).unwrap();
        let mut issued = 0;
        while !ev.pending().is_empty() {
            for request in ev.pending() {
                issued += 1;
                let projection: serde_json::Value =
                    serde_json::from_slice(&request.projection).unwrap();
                let raw = match name {
                    "listwise" => RawOutput::Ranking {
                        ids: vec!["b".into()],
                        scores: RankingScores::None,
                    },
                    "pointwise" => RawOutput::Scores(
                        [(projection["candidates"][0].as_str().unwrap().into(), 1.0)].into(),
                    ),
                    _ => RawOutput::Label("first".into()),
                };
                assert!(
                    ev.check_output(&request.step, &request.instance, &raw)
                        .unwrap()
                        .is_ok()
                );
                ev.supply(&request.step, &request.instance, Supplied::Output(raw))
                    .unwrap();
            }
            assert!(issued <= 64);
        }
        let (_, evidence) = ev.finish("ranking").unwrap();
        let selection = evidence
            .steps
            .iter()
            .find(|s| s.step == "chosen")
            .unwrap()
            .selection
            .as_ref()
            .unwrap();
        assert_eq!(selection.entries.len(), 3);
        if name == "listwise" {
            assert_eq!(selection.entries[0].id, "b");
            assert_eq!(
                selection.entries[1].origin,
                rustev_contract::ranking_result::SelectionOrigin::Backfill
            );
        }
        common::golden(
            &format!("ranking.{name}.evidence.json"),
            &evidence.record_canonical().unwrap(),
        );
    }
}

#[test]
fn failed_backend_backfills_but_missing_evidence_propagates() {
    let (d, b) = fixture();
    let c = compile(&d, &[b], &[]).unwrap();
    for missing in [false, true] {
        let mut snapshot = snapshot();
        if missing {
            snapshot.entries.clear();
        }
        let mut ev = Evaluation::start(&c, &snapshot, common::ts(common::NOW)).unwrap();
        for request in ev.pending() {
            ev.supply(
                &request.step,
                &request.instance,
                Supplied::Failed(Unresolved::DeadlineExceeded),
            )
            .unwrap();
        }
        let (judgment, evidence) = ev.finish("failed-rank").unwrap();
        let chosen = evidence.steps.iter().find(|s| s.step == "chosen").unwrap();
        if missing {
            assert!(matches!(
                chosen.status,
                rustev_contract::evidence::StepStatus::Unresolved(
                    Unresolved::MissingEvidence { .. }
                )
            ));
        } else {
            assert!(chosen.selection.as_ref().unwrap().entries.iter().all(|e| e.origin == rustev_contract::ranking_result::SelectionOrigin::Backfill));
            assert!(
                judgment
                    .notices
                    .iter()
                    .any(|n| n.kind == rustev_contract::judgment::NoticeKind::Fallback)
            );
        }
    }
}

#[test]
fn selection_is_a_mixed_derived_proposal_parameter() {
    let (mut d, b) = fixture();
    d.policy = serde_json::from_value(serde_json::json!({"on_unresolved":[{"target":"step:chosen","reasons":"any","action":{"escalate":{"reason":"missing"}}}],"rules":[{"id":"default","when":"always","then":{"propose":{"action":"recommend","params":[{"name":"chosen","value":{"ref":"step:chosen"}}]}}}],"adjustments":[]})).unwrap();
    let c = compile(&d, &[b], &[]).unwrap();
    let snapshot = snapshot();
    let mut ev = Evaluation::start(&c, &snapshot, common::ts(common::NOW)).unwrap();
    let request = ev.pending().remove(0);
    ev.supply(
        &request.step,
        &request.instance,
        Supplied::Output(RawOutput::Ranking {
            ids: vec!["c".into()],
            scores: RankingScores::None,
        }),
    )
    .unwrap();
    let (judgment, _) = ev.finish("selection-param").unwrap();
    assert_eq!(
        judgment.derivation,
        rustev_contract::judgment::Derivation::MixedDerived
    );
    let rustev_contract::judgment::Outcome::Propose { params, .. } = judgment.outcome else {
        panic!()
    };
    let rustev_contract::judgment::OutValue::Selection(selection) = &params["chosen"] else {
        panic!()
    };
    assert_eq!(selection.entries[0].id, "c");
    assert_eq!(
        selection.entries[0].derivation,
        rustev_contract::judgment::Derivation::ModelDerived
    );
    assert_eq!(
        selection.entries[1].derivation,
        rustev_contract::judgment::Derivation::ExactDerived
    );
}

#[test]
fn pointwise_pending_preserves_pool_order() {
    let (mut d, b) = fixture();
    let StepBody::Rank(r) = &mut d.steps[1].body else {
        panic!()
    };
    r.mode = RankMode::Pointwise;
    let c = compile(&d, &[b], &[]).unwrap();
    let mut snapshot = snapshot();
    snapshot.entries[0].value = serde_json::json!([{"id":"c"},{"id":"a"},{"id":"b"}]);
    let ev = Evaluation::start(&c, &snapshot, common::ts(common::NOW)).unwrap();
    assert_eq!(
        ev.pending()
            .iter()
            .map(|r| r.instance[0].as_str())
            .collect::<Vec<_>>(),
        ["cand/c", "cand/a", "cand/b"]
    );
}

#[test]
fn five_positions_and_stale_candidate_evidence() {
    use rustev_contract::{
        evidence::StepStatus, judgment::Derivation, ranking_result::SelectionOrigin,
    };
    let (mut d, b) = fixture();
    let StepBody::Select(s) = &mut d.steps[2].body else {
        panic!()
    };
    s.k = 5;
    d.inputs[0].freshness = serde_json::from_value(serde_json::json!({"max_age_ms":1})).unwrap();
    let c = compile(&d, &[b], &[]).unwrap();
    for (stale, failed) in [(false, false), (true, false), (false, true)] {
        let mut snap = snapshot();
        snap.entries[0].value = serde_json::json!([
            {"id":"a"},{"id":"b"},{"id":"c"},{"id":"d"},{"id":"e"}
        ]);
        let mut ev = Evaluation::start(
            &c,
            &snap,
            common::ts(common::NOW + if stale { 2 } else { 0 }),
        )
        .unwrap();
        for request in ev.pending() {
            ev.supply(
                &request.step,
                &request.instance,
                if failed {
                    Supplied::Failed(Unresolved::DeadlineExceeded)
                } else {
                    Supplied::Output(RawOutput::Ranking {
                        ids: vec!["c".into(), "a".into(), "e".into()],
                        scores: RankingScores::None,
                    })
                },
            )
            .unwrap();
        }
        let (judgment, evidence) = ev.finish("five").unwrap();
        let chosen = evidence.steps.iter().find(|s| s.step == "chosen").unwrap();
        if stale {
            assert!(matches!(
                chosen.status,
                StepStatus::Unresolved(Unresolved::StaleEvidence { .. })
            ));
            assert!(chosen.selection.is_none());
            continue;
        }
        if failed {
            assert!(matches!(
                chosen.status,
                StepStatus::Resolved {
                    derivation: Derivation::MixedDerived,
                    ..
                }
            ));
            let selection = chosen.selection.as_ref().unwrap();
            assert_eq!(selection.entries.len(), 5);
            for (i, entry) in selection.entries.iter().enumerate() {
                assert_eq!(entry.position, i as u64 + 1);
                assert_eq!(entry.source_position, i as u64 + 1);
                assert_eq!(entry.origin, SelectionOrigin::Backfill);
                assert_eq!(entry.derivation, Derivation::ExactDerived);
            }
            assert!(
                judgment
                    .notices
                    .iter()
                    .any(|n| n.kind == rustev_contract::judgment::NoticeKind::Fallback)
            );
            continue;
        }
        let ranked = evidence.steps.iter().find(|s| s.step == "ranked").unwrap();
        assert!(matches!(
            ranked.status,
            StepStatus::Resolved {
                derivation: Derivation::ModelDerived,
                ..
            }
        ));
        assert!(matches!(
            chosen.status,
            StepStatus::Resolved {
                derivation: Derivation::MixedDerived,
                ..
            }
        ));
        let selection = chosen.selection.as_ref().unwrap();
        assert_eq!(
            selection
                .entries
                .iter()
                .map(|e| e.id.as_str())
                .collect::<Vec<_>>(),
            ["c", "a", "e", "b", "d"]
        );
        for (i, entry) in selection.entries.iter().enumerate() {
            assert_eq!(entry.position, i as u64 + 1);
            assert_eq!(entry.source_position, [1, 2, 3, 2, 4][i]);
            assert_eq!(
                entry.origin,
                if i < 3 {
                    SelectionOrigin::Model
                } else {
                    SelectionOrigin::Backfill
                }
            );
            assert_eq!(
                entry.derivation,
                if i < 3 {
                    Derivation::ModelDerived
                } else {
                    Derivation::ExactDerived
                }
            );
            assert!(entry.lineage.inputs.contains(&"items".into()));
        }
    }
}

#[test]
fn permutations_change_with_seed_and_survive_backend_swap() {
    let (mut d, b) = fixture();
    let mut snap = snapshot();
    snap.entries[0].value = serde_json::json!([
        {"id":"a"},{"id":"b"},{"id":"c"},{"id":"d"},{"id":"e"}
    ]);
    let mut observed = vec![];
    for seed in ["a", "b"] {
        let StepBody::Rank(r) = &mut d.steps[1].body else {
            panic!()
        };
        r.bias = Bias::PermutationAverage {
            orders: 8,
            seed: seed.into(),
        };
        let mut bindings = vec![];
        for backend in ["first", "second"] {
            let mut descriptor = b.clone();
            descriptor.backend_id = backend.into();
            let c = compile(&d, &[descriptor], &[]).unwrap();
            let ev = Evaluation::start(&c, &snap, common::ts(common::NOW)).unwrap();
            let orders: Vec<_> = ev
                .pending()
                .iter()
                .map(|r| {
                    let v: serde_json::Value = serde_json::from_slice(&r.projection).unwrap();
                    (r.instance.clone(), v["candidates"].clone())
                })
                .collect();
            bindings.push((c.id, orders));
        }
        assert_ne!(bindings[0].0, bindings[1].0);
        assert_eq!(bindings[0].1, bindings[1].1);
        observed.push(bindings.remove(0));
    }
    assert_ne!(observed[0].0, observed[1].0);
    assert_ne!(observed[0].1, observed[1].1);
}

/// Spec 039, 3.5.3: an id the candidate step cut by `k`, or excluded, is
/// `outside_pool`; an id it never read is `unknown_id`.
#[test]
fn an_id_the_candidate_step_left_out_is_outside_the_pool() {
    use rustev_contract::ranking_result::DropReason;
    let (d, b) = fixture();
    let mut d = serde_json::to_value(&d).unwrap();
    d["inputs"][0]["type"]["list"]["item"]["record"]["fields"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({"name":"n","type":{"nullable":{"type":"integer"}}}));
    d["steps"].as_array_mut().unwrap().insert(
        1,
        serde_json::json!({"id":"short","body":{"exact":{"op":"top_k","version":1,"args":{
            "list":"input:items","id_field":"id","among":"step:pool",
            "key":{"ref":"item:n"},"direction":"ascending","k":2}}}}),
    );
    d["steps"][2]["body"]["rank"]["candidates"] = serde_json::json!("step:short");
    let c = compile(&serde_json::from_value(d).unwrap(), &[b], &[]).unwrap();
    let mut snap = snapshot();
    snap.entries[0].value = serde_json::json!([
        {"id":"a","n":1},{"id":"b","n":2},{"id":"cut","n":3},{"id":"unkeyed"}
    ]);
    let mut ev = Evaluation::start(&c, &snap, common::ts(common::NOW)).unwrap();
    let r = ev.pending().remove(0);
    let ids = ["cut", "b", "unkeyed", "other", "a"]
        .map(String::from)
        .to_vec();
    let scores = RankingScores::None;
    ev.supply(
        &r.step,
        &r.instance,
        Supplied::Output(RawOutput::Ranking { ids, scores }),
    )
    .unwrap();
    let (_, evidence) = ev.finish("left-out").unwrap();
    let step = evidence.steps.iter().find(|s| s.step == "ranked").unwrap();
    let ranking = step.ranking.as_ref().unwrap().ranking.as_ref().unwrap();
    let dropped: Vec<_> = ranking
        .dropped
        .iter()
        .map(|d| (d.id.as_str(), &d.reason))
        .collect();
    assert_eq!(
        dropped,
        [
            ("cut", &DropReason::OutsidePool),
            ("unkeyed", &DropReason::OutsidePool),
            ("other", &DropReason::UnknownId),
        ]
    );
    let kept: Vec<&str> = ranking
        .entries
        .iter()
        .map(|e| e.candidate.as_str())
        .collect();
    assert_eq!(kept, ["b", "a"]);
}

/// Spec 032, 3.2.2: a ranking and a selection from it have the classes of all
/// the model read and `model-derived`; an exact ordering alone adds no class.
#[test]
fn a_selection_keeps_the_classes_it_was_read_from() {
    use rustev_contract::definition::ProvenanceClass;
    let decide = |reference: &str, classes: &[&str], failed: bool| {
        let (d, b) = fixture();
        let mut raw = serde_json::to_value(d).unwrap();
        raw["inputs"][0]["provenance"] = serde_json::json!(["user-supplied"]);
        raw["policy"] = serde_json::json!({"adjustments":[],
            "on_unresolved":[{"target":reference,"reasons":"any",
                "action":{"escalate":{"reason":"unresolved"}}}],
            "rules":[
                {"id":"within","when":{"provenance_within":{"ref":reference,"classes":classes}},
                 "then":{"escalate":{"reason":"within"}}},
                {"id":"otherwise","when":"always","then":{"escalate":{"reason":"otherwise"}}}]});
        let c = compile(&serde_json::from_value(raw).unwrap(), &[b], &[]).unwrap();
        let mut s = snapshot();
        s.entries[0].provenance = ProvenanceClass::UserSupplied;
        let mut ev = Evaluation::start(&c, &s, common::ts(common::NOW)).unwrap();
        for r in ev.pending() {
            let supplied = if failed {
                Supplied::Failed(Unresolved::DeadlineExceeded)
            } else {
                Supplied::Output(RawOutput::Ranking {
                    ids: vec!["b".into()],
                    scores: RankingScores::None,
                })
            };
            ev.supply(&r.step, &r.instance, supplied).unwrap();
        }
        match ev.finish("provenance").unwrap().0.outcome {
            rustev_contract::judgment::Outcome::Escalate { reason } => reason,
            other => panic!("{other:?}"),
        }
    };
    let mut both = ["user-supplied", "model-derived"];
    both.sort_by_key(|c| serde_json::from_value::<ProvenanceClass>(serde_json::json!(c)).unwrap());
    assert_eq!(decide("step:chosen", &both, false), "within");
    for other in ["user-supplied", "model-derived", "system-of-record"] {
        assert_eq!(decide("step:chosen", &[other], false), "otherwise");
    }
    assert_eq!(decide("step:chosen", &["user-supplied"], true), "within");
}
