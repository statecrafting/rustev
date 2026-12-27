//! Spec 029, 3.1.3, 3.6.2, 3.7, 3.8.2, 3.9.2 and 3.11.1: what makes a set of
//! runs one repeat set, how a slice and a held-out split are counted, and
//! which sets are compared. Hand-authored SYNTHETIC measures.
#[path = "selection_support/mod.rs"]
mod support;
use rustev_contract::eval_report::Split;
use rustev_contract::scope::Handle;
use rustev_contract::{Document, Identified};
use rustev_eval::baseline::{Reproducibility, record, reproducibility};
use rustev_eval::comparison::*;
use rustev_eval::repeat::{
    CohortStatus, HeldOut, HeldOutInput, RepeatReport, Run, Source, SplitRole, repeat,
    repeat_held_out, split_role,
};
use rustev_eval::repeat_config::RepeatConfig;
use serde_json::json;
use support::*;

/// 3.1.3: each member a set's runs must share, changed alone in run 1.
#[test]
fn runs_of_a_set_share_plan_configuration_and_metrics() {
    let base = Fixture::new();
    let mut plan = base.clone();
    plan.b.report.plan = serde_json::from_value(json!(digest(77))).unwrap();
    let mut evaluator = base.clone();
    evaluator.b.config.label_interpretation = "another".into();
    let mut metrics = base.clone();
    metrics.b.report.metrics.swap(0, 1);
    for (name, mut other, admitted) in [
        ("same", base.clone(), true),
        ("plan", plan, false),
        ("evaluator configuration", evaluator, false),
        ("metric order", metrics, false),
    ] {
        Fixture::bind(&mut other.b, &mut other.bc);
        let runs = [
            Run {
                evaluated: &base.b,
                cases: &base.bc,
            },
            Run {
                evaluated: &other.b,
                cases: &other.bc,
            },
        ];
        let mut inputs = base.inputs(&runs);
        inputs.source = Source::Captured;
        match repeat(&inputs) {
            Ok(_) => assert!(admitted, "{name}"),
            Err(e) => {
                assert!(!admitted, "{name}: {e}");
                assert_eq!(e.code(), "mixed-runs", "{name}: {e}");
            }
        }
    }
}

/// 3.7.1 and 3.7.4: fixed roles; only a held-out set enters the ledger.
#[test]
fn split_roles_are_fixed_and_only_a_held_out_set_is_counted() {
    for (split, role) in [
        (Split::Training, SplitRole::Train),
        (Split::ModelSelection, SplitRole::Validation),
        (Split::Calibration, SplitRole::Validation),
        (Split::FinalTest, SplitRole::HeldOut),
    ] {
        assert_eq!(split_role(split), role);
    }
    let held = HeldOutInput {
        lineage: Handle::new("lineage").unwrap(),
        ledger: None,
        recorded_at_ms: 1,
    };
    let mut f = Fixture::new();
    let e = repeat_held_out(&f.inputs(&f.runs(false)), &held).unwrap_err();
    assert_eq!(e.code(), "not-held-out");
    f.held_out();
    let (report, ledger) = repeat_held_out(&f.inputs(&f.runs(false)), &held).unwrap();
    assert_eq!(ledger.entries.len(), 1);
    let Some(HeldOut::Counted(r)) = report.held_out else {
        panic!("{:?}", report.held_out)
    };
    assert_eq!((r.count, r.plan_count, r.dataset_count), (1, 1, 1));
}

/// 3.6.2: a slice's minimum counts the cases every run could compare.
#[test]
fn a_slice_minimum_counts_comparable_cases() {
    for (incomparable, stable, status) in [
        (false, 2, CohortStatus::Reported),
        (true, 1, CohortStatus::BelowMinimum),
    ] {
        let mut f = Fixture::new();
        let mut config = serde_json::to_value(&f.config).unwrap();
        config["slices"] = json!([{"name":"slice","min_cases":2}]);
        f.config = RepeatConfig::parse(config.to_string().as_bytes()).unwrap();
        for c in &mut f.manifest.cases {
            c.subgroups = vec!["slice".into()];
        }
        f.b.report.dataset.id = f.manifest.id().unwrap();
        f.b.detail.dataset = f.b.report.dataset.id.clone();
        f.second_outcome(false, incomparable);
        let r = repeat(&f.inputs(&f.runs(false))).unwrap();
        let slice = r.cohorts.iter().find(|c| c.name == "slice").unwrap();
        assert_eq!((slice.cases, slice.stable_cases), (2, stable));
        assert_eq!(slice.status, status);
    }
}

/// 3.8.2: a recorded count includes its own entry and never exceeds the
/// dataset's.
#[test]
fn a_baseline_refuses_impossible_held_out_counts() {
    let mut f = Fixture::new();
    f.held_out();
    let runs = f.runs(false);
    let inputs = f.inputs(&runs);
    let held = HeldOutInput {
        lineage: Handle::new("lineage").unwrap(),
        ledger: None,
        recorded_at_ms: 1,
    };
    let (report, _) = repeat_held_out(&inputs, &held).unwrap();
    for (count, plan, dataset, admitted) in [
        (1, 1, 1, true),
        (2, 3, 3, true),
        (0, 1, 1, false),
        (1, 0, 1, false),
        (3, 1, 2, false),
        (1, 3, 2, false),
    ] {
        let mut report = report.clone();
        let Some(HeldOut::Counted(r)) = &mut report.held_out else {
            panic!()
        };
        (r.count, r.plan_count, r.dataset_count) = (count, plan, dataset);
        assert_eq!(
            record("base", &inputs, &report, 0).is_ok(),
            admitted,
            "{count} {plan} {dataset}"
        );
    }
}

/// 3.9.2: a set of another plan, dataset, split or evaluator configuration is
/// unknown, however close its figures are.
#[test]
fn a_set_of_another_configuration_is_never_reproducible() {
    let f = Fixture::new();
    let (base, b, _) = f.reports();
    assert_eq!(
        reproducibility(&base, &b, &f.config),
        Reproducibility::Reproducible
    );
    for (field, value) in [
        ("plan", json!(digest(99))),
        ("dataset", json!(digest(99))),
        ("evaluator_config", json!(digest(99))),
        ("repeat_config", json!(digest(99))),
        ("split", json!("final_test")),
    ] {
        let mut v = serde_json::to_value(&b).unwrap();
        v[field] = value;
        let other: RepeatReport = serde_json::from_value(v).unwrap();
        assert!(
            matches!(
                reproducibility(&base, &other, &f.config),
                Reproducibility::Unknown { .. }
            ),
            "{field}"
        );
    }
}

/// 3.11.1: a row compares a candidate evaluation from the same source with
/// the same number of runs.
#[test]
fn a_candidate_row_needs_a_candidate_of_the_same_source_and_size() {
    let f = Fixture::new();
    let mut captured = f.clone();
    captured.source = Source::Captured;
    let runs = |candidate: bool, n: usize| -> Vec<Run<'_>> {
        std::iter::repeat_n(f.runs(candidate)[0], n).collect()
    };
    for (name, fixture, candidate, n, reason) in [
        ("same", &f, true, 1, None),
        ("baseline", &f, false, 1, Some("not a candidate evaluation")),
        ("source", &captured, true, 1, Some("sources or run counts")),
        ("size", &f, true, 2, Some("sources or run counts")),
    ] {
        let (base, b, _) = f.reports();
        let (br, cr) = (runs(false, 1), runs(candidate, n));
        let report = repeat(&fixture.inputs(&cr)).unwrap();
        let doc = compare_candidates(
            &base,
            &RepeatEvidence {
                report: &b,
                inputs: f.inputs(&br),
            },
            &[NamedCandidate {
                name: "candidate",
                evidence: RepeatEvidence {
                    report: &report,
                    inputs: fixture.inputs(&cr),
                },
            }],
        )
        .unwrap();
        match (&doc.rows[1].result, reason) {
            (ComparisonResult::Measured { .. }, None) => {}
            (ComparisonResult::Unknown { reason: got }, Some(want)) => {
                assert!(got.contains(want), "{name}: {got}")
            }
            (got, _) => panic!("{name}: {got:?}"),
        }
    }
}
