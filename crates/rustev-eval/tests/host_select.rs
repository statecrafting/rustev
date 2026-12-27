//! Spec 061, 3.6 to 3.8: host baselines, the reproducibility check and
//! selection over host sets, and provenance separation.

mod host_support;

use host_support::{HostRunDocs, RunSpec, config, repeat_config, set_docs};
use rustev_contract::Document;
use rustev_contract::eval_report::Split;
use rustev_contract::scope::Handle;
use rustev_eval::baseline::Reproducibility;
use rustev_eval::config::EvaluatorConfig;
use rustev_eval::dataset::Label;
use rustev_eval::host_repeat::{HostSet, HostSetInputs};
use rustev_eval::host_run::HostRunInputs;
use rustev_eval::host_select::{
    HOST_BASELINE, HostBaseline, HostSelection, HostSetEvidence, NamedHostCandidate, Provenance,
    evaluate_selection, one_provenance, provenance, record, reproducibility, verify_baseline,
};
use rustev_eval::repeat::{BandDoc, FigureDoc};
use rustev_eval::repeat_config::RepeatConfig;
use rustev_eval::selection::{ClauseOutcome, SelectionGate, Verdict};
use serde_json::{Value, json};

/// One host set: its run documents and its import.
struct Set {
    docs: Vec<HostRunDocs>,
    set: HostSet,
    runs: usize,
}

impl Set {
    fn new(c: &EvaluatorConfig, rc: &RepeatConfig, specs: &[RunSpec]) -> Set {
        let docs = set_docs(c, specs);
        let set = host_support::import(c, rc, &docs).unwrap();
        Set {
            runs: docs.len(),
            docs,
            set,
        }
    }

    fn inputs(&self) -> Vec<HostRunInputs<'_>> {
        self.docs.iter().map(HostRunDocs::inputs).collect()
    }
}

fn evidence<'a>(
    s: &'a Set,
    runs: &'a [HostRunInputs<'a>],
    c: &'a EvaluatorConfig,
    rc: &'a RepeatConfig,
) -> HostSetEvidence<'a> {
    assert_eq!(runs.len(), s.runs);
    HostSetEvidence {
        report: &s.set.report,
        cases: &s.set.cases,
        inputs: HostSetInputs {
            config: rc,
            evaluator: c,
            runs,
        },
    }
}

/// The baseline flow: three runs, no unknown latency.
fn base_specs() -> Vec<RunSpec> {
    (0..3).map(RunSpec::new).collect()
}

/// A candidate flow version: three runs with `edit` applied.
fn candidate(edit: impl Fn(&mut RunSpec)) -> Vec<RunSpec> {
    (0..3)
        .map(|r| {
            let mut s = RunSpec::new(r);
            s.flow_version = "v2".into();
            edit(&mut s);
            s
        })
        .collect()
}

/// The consumer's gate of 3.7.6.
fn gate_json() -> Value {
    json!({
        "schema": "rustev.selection-gate/1", "gate": "host-flow", "per": "variant",
        "metrics": {
            "rubric/brevity": "higher_is_better",
            "rubric/tone_index": "higher_is_better",
            "host/latency_ms/p0.5": "lower_is_better",
            "host/latency_ms/p0.95": "lower_is_better",
            "host/cost_per_1000": "lower_is_better"
        },
        "min_comparable_coverage": "0.8", "min_labeled_coverage": "0.4",
        "require": [
            {"all_slices": {"metric": "rubric/brevity", "not_worse_than": "baseline", "within": "noise"}}
        ],
        "and_any": [
            {"metric": "host/latency_ms/p0.5", "better_than": "baseline"},
            {"metric": "host/latency_ms/p0.95", "better_than": "baseline"},
            {"metric": "host/cost_per_1000", "better_than": "baseline"}
        ],
        "rank_by": ["host/cost_per_1000"]
    })
}

fn gate(v: &Value) -> SelectionGate {
    SelectionGate::parse(&serde_json::to_vec(v).unwrap()).unwrap()
}

/// Select over named candidate sets against the baseline set.
fn select(g: &SelectionGate, base: &Set, cands: &[(&str, &Set)]) -> HostSelection {
    let c = config();
    let rc = repeat_config();
    let base_runs = base.inputs();
    let b = evidence(base, &base_runs, &c, &rc);
    let baseline = record("base", &b, 0).unwrap();
    let runs: Vec<Vec<HostRunInputs<'_>>> = cands.iter().map(|(_, s)| s.inputs()).collect();
    let named: Vec<NamedHostCandidate<'_>> = cands
        .iter()
        .zip(&runs)
        .map(|((n, s), r)| NamedHostCandidate {
            name: n,
            evidence: evidence(s, r, &c, &rc),
        })
        .collect();
    evaluate_selection(g, &baseline, &b, &named).unwrap()
}

fn verdict<'a>(sel: &'a HostSelection, name: &str) -> &'a Verdict {
    &sel.candidates
        .iter()
        .find(|c| c.name == name)
        .unwrap()
        .verdict
}

fn unknown_reason(sel: &HostSelection, name: &str) -> String {
    let c = sel.candidates.iter().find(|c| c.name == name).unwrap();
    let Verdict::Unknown { clause } = &c.verdict else {
        panic!("{name}: {:?}", c.verdict)
    };
    let r = c.clauses.iter().find(|r| &r.clause == clause).unwrap();
    match &r.result {
        ClauseOutcome::Unknown { reason } => reason.clone(),
        other => format!("{other:?}"),
    }
}

#[test]
fn provenance_is_told_apart_by_schema() {
    assert_eq!(provenance(HOST_BASELINE), Some(Provenance::Host));
    assert_eq!(provenance("rustev.baseline/1"), Some(Provenance::Rustev));
    assert_eq!(
        provenance("rustev.repeat-report/1"),
        Some(Provenance::Rustev)
    );
    assert_eq!(provenance("rustev.dataset/1"), None);
    for mixed in [
        &[HOST_BASELINE, "rustev.repeat-report/1"][..],
        &["rustev.baseline/1", "rustev.host-repeat-report/1"],
        &["rustev.host-repeat-report/1", "rustev.repeat-report/1"],
    ] {
        assert_eq!(one_provenance(mixed).unwrap_err().code, "mixed-provenance");
    }
    assert_eq!(
        one_provenance(&[HOST_BASELINE, "rustev.host-repeat-report/1"]).unwrap(),
        Some(Provenance::Host)
    );
    // A Rustev baseline is not a host baseline, by schema.
    let rustev = json!({"schema": "rustev.baseline/1"});
    assert!(HostBaseline::parse(&serde_json::to_vec(&rustev).unwrap()).is_err());
}

#[test]
fn a_host_baseline_binds_its_set() {
    let c = config();
    let rc = repeat_config();
    let base = Set::new(&c, &rc, &base_specs());
    let runs = base.inputs();
    let e = evidence(&base, &runs, &c, &rc);
    let b = record("base", &e, 1_700_000_000_000).unwrap();
    let text = String::from_utf8(b.record_canonical().unwrap()).unwrap();
    assert!(text.contains("\"assertion\":\"host\"") && text.contains("\"source\":\"host\""));
    assert_eq!(HostBaseline::parse(text.as_bytes()).unwrap(), b);
    assert_eq!(b.n, 3);
    assert_eq!(
        b.host_repeat_report,
        base.set.report.record_digest().unwrap()
    );
    verify_baseline(&b, &e).unwrap();
    let mut tampered = b.clone();
    tampered.cohorts[0].metrics[0].pooled = FigureDoc::Value(0.25);
    assert_eq!(verify_baseline(&tampered, &e).unwrap_err().code, "baseline");
    assert_eq!(record("bad name", &e, 0).unwrap_err().code, "baseline");
    let mut cases = base.set.cases.clone();
    cases[0].cases.pop();
    let changed = HostSetEvidence {
        cases: &cases,
        ..evidence(&base, &runs, &c, &rc)
    };
    assert_eq!(record("base", &changed, 0).unwrap_err().code, "reconcile");
}

#[test]
fn reproducibility_at_and_beyond_the_band() {
    let c = config();
    let rc = repeat_config();
    let base = Set::new(&c, &rc, &base_specs());
    let runs = base.inputs();
    let mut b = record("base", &evidence(&base, &runs, &c, &rc), 0).unwrap();
    assert_eq!(
        reproducibility(&b, &base.set.report, &rc),
        Reproducibility::Reproducible
    );
    // Another run set of the same flow, shifted: exactly at the band is
    // reproducible, one ulp beyond is not (exit 13 in the CLI).
    let other = Set::new(
        &c,
        &rc,
        &(0..3)
            .map(|r| RunSpec {
                score_shift: 0.05 * r as f64 + 0.02,
                ..RunSpec::new(r)
            })
            .collect::<Vec<_>>(),
    );
    let pooled = |r: &rustev_eval::host_repeat::HostRepeatReport, cohort: usize| match &r.cohorts
        [cohort]
        .metrics
        .iter()
        .find(|m| m.name == "rubric/brevity")
        .unwrap()
        .pooled
    {
        FigureDoc::Value(v) => *v,
        other => panic!("{other:?}"),
    };
    assert!(b.cohorts.len() >= 3, "{}", b.cohorts.len());
    for (cohort, row) in b.cohorts.iter_mut().enumerate().take(3) {
        let delta = (pooled(&other.set.report, cohort) - pooled(&base.set.report, cohort)).abs();
        let m = row
            .metrics
            .iter_mut()
            .find(|m| m.name == "rubric/brevity")
            .unwrap();
        m.band = BandDoc::Value {
            value: delta,
            basis: rustev_eval::repeat::BasisDoc::KSd,
        };
    }
    // The latency stability metric is unchanged between the two sets.
    assert_eq!(
        reproducibility(&b, &other.set.report, &rc),
        Reproducibility::Reproducible
    );
    let m = b.cohorts[1]
        .metrics
        .iter_mut()
        .find(|m| m.name == "rubric/brevity")
        .unwrap();
    let BandDoc::Value { value, .. } = &mut m.band else {
        unreachable!()
    };
    *value = f64::from_bits(value.to_bits() - 1);
    assert!(matches!(
        reproducibility(&b, &other.set.report, &rc),
        Reproducibility::NotReproducible { exceedances } if exceedances.len() == 1 && exceedances[0].cohort == "north"
    ));
    // Another flow version is not the same configuration.
    let v2 = Set::new(&c, &rc, &candidate(|_| {}));
    let b = record("base", &evidence(&base, &runs, &c, &rc), 0).unwrap();
    assert!(matches!(
        reproducibility(&b, &v2.set.report, &rc),
        Reproducibility::Unknown { .. }
    ));
    // Nor is one that differs in any other member of 3.7.2.
    let digest =
        |ch: char| rustev_contract::ids::ContentDigest::parse(&host_support::digest(ch)).unwrap();
    type Edit<'a> = &'a dyn Fn(&mut rustev_eval::host_repeat::HostRepeatReport);
    let edits: [(&str, Edit<'_>); 7] = [
        ("system", &|r| r.host.system = Handle::new("other").unwrap()),
        ("flow", &|r| r.host.flow = Handle::new("other").unwrap()),
        ("dataset id", &|r| {
            r.dataset.id = Handle::new("other").unwrap();
        }),
        ("dataset digest", &|r| r.dataset.digest = digest('1')),
        ("split", &|r| r.split = Split::Training),
        ("evaluator configuration", &|r| {
            r.evaluator_config =
                rustev_contract::ids::EvaluatorConfigId::parse(&host_support::digest('1')).unwrap();
        }),
        ("repeat configuration", &|r| r.repeat_config = digest('1')),
    ];
    for (member, edit) in edits {
        let mut r = base.set.report.clone();
        edit(&mut r);
        assert!(
            matches!(
                reproducibility(&b, &r, &rc),
                Reproducibility::Unknown { .. }
            ),
            "{member}"
        );
    }
}

/// A set built from edited run documents.
fn edited(c: &EvaluatorConfig, rc: &RepeatConfig, edit: impl Fn(&mut HostRunDocs)) -> Set {
    let mut docs = set_docs(c, &candidate(|s| s.latency_base = 500));
    docs.iter_mut().for_each(edit);
    Set {
        set: host_support::import(c, rc, &docs).unwrap(),
        runs: docs.len(),
        docs,
    }
}

#[test]
fn candidates_must_agree_with_the_baseline_on_every_member() {
    let (c, rc) = (config(), repeat_config());
    let mut v = host_support::config_json();
    v["label_interpretation"] = json!("SYNTHETIC other");
    let c2 = EvaluatorConfig::parse(&serde_json::to_vec(&v).unwrap()).unwrap();
    let mut v = host_support::repeat_config_json();
    v["bootstrap"]["seed"] = json!("62");
    let rc2 = RepeatConfig::parse(&serde_json::to_vec(&v).unwrap()).unwrap();
    let digest = rustev_contract::ids::ContentDigest::parse(&host_support::digest('1')).unwrap();
    let base = Set::new(&c, &rc, &base_specs());
    let runs = base.inputs();
    let b = evidence(&base, &runs, &c, &rc);
    let baseline = record("base", &b, 0).unwrap();
    let training = Set::new(
        &c,
        &rc,
        &candidate(|s| {
            s.latency_base = 500;
            s.split = Split::Training;
        }),
    );
    let rows: [(&str, Set, &EvaluatorConfig, &RepeatConfig, Option<&str>); 8] = [
        (
            "flow",
            edited(&c, &rc, |d| {
                d.record.host.flow = Handle::new("other").unwrap()
            }),
            &c,
            &rc,
            None,
        ),
        (
            "system",
            edited(&c, &rc, |d| {
                d.record.host.system = Handle::new("other").unwrap()
            }),
            &c,
            &rc,
            Some("host system mismatch"),
        ),
        (
            "dataset-id",
            edited(&c, &rc, |d| {
                d.record.dataset.id = Handle::new("other").unwrap()
            }),
            &c,
            &rc,
            Some("dataset or split mismatch"),
        ),
        (
            "dataset-digest",
            edited(&c, &rc, |d| d.record.dataset.digest = digest.clone()),
            &c,
            &rc,
            Some("dataset or split mismatch"),
        ),
        (
            "split",
            training,
            &c,
            &rc,
            Some("dataset or split mismatch"),
        ),
        (
            "evaluator",
            edited(&c2, &rc, |_| {}),
            &c2,
            &rc,
            Some("evaluator configuration mismatch"),
        ),
        (
            "repeat",
            edited(&c, &rc2, |_| {}),
            &c,
            &rc2,
            Some("repeat configuration mismatch"),
        ),
        (
            "cases",
            edited(&c, &rc, |d| d.record.cases.swap(4, 5)),
            &c,
            &rc,
            Some("case lists or order differ"),
        ),
    ];
    for (name, set, c, rc, reason) in &rows {
        let runs = set.inputs();
        let named = [NamedHostCandidate {
            name,
            evidence: evidence(set, &runs, c, rc),
        }];
        let sel = evaluate_selection(&gate(&gate_json()), &baseline, &b, &named).unwrap();
        match reason {
            None => assert_eq!(*verdict(&sel, name), Verdict::Qualifies, "{sel:?}"),
            Some(r) => assert_eq!(unknown_reason(&sel, name), *r, "{name}"),
        }
    }
}

#[test]
fn coverage_minimums_hold_on_both_sides_at_equality() {
    let (c, rc) = (config(), repeat_config());
    // Every case set scores c1 to c3 of six, except the narrower one.
    let full = Set::new(&c, &rc, &base_specs());
    let faster = Set::new(&c, &rc, &candidate(|s| s.latency_base = 500));
    let narrower = Set::new(
        &c,
        &rc,
        &base_specs()
            .into_iter()
            .map(|s| RunSpec {
                extra_failed: vec!["c3"],
                ..s
            })
            .collect::<Vec<_>>(),
    );
    let failing = |base: &Set, comparable: &str, labeled: &str| -> Vec<String> {
        let mut v = gate_json();
        v["min_comparable_coverage"] = json!(comparable);
        v["min_labeled_coverage"] = json!(labeled);
        let sel = select(&gate(&v), base, &[("faster", &faster)]);
        sel.candidates[0]
            .clauses
            .iter()
            .filter(|r| {
                r.clause.contains("coverage") && matches!(r.result, ClauseOutcome::Fail { .. })
            })
            .map(|r| r.clause.clone())
            .collect()
    };
    let runs = |side: &str, kind: &str| -> Vec<String> {
        (0..3)
            .map(|r| format!("{side}.runs[{r}].{kind}_coverage"))
            .collect()
    };
    assert_eq!(failing(&full, "0.8", "0.5"), Vec::<String>::new());
    assert_eq!(
        failing(&full, "0.8", "0.500000001"),
        [runs("baseline", "labeled"), runs("candidate", "labeled")].concat()
    );
    // The baseline alone misses a minimum its candidate meets.
    assert_eq!(
        failing(&narrower, "0.5", "0.5"),
        runs("baseline", "labeled")
    );
    assert_eq!(
        failing(&narrower, "0.8", "0.3"),
        runs("baseline", "comparable")
    );
}

#[test]
fn selection_qualifies_on_latency_and_on_cost() {
    let c = config();
    let rc = repeat_config();
    let base = Set::new(&c, &rc, &base_specs());
    let faster = Set::new(&c, &rc, &candidate(|s| s.latency_base = 500));
    let cheaper = Set::new(&c, &rc, &candidate(|s| s.cost_shift -= 2_400_000));
    let g = gate(&gate_json());
    let sel = select(&g, &base, &[("faster", &faster), ("cheaper", &cheaper)]);
    assert_eq!(*verdict(&sel, "faster"), Verdict::Qualifies);
    assert_eq!(*verdict(&sel, "cheaper"), Verdict::Qualifies);
    assert_eq!(sel.exit_code(), 0);
    // Ranked by cost, lower first.
    assert_eq!(sel.ranked, ["cheaper", "faster"]);
    let text = String::from_utf8(sel.record_canonical().unwrap()).unwrap();
    assert!(text.contains("\"assertion\":\"host\"") && text.contains("\"flow_version\":\"v2\""));
    assert_eq!(HostSelection::parse(text.as_bytes()).unwrap(), sel);
    // The faster candidate wins on latency, not cost.
    let f = sel.candidates.iter().find(|c| c.name == "faster").unwrap();
    let r = |n: &str| &f.clauses.iter().find(|c| c.clause == n).unwrap().result;
    assert!(matches!(r("and_any[0]"), ClauseOutcome::Pass { .. }));
    assert!(matches!(r("and_any[2]"), ClauseOutcome::Fail { .. }));
}

#[test]
fn selection_rejects_on_a_slice_and_on_coverage() {
    let c = config();
    let rc = repeat_config();
    let base = Set::new(&c, &rc, &base_specs());
    let worse = Set::new(
        &c,
        &rc,
        &candidate(|s| {
            s.latency_base = 500;
            s.score_shift -= 0.15;
        }),
    );
    // Fails one more case than the baseline: measured, never unknown.
    let failing = Set::new(
        &c,
        &rc,
        &candidate(|s| {
            s.latency_base = 500;
            s.extra_failed = vec!["c4"];
        }),
    );
    let g = gate(&gate_json());
    let sel = select(&g, &base, &[("worse", &worse), ("failing", &failing)]);
    assert_eq!(
        *verdict(&sel, "worse"),
        Verdict::Rejected {
            clause: "require[0]".into()
        }
    );
    let w = sel.candidates.iter().find(|c| c.name == "worse").unwrap();
    let slices = &w
        .clauses
        .iter()
        .find(|c| c.clause == "require[0]")
        .unwrap()
        .slices;
    assert!(
        slices
            .iter()
            .any(|s| matches!(s.result, ClauseOutcome::Fail { .. }))
    );
    assert_eq!(
        *verdict(&sel, "failing"),
        Verdict::Rejected {
            clause: "candidate.runs[0].comparable_coverage".into()
        }
    );
    assert_eq!(sel.exit_code(), 11);
}

#[test]
fn selection_unknowns() {
    let c = config();
    let rc = repeat_config();
    let base = Set::new(&c, &rc, &base_specs());
    let g = gate(&gate_json());
    // N = 1 under k_sd: the candidate's band is unknown, so `within: noise`
    // is unknown.
    let single = Set::new(&c, &rc, &candidate(|s| s.latency_base = 500)[..1]);
    // An unknown latency in one run: no `and_any` clause passes.
    let blind = Set::new(
        &c,
        &rc,
        &candidate(|s| {
            if s.run == "run-1" {
                s.unknown_latency = Some("c2");
            }
        }),
    );
    // Another cost unit.
    let euro = Set::new(
        &c,
        &rc,
        &candidate(|s| {
            s.latency_base = 500;
            s.cost_unit = Some("eur".into());
        }),
    );
    let sel = select(
        &g,
        &base,
        &[("single", &single), ("blind", &blind), ("euro", &euro)],
    );
    assert!(unknown_reason(&sel, "single").contains("band"), "{sel:?}");
    assert!(
        matches!(verdict(&sel, "blind"), Verdict::Unknown { clause } if clause.starts_with("and_any["))
    );
    assert_eq!(unknown_reason(&sel, "euro"), "cost unit mismatch");
    assert_eq!(sel.exit_code(), 12);

    // An opaque scorer's metric.
    let mut v = gate_json();
    v["require"] = json!([{"metric": "rubric/tone_index", "not_worse_than": "baseline", "within": {"absolute": "1"}}]);
    let faster = Set::new(&c, &rc, &candidate(|s| s.latency_base = 500));
    let sel = select(&gate(&v), &base, &[("faster", &faster)]);
    assert!(unknown_reason(&sel, "faster").contains("opaque scorer"));
    assert_eq!(sel.exit_code(), 12);
}

#[test]
fn another_cost_unit_is_another_configuration() {
    let (c, rc) = (config(), repeat_config());
    let base = Set::new(&c, &rc, &base_specs());
    let runs = base.inputs();
    let b = record("base", &evidence(&base, &runs, &c, &rc), 0).unwrap();
    for unit in [Some("eur"), None] {
        let mut specs = base_specs();
        for s in &mut specs {
            s.cost_unit = unit.map(Into::into);
        }
        let other = Set::new(&c, &rc, &specs);
        let Reproducibility::Unknown { reasons } = reproducibility(&b, &other.set.report, &rc)
        else {
            panic!("{unit:?}")
        };
        assert_eq!(
            reasons,
            ["the host set's cost unit is not the baseline's"],
            "{unit:?}"
        );
    }
}

/// A set of runs, each edited by its index.
fn edited_runs(specs: &[RunSpec], edit: impl Fn(usize, &mut HostRunDocs)) -> Set {
    let (c, rc) = (config(), repeat_config());
    let mut docs = set_docs(&c, specs);
    for (i, d) in docs.iter_mut().enumerate() {
        edit(i, d);
        rebind(d);
    }
    Set {
        set: host_support::import(&c, &rc, &docs).unwrap(),
        runs: docs.len(),
        docs,
    }
}

/// Puts a case in these subgroups, in the record and in its view.
fn regroup(d: &mut HostRunDocs, case: &str, groups: &[&str]) {
    let groups: Vec<String> = groups.iter().map(|g| g.to_string()).collect();
    for c in d.record.cases.iter_mut().filter(|c| c.case == case) {
        c.subgroups = groups.clone();
    }
    for v in d.views.cases.iter_mut().filter(|v| v.case == case) {
        v.case_view.subgroups = groups.clone();
    }
}

/// Points the record and the scores at the edited views.
fn rebind(d: &mut HostRunDocs) {
    let views = d.views.record_digest().unwrap();
    for s in &mut d.scores {
        s.views = views.clone();
    }
    d.record.views = views;
    d.record.scores = d
        .scores
        .iter()
        .map(|s| s.record_digest().unwrap())
        .collect();
}

#[test]
fn a_candidate_with_other_subgroups_or_labels_is_unknown() {
    let faster = candidate(|s| s.latency_base = 500);
    let base = Set::new(&config(), &repeat_config(), &base_specs());
    let judge = |cand: &Set| select(&gate(&gate_json()), &base, &[("cand", cand)]);
    // Another slice, for an answered case and for one with no view.
    for case in ["c1", "c6"] {
        let sel = judge(&edited_runs(&faster, |_, d| {
            regroup(d, case, &["elsewhere"])
        }));
        assert_eq!(
            unknown_reason(&sel, "cand"),
            format!("subgroups differ for case {case:?}")
        );
        assert_eq!(sel.exit_code(), 12);
    }
    // Another label, in every run or in the last only.
    for first in [0, 2] {
        let sel = judge(&edited_runs(&faster, |i, d| {
            if i >= first {
                d.views.cases[0].case_view.label = Label::Missing;
            }
        }));
        assert_eq!(
            unknown_reason(&sel, "cand"),
            "labels differ for case \"c1\""
        );
        assert_eq!(sel.exit_code(), 12);
    }
}

#[test]
fn an_order_of_subgroups_and_a_case_without_a_view_are_no_difference() {
    // The order of a case's subgroups says nothing.
    let base = edited_runs(&base_specs(), |_, d| regroup(d, "c1", &["north", "vip"]));
    let turned = edited_runs(&candidate(|s| s.latency_base = 500), |_, d| {
        regroup(d, "c1", &["vip", "north"])
    });
    // The candidate failed a case the baseline answered: it states no label.
    let failed = edited_runs(&candidate(|s| s.extra_failed = vec!["c4"]), |_, d| {
        regroup(d, "c1", &["north", "vip"])
    });
    let sel = select(
        &gate(&gate_json()),
        &base,
        &[("turned", &turned), ("failed", &failed)],
    );
    assert_eq!(*verdict(&sel, "turned"), Verdict::Qualifies);
    for c in &sel.candidates {
        assert!(
            matches!(c.clauses[0].result, ClauseOutcome::Pass { .. }),
            "{sel:?}"
        );
    }
}

#[test]
fn a_held_out_host_set_is_unknown_under_a_held_out_clause() {
    let c = config();
    let rc = repeat_config();
    let held = |edit: &dyn Fn(&mut RunSpec)| {
        (0..3)
            .map(|r| {
                let mut s = RunSpec::new(r);
                s.split = Split::FinalTest;
                edit(&mut s);
                s
            })
            .collect::<Vec<_>>()
    };
    let base = Set::new(&c, &rc, &held(&|_| {}));
    let cand = Set::new(
        &c,
        &rc,
        &held(&|s| {
            s.flow_version = "v2".into();
            s.latency_base = 500;
        }),
    );
    let mut v = gate_json();
    v["require"]
        .as_array_mut()
        .unwrap()
        .push(json!({"held_out": {"max_evaluations": 3}}));
    let sel = select(&gate(&v), &base, &[("cand", &cand)]);
    assert_eq!(unknown_reason(&sel, "cand"), "host-ledger-unsupported");
    assert_eq!(sel.exit_code(), 12);
}

#[test]
fn a_candidate_changed_after_import_is_unknown() {
    let c = config();
    let rc = repeat_config();
    let base = Set::new(&c, &rc, &base_specs());
    let mut changed = Set::new(&c, &rc, &candidate(|s| s.latency_base = 500));
    // A latency edited after import: the record no longer re-assembles to
    // the imported report.
    changed.docs[0].record.cases[0].latency_us = rustev_eval::host_run::HostLatency::Us(1);
    let sel = select(&gate(&gate_json()), &base, &[("changed", &changed)]);
    assert!(
        unknown_reason(&sel, "changed").starts_with("reconcile"),
        "{sel:?}"
    );
}

fn case_gate(metric: &str, by: &str, at_most: u64) -> SelectionGate {
    gate(&json!({
        "schema":"rustev.selection-gate/1", "gate":"case-regressions", "per":"variant",
        "metrics":{metric:"higher_is_better"}, "min_comparable_coverage":"0", "min_labeled_coverage":"0",
        "require":[{"metric":metric,"case_regressions":{"by":{"absolute":by},"at_most":at_most}}], "rank_by":[]
    }))
}
#[test]
fn host_case_regressions_partial_unpaired_opaque_and_failure_precedence() {
    let (c, rc) = (config(), repeat_config());
    let base = Set::new(&c, &rc, &base_specs());
    let mut specs = candidate(|s| s.score_shift -= 0.1);
    specs[1].extra_failed.push("c1");
    let partial = Set::new(&c, &rc, &specs);
    let s = select(
        &case_gate("rubric/brevity", "0.05", 3),
        &base,
        &[("partial", &partial)],
    );
    assert_eq!(s.exit_code(), 12);
    let r = s.candidates[0].clauses.last().unwrap();
    let cases = r.cases.as_ref().unwrap().as_ref().unwrap();
    assert_eq!(cases.unmeasured, 2);
    assert_eq!(cases.unresolved.list[0].case, "c1");
    assert_eq!(cases.unresolved.list[0].reason, "partial");
    assert_eq!(cases.unresolved.list[0].side, "candidate");
    let s = select(
        &case_gate("rubric/brevity", "0.05", 0),
        &base,
        &[("partial", &partial)],
    );
    assert_eq!(s.exit_code(), 11);
    assert_eq!(
        verdict(&s, "partial"),
        &Verdict::Rejected {
            clause: "require[0]".into()
        }
    );
    let unpaired = Set::new(&c, &rc, &candidate(|s| s.extra_failed.push("c1")));
    let s = select(
        &case_gate("rubric/brevity", "0.05", 4),
        &base,
        &[("unpaired", &unpaired)],
    );
    assert_eq!(s.exit_code(), 12);
    assert_eq!(
        s.candidates[0]
            .clauses
            .last()
            .unwrap()
            .cases
            .as_ref()
            .unwrap()
            .as_ref()
            .unwrap()
            .unresolved
            .list[0]
            .reason,
        "unpaired"
    );
    for metric in ["rubric/tone_index", "host/latency_ms/p0.5"] {
        let s = select(&case_gate(metric, "0.05", 0), &base, &[("same", &base)]);
        assert_eq!(s.exit_code(), 12);
        let r = s.candidates[0].clauses.last().unwrap();
        assert_eq!(r.cases, Some(None));
        let expected = if metric.contains("tone") {
            "opaque"
        } else {
            "not-case-comparable"
        };
        assert!(matches!(&r.result,ClauseOutcome::Unknown { reason } if reason.contains(expected)));
    }
    let s = select(
        &case_gate("host/answered_rate", "1", 0),
        &base,
        &[("unpaired", &unpaired)],
    );
    assert_eq!(s.exit_code(), 11);
    let r = s.candidates[0]
        .clauses
        .last()
        .unwrap()
        .cases
        .as_ref()
        .unwrap()
        .as_ref()
        .unwrap();
    assert_eq!(r.regressions.total, 1);
    assert_eq!(r.compared, 6);
    assert_eq!(r.regressions.list[0].drop, "1");
    let s = select(
        &case_gate("host/cost_per_1000", "0.1", 0),
        &base,
        &[("same", &base)],
    );
    assert_eq!(s.exit_code(), 0);
}
#[test]
fn host_unknown_cost_is_unresolved_and_keeps_host_stdout_assertion() {
    use rustev_eval::host_run::{HostCost, Unobserved};
    let (c, rc) = (config(), repeat_config());
    let base = Set::new(&c, &rc, &base_specs());
    let mut docs = set_docs(&c, &candidate(|_| {}));
    docs[1].record.cases[0].cost = Some(HostCost::Unknown(Unobserved {
        unknown: "unavailable".into(),
    }));
    let set = host_support::import(&c, &rc, &docs).unwrap();
    let unknown = Set {
        runs: docs.len(),
        docs,
        set,
    };
    let g = case_gate("host/cost_per_1000", "0.1", 0);
    let s = select(&g, &base, &[("unknown", &unknown)]);
    assert_eq!(s.exit_code(), 12);
    let r = s.candidates[0]
        .clauses
        .last()
        .unwrap()
        .cases
        .as_ref()
        .unwrap()
        .as_ref()
        .unwrap();
    assert_eq!(r.unresolved.list[0].reason, "unknown");
    assert_eq!(r.unresolved.list[0].side, "candidate");
    let projection = rustev_eval::selection::stdout_candidates(&g, &s.candidates);
    assert_eq!(
        projection[0]["clauses"].as_array().unwrap().last().unwrap()["cases"]["unresolved"],
        1
    );
}

#[test]
fn integrity_host_failures_void_before_coverage_and_clauses_per_run() {
    let c = config();
    let rc = repeat_config();
    let base = Set::new(&c, &rc, &base_specs());
    let good = Set::new(&c, &rc, &candidate(|s| s.latency_base = 500));
    let mut specs = candidate(|s| s.score_shift -= 0.15);
    specs[1].extra_failed = vec!["c4"];
    let bad = Set::new(&c, &rc, &specs);
    let mut v = gate_json();
    v["integrity"] = json!({"max_upstream_failures":1});
    let selected = select(&gate(&v), &base, &[("bad", &bad), ("good", &good)]);
    assert_eq!(selected.exit_code(), 12);
    assert_eq!(
        verdict(&selected, "bad"),
        &Verdict::Unknown {
            clause: "candidate.runs[1].integrity".into()
        }
    );
    assert_eq!(verdict(&selected, "good"), &Verdict::Qualifies);
    assert_eq!(selected.ranked, ["good"]);
    let bad = &selected.candidates[0];
    assert_eq!(
        bad.clauses
            .iter()
            .filter(|c| c.clause.ends_with(".integrity"))
            .count(),
        6
    );
    assert!(bad.clauses.iter().all(|c| !c.clause.ends_with("coverage")));
    assert!(
        bad.clauses
            .iter()
            .filter(|c| c.clause.starts_with("require[") || c.clause.starts_with("and_any["))
            .all(|c| c.result
                == ClauseOutcome::Unknown {
                    reason: "precondition: integrity".into()
                })
    );
    // Equality holds, so coverage can now reject the same measurement.
    v["integrity"]["max_upstream_failures"] = json!(2);
    let selected = select(&gate(&v), &base, &[("bad", &Set::new(&c, &rc, &specs))]);
    assert!(
        matches!(verdict(&selected, "bad"), Verdict::Rejected { clause } if clause.ends_with("coverage"))
    );
    // A baseline breach applies to every candidate and names the first run.
    v["integrity"]["max_upstream_failures"] = json!(0);
    let selected = select(&gate(&v), &base, &[("one", &good), ("two", &good)]);
    for c in &selected.candidates {
        assert_eq!(
            c.verdict,
            Verdict::Unknown {
                clause: "baseline.runs[0].integrity".into()
            }
        );
    }
}

#[test]
fn integrity_host_missing_scores_and_maximum_invalid_are_preconditions() {
    use rustev_eval::scores::ScoreOutcome;
    let c = config();
    let rc = repeat_config();
    let base = Set::new(&c, &rc, &base_specs());
    for missing in [false, true] {
        let mut candidate = Set::new(&c, &rc, &candidate(|_| {}));
        let run = &mut candidate.docs[1];
        if missing {
            run.scores.remove(0);
        } else {
            for (scores, n) in run.scores.iter_mut().take(2).zip([2, 3]) {
                for entry in scores.entries.iter_mut().take(n) {
                    entry.outcome = ScoreOutcome::Unscored("scorer_overloaded".into());
                }
            }
        }
        run.record.scores = run
            .scores
            .iter()
            .map(|s| s.record_digest().unwrap())
            .collect();
        candidate.set = host_support::import(&c, &rc, &candidate.docs).unwrap();
        let mut v = gate_json();
        v["integrity"] = json!({"max_invalid":2});
        let selected = select(&gate(&v), &base, &[("one", &candidate)]);
        assert_eq!(
            verdict(&selected, "one"),
            &Verdict::Unknown {
                clause: "candidate.runs[1].integrity".into()
            }
        );
        let reason = unknown_reason(&selected, "one");
        assert!(
            reason.contains(if missing {
                "invalid-uncountable"
            } else {
                "invalid-exceeded: count=3, limit=2"
            }),
            "{reason}"
        );
        assert!(reason.contains("host-asserted"));
    }
}

/// Spec 074: the reproduction's gate, synthetic: an upstream-failure
/// allowance beside a `case_regressions` clause and a `not_worse_than`
/// clause on the same metric.
fn allowance_gate(exclude: bool) -> Value {
    let mut limit = json!({"by":{"absolute":"0.15"},"at_most":2});
    if exclude {
        limit["unresolved"] = json!("exclude_failed_within_integrity");
    }
    json!({
        "schema":"rustev.selection-gate/1", "gate":"upstream-allowance", "per":"variant",
        "metrics":{"rubric/brevity":"higher_is_better"},
        "min_comparable_coverage":"0", "min_labeled_coverage":"0",
        "integrity":{"max_upstream_failures":2},
        "require":[
            {"metric":"rubric/brevity","case_regressions":limit},
            {"metric":"rubric/brevity","not_worse_than":"baseline","within":{"absolute":"0.5"}}
        ],
        "rank_by":[]
    })
}

fn regressions_entry(s: &HostSelection) -> rustev_eval::selection::CaseResults {
    s.candidates[0]
        .clauses
        .iter()
        .find(|r| r.clause == "require[0]")
        .unwrap()
        .cases
        .clone()
        .unwrap()
        .unwrap()
}

#[test]
fn spec_074_the_reproduction_is_unknown_by_default_and_qualifies_with_the_opt_in() {
    // One run per side, the same scores; case c1 failed upstream in the
    // candidate (the fixture's c6 fails in every run of both sides).
    let (c, rc) = (config(), repeat_config());
    let base = Set::new(&c, &rc, &[RunSpec::new(0)]);
    let mut cand = RunSpec::new(0);
    cand.flow_version = "v2".into();
    cand.extra_failed.push("c1");
    let cand = Set::new(&c, &rc, &[cand]);

    let s = select(&gate(&allowance_gate(false)), &base, &[("cand", &cand)]);
    assert_eq!(s.exit_code(), 12);
    let cases = regressions_entry(&s);
    assert_eq!(cases.unresolved.list[0].case, "c1");
    assert_eq!(cases.unresolved.list[0].reason, "unpaired");
    assert_eq!(cases.unresolved.list[0].side, "candidate");
    assert_eq!(cases.excluded, None);
    // Integrity held and the `not_worse_than` clause passed.
    let nw = s.candidates[0]
        .clauses
        .iter()
        .find(|r| r.clause == "require[1]")
        .unwrap();
    assert!(
        matches!(nw.result, ClauseOutcome::Pass { .. }),
        "{:?}",
        nw.result
    );

    let s = select(&gate(&allowance_gate(true)), &base, &[("cand", &cand)]);
    assert_eq!(s.exit_code(), 0, "{}", unknown_or(&s));
    assert_eq!(verdict(&s, "cand"), &Verdict::Qualifies);
    let cases = regressions_entry(&s);
    let excluded = cases.excluded.unwrap();
    assert_eq!((excluded.total, cases.unresolved.total), (1, 0));
    assert_eq!(
        (
            excluded.list[0].case.as_str(),
            excluded.list[0].side.as_str()
        ),
        ("c1", "candidate")
    );
}

fn unknown_or(s: &HostSelection) -> String {
    match &s.candidates[0].verdict {
        Verdict::Unknown { .. } => unknown_reason(s, &s.candidates[0].name),
        v => format!("{v:?}"),
    }
}

#[test]
fn spec_074_three_runs_on_either_side_and_a_void_run() {
    let (c, rc) = (config(), repeat_config());
    let g = gate(&allowance_gate(true));
    let base = Set::new(&c, &rc, &base_specs());
    // Failed in 1 of 3 candidate runs: excluded, never computed over two runs.
    let mut specs = candidate(|_| {});
    specs[1].extra_failed.push("c1");
    let partial = Set::new(&c, &rc, &specs);
    let s = select(&g, &base, &[("partial", &partial)]);
    let cases = regressions_entry(&s);
    assert_eq!(cases.excluded.unwrap().list[0].side, "candidate");
    assert_eq!(cases.unresolved.total, 0);
    // A baseline case failed in one run, the candidate measured: the baseline side.
    let mut bspecs = base_specs();
    bspecs[0].extra_failed.push("c2");
    let base2 = Set::new(&c, &rc, &bspecs);
    let s = select(
        &g,
        &base2,
        &[("same", &Set::new(&c, &rc, &candidate(|_| {})))],
    );
    let cases = regressions_entry(&s);
    let excluded = cases.excluded.unwrap();
    assert_eq!(
        (
            excluded.list[0].case.as_str(),
            excluded.list[0].side.as_str()
        ),
        ("c2", "baseline")
    );
    // Beyond the allowance the run is void before any clause (065).
    let void = Set::new(&c, &rc, &candidate(|s| s.extra_failed.extend(["c1", "c2"])));
    let s = select(&g, &base, &[("void", &void)]);
    assert_eq!(s.exit_code(), 12);
    // Void before any case is read: `cases` is null (064 3.5.2).
    assert_eq!(regressions_entry_opt(&s), Some(None));
}

fn regressions_entry_opt(s: &HostSelection) -> Option<Option<rustev_eval::selection::CaseResults>> {
    s.candidates[0]
        .clauses
        .iter()
        .find(|r| r.clause == "require[0]")
        .unwrap()
        .cases
        .clone()
}

#[test]
fn spec_074_member_refusals() {
    let refused = |v: Value| {
        let bytes = serde_json::to_vec(&v).unwrap();
        match SelectionGate::parse(&bytes) {
            Err(e) => e.to_string(),
            Ok(g) => g.check().unwrap_err(),
        }
    };
    let mut g = allowance_gate(true);
    g.as_object_mut().unwrap().remove("integrity");
    assert!(refused(g).contains("exclude-failed-needs-integrity"));
    let mut g = allowance_gate(true);
    g["integrity"] = json!({"max_invalid":0});
    assert!(refused(g).contains("exclude-failed-needs-integrity"));
    let mut g = allowance_gate(true);
    g["require"][0]["case_regressions"]["unresolved"] = json!("strict");
    assert!(!refused(g).is_empty());
    // A gate without the member keeps its bytes and identity (I-1).
    let plain = allowance_gate(false);
    let parsed = gate(&plain);
    assert!(
        !String::from_utf8(parsed.canonical().unwrap())
            .unwrap()
            .contains("unresolved")
    );
}
