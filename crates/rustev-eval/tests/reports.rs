//! Spec 004, 3.5 and acceptance: both reference tasks produce baseline
//! reports naming synthetic provenance, their configuration and every
//! denominator; counts reconcile across abstentions, missing labels,
//! divergence and each incomparable reason; a candidate report and gates
//! never pass on unknown inputs. SYNTHETIC fixtures only (R-04): these
//! numbers establish mechanics, never quality.

mod common;

use std::collections::{BTreeMap, BTreeSet};

use common::*;
use rustev_contract::decimal::Decimal;
use rustev_contract::eval_report::{DatasetProvenance, MetricValue, ReportStatus, Split};
use rustev_contract::judgment::OutValue;
use rustev_contract::replay::ReplayBundle;
use rustev_contract::run::CoreEvidence;
use rustev_contract::snapshot::Snapshot;
use rustev_contract::{Document, Identified, schema};
use rustev_eval::assemble::{AssemblyInput, Content, RetentionChoice, assemble};
use rustev_eval::baseline::{
    Baseline, BaselineError, Reproducibility, record as record_baseline, reproducibility,
};
use rustev_eval::bundle::{BundleInput, BundleLoad, LoadFailure};
use rustev_eval::config::{
    AdapterRules, Agreement, ConfigAdapter, Direction, EvaluatorConfig, Gate, MetricFormula,
};
use rustev_eval::dataset::{AdapterRef, DatasetCase, DatasetManifest, Label};
use rustev_eval::eval_cases::{CaseMeasure, EvalCases, form_of, metric_cases, reconcile};
use rustev_eval::metrics::TaskAdapter;
use rustev_eval::repeat::{
    BandDoc, BasisDoc, CohortReport, CohortStatus, FigureDoc, HeldOut, IntervalDoc, MetricReport,
    Observation, RepeatError, RepeatInputs, RepeatReport, Run, Source, SplitRole, repeat,
};
use rustev_eval::repeat::{HeldOutInput, repeat_held_out};
use rustev_eval::repeat_config::{RepeatConfig, TopK};
use rustev_eval::repeat_stats::Form;
use rustev_eval::report::{
    EvalDetail, Evaluated, GateResult, Inputs, evaluate, evaluate_gate, evaluate_with_cases,
};
use rustev_eval::resolve::NoExternal;
use serde_json::json;

struct Support;

impl TaskAdapter for Support {
    fn adapter(&self) -> AdapterRef {
        AdapterRef {
            name: "support-routing".into(),
            version: "1".into(),
        }
    }
    /// Bound to a stand-in digest: the test's rules document.
    fn rules(&self) -> AdapterRules {
        AdapterRules::Bound(rules_digest("support-routing rules 1"))
    }
    fn check_label(&self, label: &str) -> Result<(), String> {
        if TOPICS.contains(&label) {
            Ok(())
        } else {
            Err(format!("{label} is not a topic"))
        }
    }
    fn correct(&self, _action: &str, params: &BTreeMap<String, OutValue>, label: &str) -> bool {
        let topic = match params.get("queue") {
            Some(OutValue::Enum(q)) => match q.as_str() {
                "billing" | "billing-priority" => "billing",
                "engineering" => "integration_defect",
                "identity" => "account_access",
                _ => "other",
            },
            _ => return false,
        };
        topic == label
    }
}

struct Lodging;

impl TaskAdapter for Lodging {
    fn adapter(&self) -> AdapterRef {
        AdapterRef {
            name: "lodging".into(),
            version: "1".into(),
        }
    }
    fn rules(&self) -> AdapterRules {
        AdapterRules::Bound(rules_digest("lodging rules 1"))
    }
    fn check_label(&self, label: &str) -> Result<(), String> {
        if label == "none" || label.starts_with("c-") {
            Ok(())
        } else {
            Err("a candidate id or none".into())
        }
    }
    fn correct(&self, action: &str, params: &BTreeMap<String, OutValue>, label: &str) -> bool {
        match (action, params.get("ranking")) {
            ("present_ranked_lodging", Some(OutValue::Ranking(r))) => {
                r.entries.first().is_some_and(|e| e.candidate == label)
            }
            ("no_eligible_lodging", _) => label == "none",
            _ => false,
        }
    }
}

fn formulas() -> Vec<MetricFormula> {
    [
        ("coverage", "comparable cases / all cases"),
        ("acceptance_coverage", "proposals / comparable cases"),
        ("labeled_proposal_coverage", "labeled proposals / proposals"),
        (
            "error_among_accepted",
            "wrong labeled proposals / labeled proposals",
        ),
        (
            "candidate_outcome_change",
            "cases whose outcome key changed / comparable cases",
        ),
        (
            "mean_log_loss",
            "-sum(ln(p[label])) / n over labeled scored cases",
        ),
        ("brier", "sum_case sum_class (p - y)^2 / n"),
        (
            "reliability",
            "per bin: mean top-label confidence and accuracy",
        ),
        (
            "latency_ms",
            "nearest-rank quantile of elapsed minus queued",
        ),
        ("queue_ms", "nearest-rank quantile of queued"),
        ("cost_observed_units", "sum of observed units"),
        ("cost_estimated_units", "sum of estimated units"),
        ("cost_unknown_attempts", "attempts with an unknown charge"),
        ("cost_liability_units", "units kept as liability"),
    ]
    .iter()
    .map(|(n, f)| MetricFormula {
        name: n.to_string(),
        formula: f.to_string(),
    })
    .collect()
}

fn gate(name: &str, metric: &str, direction: Direction, tol: &str, min_c: &str) -> Gate {
    Gate {
        name: name.into(),
        metric: metric.into(),
        direction,
        tolerance: dec(tol),
        min_comparable_coverage: dec(min_c),
        min_labeled_coverage: dec("0.5"),
    }
}

fn rules_digest(text: &str) -> rustev_contract::ids::ContentDigest {
    rustev_contract::ids::ContentDigest::parse(&rustev_contract::canonical::tagged_digest(
        "test-rules",
        text.as_bytes(),
    ))
    .unwrap()
}

/// A version 2 configuration binding `adapter`'s rules.
fn config(
    adapter: &dyn TaskAdapter,
    params: &[&str],
    probability_step: Option<&str>,
) -> EvaluatorConfig {
    EvaluatorConfig {
        schema: rustev_eval::config::EVALUATOR_CONFIG_V2.into(),
        adapter: ConfigAdapter::v2(adapter.adapter(), adapter.rules()),
        label_interpretation: "SYNTHETIC authored label".into(),
        agreement: Agreement {
            params: params.iter().map(|s| s.to_string()).collect(),
        },
        probability_step: probability_step.map(Into::into),
        reliability_bins: vec![dec("0"), dec("0.5"), dec("0.8"), dec("1")],
        subgroups: vec!["pro".into(), "free".into()],
        latency_quantiles: vec![dec("0.5"), dec("0.95")],
        cost_units_comparable: false,
        metrics: formulas(),
        gates: vec![
            gate(
                "error",
                "error_among_accepted",
                Direction::LowerIsBetter,
                "0",
                "0.5",
            ),
            gate(
                "strict-coverage",
                "error_among_accepted",
                Direction::LowerIsBetter,
                "0",
                "0.9",
            ),
            gate(
                "latency",
                "latency_ms/p0.5",
                Direction::LowerIsBetter,
                "0",
                "0",
            ),
            gate(
                "labeled",
                "error_among_accepted",
                Direction::LowerIsBetter,
                "0",
                "0",
            ),
            gate(
                "accept",
                "acceptance_coverage",
                Direction::HigherIsBetter,
                "0.1",
                "0",
            ),
        ],
        scorers: None,
        rubric_metrics: None,
        human_scales: None,
        agreements: None,
        origin: None,
        temperature_grid: vec![dec("0.5"), dec("1"), dec("1.5"), dec("2"), dec("3")],
    }
}

fn message(text: &str, tier: &str, failures: &[i64]) -> Snapshot {
    let mut s = support_snapshot(tier, failures, 0);
    for e in &mut s.entries {
        if e.field == "ticket.message" {
            e.value = json!(format!("SYNTHETIC: {text}"));
        }
    }
    s
}

struct Case {
    id: &'static str,
    snapshot: Snapshot,
    label: Option<&'static str>,
    subgroups: Vec<&'static str>,
    split: Split,
    /// How the host kept it.
    keep: Keep,
}

#[derive(Clone, Copy, PartialEq)]
enum Keep {
    Embedded,
    DigestOnly,
    Nothing,
    /// The expected judgment altered before retention: a valid, complete
    /// replay that diverges.
    Altered,
    /// Created long enough ago to have expired.
    Old,
}

fn manifest(name: &str, adapter: AdapterRef, cases: &[Case]) -> DatasetManifest {
    DatasetManifest {
        schema: rustev_eval::dataset::DATASET.into(),
        name: name.into(),
        provenance: DatasetProvenance::Synthetic {
            generator: "rustev-eval tests, hand-authored".into(),
        },
        adapter,
        cases: cases
            .iter()
            .map(|c| DatasetCase {
                id: c.id.into(),
                source: format!("src:{}", c.id),
                snapshot: c.snapshot.id().unwrap(),
                split: c.split,
                label: c.label.map_or(Label::Missing, |l| Label::Value(l.into())),
                subgroups: c.subgroups.iter().map(|s| s.to_string()).collect(),
                gold: None,
            })
            .collect(),
    }
}

async fn bundles(
    probe: &std::sync::Arc<Probe>,
    fixture: impl Fn() -> Fixture,
    cases: &[Case],
) -> BTreeMap<String, ReplayBundle> {
    let mut out = BTreeMap::new();
    for c in cases {
        if c.keep == Keep::Nothing {
            continue;
        }
        let mut r = run_and_capture(
            &[probe],
            fixture(),
            decision(c.id, c.snapshot.clone()),
            scope(),
        )
        .await;
        if c.keep == Keep::Altered
            && let CoreEvidence::Recorded(e) = &mut r.run.core
        {
            e.judgment.trace.push("SYNTHETIC altered".into());
        }
        let created = if c.keep == Keep::Old {
            WALL - 8 * DAY
        } else {
            WALL
        };
        let content = if c.keep == Keep::DigestOnly {
            Content::DigestOnly
        } else {
            Content::Embedded
        };
        let b = assemble(
            &AssemblyInput {
                capture: Some(&r.capture),
                scope: &r.capture.scope,
                plan: &r.fixture.compiled.plan,
                descriptors: &r.fixture.descriptors,
                calibrations: &r.fixture.calibrations,
                snapshot: &r.snapshot,
                run: &r.run,
                evaluation_time: ts(NOW),
                created_at_ms: wall(created),
            },
            &RetentionChoice {
                content,
                ..RetentionChoice::default()
            },
        )
        .unwrap();
        out.insert(c.id.to_string(), b);
    }
    out
}

fn support_cases() -> Vec<Case> {
    use Keep::*;
    use Split::*;
    let c = |id, snapshot, label, groups: &[&'static str], split, keep| Case {
        id,
        snapshot,
        label,
        subgroups: groups.to_vec(),
        split,
        keep,
    };
    vec![
        c(
            "s-01",
            message(
                "my card was charged twice, fix it by Friday",
                "pro",
                &[2, 5],
            ),
            Some("billing"),
            &["pro"],
            FinalTest,
            Embedded,
        ),
        c(
            "s-02",
            message("the webhook returns error code 500", "free", &[]),
            Some("integration_defect"),
            &["free"],
            FinalTest,
            Embedded,
        ),
        c(
            "s-03",
            message("I am locked out after 2fa", "enterprise", &[]),
            Some("account_access"),
            &[],
            FinalTest,
            Embedded,
        ),
        c(
            "s-04",
            message("a general question about your company", "free", &[]),
            Some("other"),
            &["free"],
            FinalTest,
            Embedded,
        ),
        c(
            "s-05",
            message("the invoice total looks wrong", "free", &[]),
            None,
            &["free"],
            FinalTest,
            Embedded,
        ),
        c(
            "s-06",
            message("our api integration fails", "pro", &[]),
            Some("billing"),
            &["pro"],
            FinalTest,
            Embedded,
        ),
        c(
            "s-07",
            message("refund please", "pro", &[]),
            Some("billing"),
            &["pro"],
            FinalTest,
            DigestOnly,
        ),
        c(
            "s-08",
            message("payment failed", "free", &[3]),
            Some("billing"),
            &["free"],
            FinalTest,
            Nothing,
        ),
        c(
            "s-09",
            message("sdk crashes", "pro", &[]),
            Some("integration_defect"),
            &["pro"],
            FinalTest,
            Altered,
        ),
        c(
            "s-10",
            message("password reset loops", "free", &[]),
            Some("account_access"),
            &["free"],
            FinalTest,
            Old,
        ),
        c(
            "k-01",
            message("billing statement is missing", "pro", &[]),
            Some("billing"),
            &["pro"],
            Calibration,
            Embedded,
        ),
        c(
            "k-02",
            message("webhook integration is down", "free", &[]),
            Some("integration_defect"),
            &["free"],
            Calibration,
            Embedded,
        ),
        c(
            "k-03",
            message("cannot sign in", "pro", &[]),
            Some("account_access"),
            &["pro"],
            Calibration,
            Embedded,
        ),
        c(
            "k-04",
            message("just saying thanks", "free", &[]),
            Some("other"),
            &["free"],
            Calibration,
            Embedded,
        ),
    ]
}

struct SupportRun {
    probe: std::sync::Arc<Probe>,
    manifest: DatasetManifest,
    config: EvaluatorConfig,
    bundles: BTreeMap<String, ReplayBundle>,
}

async fn support_run() -> SupportRun {
    let probe = Probe::passing(support_rules());
    let cases = support_cases();
    let p = probe.clone();
    let bundles = bundles(
        &probe,
        || support_fixture(&[&p], &unlimited(), "1.5"),
        &cases,
    )
    .await;
    SupportRun {
        manifest: manifest("support-routing synthetic", Support.adapter(), &cases),
        config: config(&Support, &["queue"], Some("topic")),
        bundles,
        probe,
    }
}

/// The same dataset and configuration over other bundles.
fn support_run_with(s: &SupportRun, bundles: BTreeMap<String, ReplayBundle>) -> SupportRun {
    SupportRun {
        probe: s.probe.clone(),
        manifest: s.manifest.clone(),
        config: s.config.clone(),
        bundles,
    }
}

fn run(s: &SupportRun, candidate: Option<rustev_eval::report::Candidate<'_>>) -> Evaluated {
    evaluate(&Inputs {
        manifest: &s.manifest,
        split: Split::FinalTest,
        config: &s.config,
        adapter: &Support,
        bundles: &inputs_of(&s.bundles),
        resolver: &NoExternal,
        replay: &config_for(&scope()),
        candidate,
    })
    .unwrap()
}

#[track_caller]
fn count(d: &EvalDetail, m: &str) -> (u64, u64, BTreeMap<String, u64>) {
    let c = d.count(m).unwrap_or_else(|| panic!("no {m}"));
    (c.numerator, c.denominator, c.breakdown.clone())
}

#[track_caller]
fn measured(e: &Evaluated, m: &str) -> f64 {
    match &e.report.metrics.iter().find(|x| x.name == m).unwrap().value {
        MetricValue::Measured { value, .. } => *value,
        MetricValue::Unknown { reason } => panic!("{m} unknown: {reason}"),
    }
}

#[track_caller]
fn unknown_metric(e: &Evaluated, m: &str) -> String {
    match &e.report.metrics.iter().find(|x| x.name == m).unwrap().value {
        MetricValue::Unknown { reason } => reason.clone(),
        v => panic!("{m} measured: {v:?}"),
    }
}

#[tokio::test(flavor = "current_thread")]
async fn the_support_baseline_report_names_every_denominator() {
    let s = support_run().await;
    let e = run(&s, None);
    let r = &e.report;
    assert_eq!(r.schema, schema::EVAL_REPORT);
    assert!(matches!(
        r.dataset.provenance,
        DatasetProvenance::Synthetic { .. }
    ));
    assert_eq!(r.dataset.split, Split::FinalTest);
    assert_eq!(r.dataset.id, s.manifest.id().unwrap());
    assert_eq!(r.evaluator_config, s.config.id().unwrap());
    assert!(
        matches!(r.status, ReportStatus::Incomplete { .. }),
        "{:?}",
        r.status
    );
    assert_eq!(r.metrics[0].name, "coverage", "coverage is reported first");
    let d = &e.detail;
    assert_eq!(d.report, r.record_digest().unwrap());
    // 10 final-test cases: 6 comparable; one each digest-only, missing,
    // diverged and expired.
    let (num, den, why) = count(d, "coverage");
    assert_eq!((num, den), (6, 10));
    assert_eq!(
        why,
        BTreeMap::from([
            ("diverged".to_string(), 1),
            ("incomparable:bundle-missing".to_string(), 1),
            ("incomparable:expired".to_string(), 1),
            ("incomparable:missing".to_string(), 1),
        ])
    );
    // The general question escalates (ambiguous topic): an abstention.
    let (num, den, why) = count(d, "acceptance_coverage");
    assert_eq!((num, den), (5, 6));
    assert_eq!(why, BTreeMap::from([("escalation".to_string(), 1)]));
    let (num, den, why) = count(d, "labeled_proposal_coverage");
    assert_eq!((num, den), (4, 5));
    assert_eq!(why, BTreeMap::from([("unlabeled".to_string(), 1)]));
    // s-06 is labeled billing but routed to engineering.
    assert_eq!(count(d, "error_among_accepted").0, 1);
    assert_eq!(measured(&e, "error_among_accepted"), 0.25);
    let (num, den, why) = count(d, "probability_scored");
    assert_eq!((num, den), (5, 6));
    assert_eq!(why, BTreeMap::from([("unlabeled".to_string(), 1)]));
    assert!(measured(&e, "mean_log_loss") > 0.0);
    assert!(measured(&e, "brier") > 0.0);
    d.reconcile().unwrap();
    // Per-case scope, outcome and reason.
    let s07 = d.cases.iter().find(|c| c.case == "s-07").unwrap();
    assert_eq!(s07.outcome, "incomparable");
    assert_eq!(s07.reason.as_deref(), Some("missing"));
    assert_eq!(s07.scope.as_ref(), Some(&scope()));
    assert!(
        d.cases
            .iter()
            .find(|c| c.case == "s-08")
            .unwrap()
            .scope
            .is_none()
    );
    // Latency and cost are the retained observations, units undeclared but
    // from one backend.
    measured(&e, "latency_ms/p0.5");
    assert_eq!(measured(&e, "cost_unknown_attempts"), 0.0);
    // No backend was called to evaluate.
    let calls = s.probe.calls();
    let _ = run(&s, None);
    assert_eq!(s.probe.calls(), calls);
    // The detail is a bounded document of its own.
    let bytes = d.record_canonical().unwrap();
    assert_eq!(&EvalDetail::parse(&bytes).unwrap(), d);
}

#[tokio::test(flavor = "current_thread")]
async fn tampered_counts_never_reconcile() {
    let s = support_run().await;
    let d = run(&s, None).detail;
    let mut x = d.clone();
    x.counts[0].breakdown.remove("diverged");
    assert!(x.reconcile().is_err());
    let mut x = d.clone();
    x.counts[1].numerator += 1;
    assert!(x.reconcile().is_err());
    let mut x = d.clone();
    x.counts[2].breakdown.clear();
    assert!(x.reconcile().is_err());
    let mut x = d.clone();
    x.cases[0].outcome = "abstention:escalation".into();
    assert!(x.reconcile().is_err());
    d.reconcile().unwrap();
}

fn candidate_with(
    temperature: &str,
    probe: &Probe,
) -> (
    rustev_core::Compiled,
    Vec<rustev_contract::calibration::CalibrationArtifact>,
) {
    let cal = rules_calibration(probe.artifact(), temperature);
    let def = support_routing_builder(&cal).build().unwrap();
    let c = rustev_core::compile_with(
        &def,
        &[probe.inner_descriptor()],
        std::slice::from_ref(&cal),
        &unlimited(),
    )
    .unwrap();
    (c, vec![cal])
}

#[tokio::test(flavor = "current_thread")]
async fn a_candidate_report_and_its_gates() {
    let s = support_run().await;
    let base = run(&s, None);
    // A sharper calibration: same raw outputs, different probabilities.
    let (sharp, cals) = candidate_with("0.5", &s.probe);
    let cand = run(
        &s,
        Some(rustev_eval::report::Candidate {
            plan: &sharp,
            calibrations: &cals,
        }),
    );
    assert_eq!(cand.report.plan, sharp.id);
    let (_, den, _) = count(&cand.detail, "candidate_outcome_change");
    assert_eq!(den, 6);
    cand.detail.reconcile().unwrap();
    // The candidate was not executed: no latency or cost of its own.
    assert!(unknown_metric(&cand, "latency_ms/p0.5").contains("not executed"));
    assert!(unknown_metric(&cand, "cost_observed_units").contains("not executed"));
    assert_ne!(
        measured(&base, "mean_log_loss"),
        measured(&cand, "mean_log_loss")
    );
    // Gates: error unchanged passes; coverage below the minimum fails;
    // an unknown measurement is unknown, never a pass.
    let g = |name: &str| {
        s.config
            .gates
            .iter()
            .find(|g| g.name == name)
            .unwrap()
            .clone()
    };
    assert_eq!(evaluate_gate(&g("error"), &base, &cand), GateResult::Pass);
    assert!(matches!(
        evaluate_gate(&g("strict-coverage"), &base, &cand),
        GateResult::Fail { reason } if reason.contains("comparable coverage")
    ));
    assert!(matches!(
        evaluate_gate(&g("latency"), &base, &cand),
        GateResult::Unknown { .. }
    ));
    // A gate the configuration does not declare, or a detail not bound to
    // its report, is unknown.
    let mut other = g("error");
    other.tolerance = dec("1");
    assert!(matches!(
        evaluate_gate(&other, &base, &cand),
        GateResult::Unknown { .. }
    ));
    let mut unbound = cand.clone();
    unbound.detail.report = base.detail.report.clone();
    assert!(matches!(
        evaluate_gate(&g("error"), &base, &unbound),
        GateResult::Unknown { .. }
    ));
    // Different splits are incompatible cohorts.
    let cal_split = evaluate(&Inputs {
        manifest: &s.manifest,
        split: Split::Calibration,
        config: &s.config,
        adapter: &Support,
        bundles: &inputs_of(&s.bundles),
        resolver: &NoExternal,
        replay: &config_for(&scope()),
        candidate: Some(rustev_eval::report::Candidate {
            plan: &sharp,
            calibrations: &cals,
        }),
    })
    .unwrap();
    assert!(matches!(
        evaluate_gate(&g("error"), &base, &cal_split),
        GateResult::Unknown { reason } if reason.contains("different datasets or splits")
    ));
}

#[tokio::test(flavor = "current_thread")]
async fn the_lodging_baseline_report_counts_missing_evidence_as_abstention() {
    use Keep::*;
    let probe = Probe::passing(lodging_rules());
    let three = || {
        vec![
            candidate("c-1", "120", "USD", 2, true),
            candidate("c-2", "90", "EUR", 4, false),
            candidate("c-3", "250", "USD", 2, true),
        ]
    };
    let claims = || vec![claim("k-1", "verified", "preference", NOW + DAY)];
    let case = |id, snapshot, label, keep| Case {
        id,
        snapshot,
        label,
        subgroups: vec![],
        split: Split::FinalTest,
        keep,
    };
    let cases = vec![
        case(
            "l-01",
            lodging_snapshot(true, three(), claims()),
            Some("c-2"),
            Embedded,
        ),
        case(
            "l-02",
            lodging_snapshot(false, three(), claims()),
            Some("c-1"),
            Embedded,
        ),
        case(
            "l-03",
            lodging_snapshot(true, vec![candidate("c-9", "900", "USD", 1, false)], vec![]),
            Some("none"),
            Embedded,
        ),
        case(
            "l-04",
            lodging_snapshot(true, three(), vec![]),
            None,
            Embedded,
        ),
        case(
            "l-05",
            lodging_snapshot(true, vec![candidate("c-4", "80", "USD", 2, true)], claims()),
            Some("c-4"),
            Altered,
        ),
    ];
    let p = probe.clone();
    let bundles = bundles(&probe, || lodging_fixture(&p, &unlimited()), &cases).await;
    let manifest = manifest("lodging synthetic", Lodging.adapter(), &cases);
    let config = config(&Lodging, &["ranking"], None);
    let e = evaluate(&Inputs {
        manifest: &manifest,
        split: Split::FinalTest,
        config: &config,
        adapter: &Lodging,
        bundles: &inputs_of(&bundles),
        resolver: &NoExternal,
        replay: &config_for(&scope()),
        candidate: None,
    })
    .unwrap();
    assert!(matches!(
        e.report.dataset.provenance,
        DatasetProvenance::Synthetic { .. }
    ));
    let d = &e.detail;
    d.reconcile().unwrap();
    let (num, den, why) = count(d, "coverage");
    assert_eq!((num, den), (4, 5));
    assert_eq!(why, BTreeMap::from([("diverged".to_string(), 1)]));
    // Missing trip dates: missing evidence is an abstention.
    let (num, den, why) = count(d, "acceptance_coverage");
    assert_eq!((num, den), (3, 4));
    assert_eq!(why, BTreeMap::from([("missing_evidence".to_string(), 1)]));
    let (num, den, _) = count(d, "labeled_proposal_coverage");
    assert_eq!((num, den), (2, 3));
    // No probability step: nothing is scored, and log loss is unknown.
    let (num, den, why) = count(d, "probability_scored");
    assert_eq!((num, den), (0, 4));
    assert_eq!(why.values().sum::<u64>(), 4);
    assert!(unknown_metric(&e, "mean_log_loss").contains("zero denominator"));
    assert!(unknown_metric(&e, "brier").contains("zero denominator"));
    assert!(unknown_metric(&e, "reliability/all/0/confidence").contains("empty"));

    // Spec 029, 3.2.4: the first k candidates of the ranking parameter of
    // each proposal; none for an abstention or an incomparable case.
    let inputs = Inputs {
        manifest: &manifest,
        split: Split::FinalTest,
        config: &config,
        adapter: &Lodging,
        bundles: &inputs_of(&bundles),
        resolver: &NoExternal,
        replay: &config_for(&scope()),
        candidate: None,
    };
    let top = TopK {
        param: "ranking".into(),
        k: 2,
    };
    let (again, cases) = evaluate_with_cases(&inputs, Some(&top)).unwrap();
    assert_eq!(again.report, e.report);
    assert_eq!(cases.top_k, Some(top));
    for (c, d) in cases.cases.iter().zip(&e.detail.cases) {
        if d.outcome.starts_with("proposal:present_ranked_lodging") {
            let ranked = c.top_k.as_ref().expect("a ranked proposal lists its top k");
            assert!(!ranked.is_empty() && ranked.len() <= 2, "{ranked:?}");
        } else if !d.outcome.starts_with("proposal:") {
            assert_eq!(c.top_k, None, "{}", d.outcome);
        }
    }
    assert!(
        cases
            .cases
            .iter()
            .any(|c| c.top_k.as_ref().is_some_and(|t| t.len() == 2))
    );
}

#[tokio::test(flavor = "current_thread")]
async fn configurations_and_datasets_are_checked_before_evaluation() {
    let s = support_run().await;
    let mut bad = s.config.clone();
    bad.reliability_bins = vec![dec("0"), dec("0.9")];
    assert!(
        evaluate(&Inputs {
            manifest: &s.manifest,
            split: Split::FinalTest,
            config: &bad,
            adapter: &Support,
            bundles: &inputs_of(&s.bundles),
            resolver: &NoExternal,
            replay: &config_for(&scope()),
            candidate: None,
        })
        .is_err()
    );
    // An undeclared metric is refused rather than reported.
    let mut sparse = s.config.clone();
    sparse.metrics.retain(|m| m.name != "brier");
    sparse.gates.clear();
    let r = evaluate(&Inputs {
        manifest: &s.manifest,
        split: Split::FinalTest,
        config: &sparse,
        adapter: &Support,
        bundles: &inputs_of(&s.bundles),
        resolver: &NoExternal,
        replay: &config_for(&scope()),
        candidate: None,
    });
    assert!(matches!(r, Err(rustev_eval::report::EvalError::UndeclaredMetric(m)) if m == "brier"));
    // Leakage: one source in two splits.
    let mut leaky = s.manifest.clone();
    leaky.cases[10].source = leaky.cases[0].source.clone();
    assert!(matches!(
        leaky.check(&Support.adapter(), |l| Support.check_label(l)),
        Err(rustev_eval::dataset::DatasetError::Leakage { .. })
    ));
    let mut leaky = s.manifest.clone();
    leaky.cases[10].snapshot = leaky.cases[0].snapshot.clone();
    assert!(matches!(
        leaky.check(&Support.adapter(), |l| Support.check_label(l)),
        Err(rustev_eval::dataset::DatasetError::Leakage { .. })
    ));
    // The same source twice within one split is not leakage.
    let mut same = s.manifest.clone();
    same.cases[1].source = same.cases[0].source.clone();
    same.check(&Support.adapter(), |l| Support.check_label(l))
        .unwrap();
    // Labels of the wrong shape, duplicate ids, empty real provenance.
    let mut wrong = s.manifest.clone();
    wrong.cases[0].label = Label::Value("refunds".into());
    assert!(
        wrong
            .check(&Support.adapter(), |l| Support.check_label(l))
            .is_err()
    );
    let mut dup = s.manifest.clone();
    dup.cases[1].id = dup.cases[0].id.clone();
    assert!(
        dup.check(&Support.adapter(), |l| Support.check_label(l))
            .is_err()
    );
    // Real provenance needs all four statements, each of them (3.5.2).
    let real = |blank: Option<usize>| {
        let text = |i| if blank == Some(i) { " " } else { "x" }.to_string();
        let mut m = s.manifest.clone();
        m.provenance = DatasetProvenance::Real {
            source: text(0),
            license: text(1),
            labeling: text(2),
            limitations: text(3),
        };
        m.check(&Support.adapter(), |l| Support.check_label(l))
    };
    assert_eq!(real(None), Ok(()));
    for i in 0..4 {
        assert_eq!(
            real(Some(i)),
            Err(rustev_eval::dataset::DatasetError::Provenance),
            "statement {i}"
        );
    }
    // The dataset identity is content-derived.
    let mut renamed = s.manifest.clone();
    renamed.name.push('!');
    assert_ne!(renamed.id().unwrap(), s.manifest.id().unwrap());
    let _: Decimal = dec("1");
}

/// Set one metric's value and keep the detail bound to the report.
fn with_metric(e: &Evaluated, name: &str, value: f64) -> Evaluated {
    let mut e = e.clone();
    for m in &mut e.report.metrics {
        if m.name == name {
            m.value = MetricValue::Measured { value, n: 1 };
        }
    }
    e.detail.report = e.report.record_digest().unwrap();
    e
}

#[tokio::test(flavor = "current_thread")]
async fn gates_hold_their_roles_boundaries_and_cohorts() {
    let s = support_run().await;
    let base = run(&s, None);
    let (same, cals) = candidate_with("1.5", &s.probe);
    let cand = run(
        &s,
        Some(rustev_eval::report::Candidate {
            plan: &same,
            calibrations: &cals,
        }),
    );
    let g = |name: &str| {
        s.config
            .gates
            .iter()
            .find(|g| g.name == name)
            .unwrap()
            .clone()
    };
    // Roles: two baselines, or baseline and candidate swapped, are unknown.
    for (b, c) in [(&base, &base), (&cand, &base), (&cand, &cand)] {
        assert!(matches!(
            evaluate_gate(&g("error"), b, c),
            GateResult::Unknown { reason } if reason.contains("roles")
        ));
    }
    // Lower is better: exactly at the tolerance passes, beyond it fails.
    let at = with_metric(&cand, "error_among_accepted", 0.25);
    assert_eq!(evaluate_gate(&g("error"), &base, &at), GateResult::Pass);
    let above = with_metric(&cand, "error_among_accepted", 0.2500001);
    assert!(matches!(
        evaluate_gate(&g("error"), &base, &above),
        GateResult::Fail { .. }
    ));
    let below = with_metric(&cand, "error_among_accepted", 0.1);
    assert_eq!(evaluate_gate(&g("error"), &base, &below), GateResult::Pass);
    // Higher is better, with a tolerance: 0.1 below the baseline passes.
    let b_acc = measured(&base, "acceptance_coverage");
    let edge = with_metric(&cand, "acceptance_coverage", b_acc - 0.1);
    assert_eq!(evaluate_gate(&g("accept"), &base, &edge), GateResult::Pass);
    // 0.15 short: beyond a tolerance of 0.1, within a doubled one.
    let short = with_metric(&cand, "acceptance_coverage", b_acc - 0.15);
    assert!(matches!(
        evaluate_gate(&g("accept"), &base, &short),
        GateResult::Fail { .. }
    ));
    // Labeled coverage (4 of 5) under a 0.9 minimum fails even with no
    // comparable minimum.
    let mut strict = s.config.clone();
    for x in &mut strict.gates {
        if x.name == "labeled" {
            x.min_labeled_coverage = dec("0.9");
        }
    }
    let rerun = |c: &EvaluatorConfig, cand: bool| {
        evaluate(&Inputs {
            manifest: &s.manifest,
            split: Split::FinalTest,
            config: c,
            adapter: &Support,
            bundles: &inputs_of(&s.bundles),
            resolver: &NoExternal,
            replay: &config_for(&scope()),
            candidate: cand.then_some(rustev_eval::report::Candidate {
                plan: &same,
                calibrations: &cals,
            }),
        })
        .unwrap()
    };
    let (sb, sc) = (rerun(&strict, false), rerun(&strict, true));
    let labeled = strict.gates.iter().find(|x| x.name == "labeled").unwrap();
    assert!(matches!(
        evaluate_gate(labeled, &sb, &sc),
        GateResult::Fail { reason } if reason.contains("labeled coverage")
    ));
    // Different configurations are incompatible.
    assert!(matches!(
        evaluate_gate(&g("error"), &base, &sc),
        GateResult::Unknown { .. }
    ));
    // A suffixed series: the candidate's latency is unknown, so unknown.
    assert!(matches!(
        evaluate_gate(&g("latency"), &base, &cand),
        GateResult::Unknown { reason } if reason.contains("measurement")
    ));
    // A detail that does not reconcile is never trusted.
    let mut forged = cand.clone();
    forged.detail.counts[0].numerator += 1;
    assert!(matches!(
        evaluate_gate(&g("error"), &base, &forged),
        GateResult::Unknown { reason } if reason.contains("reconcile")
    ));
    // A candidate that loses cases compares a different cohort.
    let mut fewer = cand.clone();
    let i = fewer
        .detail
        .cases
        .iter()
        .position(|c| c.outcome.starts_with("proposal:"))
        .unwrap();
    fewer.detail.cases[i].outcome = "incomparable".into();
    fewer.detail.cases[i].reason = Some("request-mismatch".into());
    fewer.detail.counts[0].numerator -= 1;
    *fewer.detail.counts[0]
        .breakdown
        .entry("incomparable:request-mismatch".into())
        .or_default() += 1;
    assert!(matches!(
        evaluate_gate(&g("error"), &base, &fewer),
        GateResult::Unknown { .. }
    ));
}

/// 3.5.8: a gate compares one dataset, one split and the same comparable
/// cases. Every report here reconciles, and the "labeled" gate has no
/// minimum coverage, so only the cohort rule can stop a pass.
#[tokio::test(flavor = "current_thread")]
async fn a_gate_needs_one_cohort_on_both_sides() {
    let s = support_run().await;
    let base = run(&s, None);
    let (same, cals) = candidate_with("1.5", &s.probe);
    let gate = s.config.gates.iter().find(|g| g.name == "labeled").unwrap();
    let candidate = |s: &SupportRun| {
        run(
            s,
            Some(rustev_eval::report::Candidate {
                plan: &same,
                calibrations: &cals,
            }),
        )
    };
    let cand = candidate(&s);
    assert_eq!(evaluate_gate(gate, &base, &cand), GateResult::Pass);
    let reason = |c: &Evaluated| {
        c.detail.reconcile().unwrap();
        match evaluate_gate(gate, &base, c) {
            GateResult::Unknown { reason } => reason,
            other => panic!("{other:?}"),
        }
    };
    // The candidate loses the one case the baseline gets wrong.
    let mut bundles = s.bundles.clone();
    bundles.remove("s-06").unwrap();
    let easier = candidate(&support_run_with(&s, bundles));
    assert_eq!(measured(&base, "error_among_accepted"), 0.25);
    assert_eq!(measured(&easier, "error_among_accepted"), 0.0);
    assert!(reason(&easier).contains("different cases"));
    // Another dataset with the same cases and split.
    let mut renamed = support_run_with(&s, s.bundles.clone());
    renamed.manifest.name.push('!');
    assert!(reason(&candidate(&renamed)).contains("different datasets or splits"));
    // A detail that is not of its report's dataset or split.
    let mut detail = cand.clone();
    detail.detail.dataset = renamed.manifest.id().unwrap();
    assert!(reason(&detail).contains("another dataset or split"));
    let mut detail = cand.clone();
    detail.detail.split = Split::Calibration;
    assert!(reason(&detail).contains("another dataset or split"));
}

/// 3.5.1: a case is its declared snapshot. A bundle of another case is
/// incomparable, never scored under this case's label.
#[tokio::test(flavor = "current_thread")]
async fn a_bundle_of_another_snapshot_is_incomparable() {
    let s = support_run().await;
    let mut bundles = s.bundles.clone();
    let one = bundles.remove("s-01").unwrap();
    let two = bundles.insert("s-02".into(), one).unwrap();
    bundles.insert("s-01".into(), two);
    let e = run(&support_run_with(&s, bundles), None);
    for id in ["s-01", "s-02"] {
        let c = case_detail(&e.detail, id);
        assert_eq!(c.outcome, "incomparable", "{id}");
        assert_eq!(c.reason.as_deref(), Some("dataset-mismatch"), "{id}");
        assert_eq!(c.scope, Some(scope()), "{id}");
    }
    let (num, den, breakdown) = count(&e.detail, "coverage");
    assert_eq!((num, den), (4, 10));
    assert_eq!(breakdown["incomparable:dataset-mismatch"], 2);
}

#[tokio::test(flavor = "current_thread")]
async fn a_zero_denominator_coverage_is_unknown_to_a_gate() {
    let s = support_run().await;
    // Only the escalating case in the final test: no proposal at all.
    let mut m = s.manifest.clone();
    m.cases
        .retain(|c| c.id == "s-04" || c.split != Split::FinalTest);
    let (same, cals) = candidate_with("1.5", &s.probe);
    let ev = |cand: bool| {
        evaluate(&Inputs {
            manifest: &m,
            split: Split::FinalTest,
            config: &s.config,
            adapter: &Support,
            bundles: &inputs_of(&s.bundles),
            resolver: &NoExternal,
            replay: &config_for(&scope()),
            candidate: cand.then_some(rustev_eval::report::Candidate {
                plan: &same,
                calibrations: &cals,
            }),
        })
        .unwrap()
    };
    let g = s.config.gates.iter().find(|g| g.name == "error").unwrap();
    assert!(matches!(
        evaluate_gate(g, &ev(false), &ev(true)),
        GateResult::Unknown { reason } if reason.contains("zero denominator")
    ));
}

#[tokio::test(flavor = "current_thread")]
async fn complete_needs_every_case_and_every_metric() {
    let s = support_run().await;
    let mut m = s.manifest.clone();
    m.cases.retain(|c| {
        ["s-01", "s-02", "s-03"].contains(&c.id.as_str()) || c.split != Split::FinalTest
    });
    let ev = |c: &EvaluatorConfig| {
        evaluate(&Inputs {
            manifest: &m,
            split: Split::FinalTest,
            config: c,
            adapter: &Support,
            bundles: &inputs_of(&s.bundles),
            resolver: &NoExternal,
            replay: &config_for(&scope()),
            candidate: None,
        })
        .unwrap()
    };
    let mut one_bin = s.config.clone();
    one_bin.reliability_bins = vec![dec("0"), dec("1")];
    one_bin.subgroups.clear();
    let e = ev(&one_bin);
    assert_eq!(
        e.report.status,
        ReportStatus::Complete,
        "{:?}",
        e.report.metrics
    );
    // Same cases, one bin left empty: incomplete only because of it.
    let mut empty_bin = one_bin.clone();
    empty_bin.reliability_bins = vec![dec("0"), dec("0.01"), dec("1")];
    match ev(&empty_bin).report.status {
        ReportStatus::Incomplete { reason } => {
            assert!(reason.starts_with("0 of 3 cases"), "{reason}");
            assert!(reason.contains("metrics unknown"), "{reason}");
        }
        other => panic!("{other:?}"),
    }
}

#[tokio::test(flavor = "current_thread")]
async fn outcome_changes_count_agreement_keys_only() {
    let s = support_run().await;
    let without_priority = |probe: &Probe| {
        let cal = rules_calibration(probe.artifact(), "1.5");
        let mut def = support_routing_builder(&cal).build().unwrap();
        def.policy.rules.retain(|r| r.id != "billing_priority");
        let c = rustev_core::compile_with(
            &def,
            &[probe.inner_descriptor()],
            std::slice::from_ref(&cal),
            &unlimited(),
        )
        .unwrap();
        (c, vec![cal])
    };
    let (c, cals) = without_priority(&s.probe);
    let changed = |config: &EvaluatorConfig| {
        let e = evaluate(&Inputs {
            manifest: &s.manifest,
            split: Split::FinalTest,
            config,
            adapter: &Support,
            bundles: &inputs_of(&s.bundles),
            resolver: &NoExternal,
            replay: &config_for(&scope()),
            candidate: Some(rustev_eval::report::Candidate {
                plan: &c,
                calibrations: &cals,
            }),
        })
        .unwrap();
        count(&e.detail, "candidate_outcome_change").0
    };
    // s-01 moves from billing-priority to billing: the queue key changes.
    assert_eq!(changed(&s.config), 1);
    // With agreement on the action alone, nothing changed.
    let mut action_only = s.config.clone();
    action_only.agreement.params.clear();
    assert_eq!(changed(&action_only), 0);
    // The same plan changes nothing.
    let (same, same_cals) = candidate_with("1.5", &s.probe);
    let e = run(
        &s,
        Some(rustev_eval::report::Candidate {
            plan: &same,
            calibrations: &same_cals,
        }),
    );
    assert_eq!(count(&e.detail, "candidate_outcome_change").0, 0);
}

#[tokio::test(flavor = "current_thread")]
async fn reliability_is_reported_per_declared_subgroup() {
    let s = support_run().await;
    let e = run(&s, None);
    let n_of = |g: &str| -> u64 {
        e.report
            .metrics
            .iter()
            .filter(|m| {
                m.name.starts_with(&format!("reliability/{g}/")) && m.name.ends_with("/accuracy")
            })
            .map(|m| match m.value {
                MetricValue::Measured { n, .. } => n,
                MetricValue::Unknown { .. } => 0,
            })
            .sum()
    };
    // Scored: s-01, s-06 (pro); s-02, s-04 (free); s-03 (neither).
    assert_eq!(n_of("all"), 5);
    assert_eq!(n_of("pro"), 2);
    assert_eq!(n_of("free"), 2);
}

/// Rewrite the retained run's timing, re-digested so it stays intact.
fn retime(b: &mut ReplayBundle, queued: u64, elapsed: u64) {
    rewrite_run(b, |run| {
        run.timing.queued_ms = queued;
        run.timing.elapsed_ms = elapsed;
    });
}

/// Edit the retained run, re-digested so it stays intact.
fn rewrite_run(b: &mut ReplayBundle, edit: impl FnOnce(&mut rustev_contract::run::RunRecord)) {
    let rustev_contract::retention::Retention::Retained { bytes, .. } = &b.run.retention else {
        return;
    };
    let mut run = rustev_contract::run::RunRecord::parse(bytes.as_bytes()).unwrap();
    edit(&mut run);
    let raw = run.record_canonical().unwrap();
    let digest = rustev_contract::ids::ContentDigest::parse(
        &rustev_contract::canonical::tagged_digest(schema::RUN, &raw),
    )
    .unwrap();
    let expires_at_ms = b.run.retention.expires_at();
    b.run.retention = rustev_contract::retention::Retention::Retained {
        bytes: String::from_utf8(raw).unwrap(),
        digest,
        expires_at_ms,
    };
}

#[tokio::test(flavor = "current_thread")]
async fn latency_excludes_queueing_and_mixed_plans_are_refused() {
    let s = support_run().await;
    // Rewrite every retained run's timing: queued 5, elapsed 12 + i.
    let mut timed = s.bundles.clone();
    for (i, b) in timed.values_mut().enumerate() {
        retime(b, 5, 12 + i as u64);
    }
    let e = evaluate(&Inputs {
        manifest: &s.manifest,
        split: Split::FinalTest,
        config: &s.config,
        adapter: &Support,
        bundles: &inputs_of(&timed),
        resolver: &NoExternal,
        replay: &config_for(&scope()),
        candidate: None,
    })
    .unwrap();
    // Bundles are keyed in id order: k-01..k-04 take i = 0..3, so the six
    // comparable cases s-01..s-06 have service times 16-5 .. 21-5, that is
    // 11..16; the nearest-rank median of six is the 3rd, 13.
    assert_eq!(measured(&e, "latency_ms/p0.5"), 13.0);
    assert_eq!(measured(&e, "queue_ms/p0.5"), 5.0);
    // Queued longer than elapsed is no measurement, never zero (3.5.7).
    let mut odd = support_run_with(&s, timed);
    retime(odd.bundles.get_mut("s-01").unwrap(), 5, 4);
    let (e, cases) = with_cases(&odd, None);
    assert!(unknown_metric(&e, "latency_ms/p0.5").contains("more queueing"));
    assert_eq!(measured(&e, "queue_ms/p0.5"), 5.0);
    let latency = |id: &str| {
        let c = cases.cases.iter().find(|c| c.case == id).unwrap();
        c.measures["latency_ms/p0.5"].clone()
    };
    assert!(matches!(
        latency("s-01"),
        CaseMeasure::Unknown { reason } if reason.contains("more queueing")
    ));
    assert!(matches!(latency("s-02"), CaseMeasure::Sample { .. }));
    // A case retained from another plan makes the cohort mixed.
    let other = Probe::passing(support_rules());
    let cases = support_cases();
    let one: Vec<Case> = cases.into_iter().filter(|c| c.id == "s-03").collect();
    let o = other.clone();
    let foreign = bundles(
        &other,
        move || support_fixture(&[&o], &unlimited(), "2"),
        &one,
    )
    .await;
    let mut mixed = s.bundles.clone();
    mixed.extend(foreign);
    let r = evaluate(&Inputs {
        manifest: &s.manifest,
        split: Split::FinalTest,
        config: &s.config,
        adapter: &Support,
        bundles: &inputs_of(&mixed),
        resolver: &NoExternal,
        replay: &config_for(&scope()),
        candidate: None,
    });
    assert!(matches!(r, Err(rustev_eval::report::EvalError::MixedPlans)));
}

#[tokio::test(flavor = "current_thread")]
async fn a_swapped_case_outcome_fails_reconciliation() {
    let s = support_run().await;
    let d = run(&s, None).detail;
    let mut y = d.clone();
    let inc = y
        .cases
        .iter()
        .position(|c| c.outcome == "incomparable")
        .unwrap();
    y.cases[inc].outcome = "proposal:route_ticket;queue=\"billing\"".into();
    assert!(y.reconcile().is_err());
    // An outcome outside every category: only the per-case proposal count
    // can notice it.
    let mut z = d.clone();
    let prop = z
        .cases
        .iter()
        .position(|c| c.outcome.starts_with("proposal:"))
        .unwrap();
    z.cases[prop].outcome = "unrecorded".into();
    assert!(z.reconcile().is_err());
}

#[test]
fn every_configuration_refusal_is_its_own_case() {
    let base = config(&Support, &["queue"], Some("topic"));
    base.check().unwrap();
    let refused = |f: &dyn Fn(&mut EvaluatorConfig)| {
        let mut c = base.clone();
        f(&mut c);
        assert!(c.check().is_err());
    };
    refused(&|c| c.schema = "x".into());
    refused(&|c| c.reliability_bins = vec![dec("0.1"), dec("1")]);
    refused(&|c| c.reliability_bins = vec![dec("0"), dec("0.9")]);
    refused(&|c| c.reliability_bins = vec![dec("0"), dec("0.5"), dec("0.5"), dec("1")]);
    refused(&|c| c.latency_quantiles = vec![dec("0")]);
    refused(&|c| c.latency_quantiles = vec![dec("1.1")]);
    refused(&|c| c.latency_quantiles = vec![dec("0.9"), dec("0.5")]);
    refused(&|c| c.metrics.push(c.metrics[0].clone()));
    refused(&|c| c.subgroups.push("all".into()));
    refused(&|c| c.subgroups.push("pro".into()));
    refused(&|c| c.gates.push(c.gates[0].clone()));
    refused(&|c| c.gates[0].metric = "nosuch".into());
    refused(&|c| c.gates[0].metric = "nosuch/p0.5".into());
    refused(&|c| c.gates[0].tolerance = dec("-0.1"));
    refused(&|c| c.gates[0].min_comparable_coverage = dec("1.000000001"));
    refused(&|c| c.gates[0].min_labeled_coverage = dec("-1"));
    refused(&|c| c.temperature_grid = vec![dec("0")]);
    refused(&|c| c.temperature_grid = vec![dec("1000.000000001")]);
    refused(&|c| c.temperature_grid = vec![dec("2"), dec("1")]);
    refused(&|c| {
        c.temperature_grid = (1..=4097)
            .map(|i| rustev_contract::decimal::Decimal::from_units(i * 1_000_000))
            .collect()
    });
    // Negative controls at the bounds.
    let mut ok = base.clone();
    ok.gates[0].min_comparable_coverage = dec("1");
    ok.temperature_grid = (1..=4096)
        .map(|i| rustev_contract::decimal::Decimal::from_units(i * 1_000_000))
        .collect();
    ok.check().unwrap();
}

#[tokio::test(flavor = "current_thread")]
async fn coverage_minimums_bind_both_cohorts_and_their_own_series() {
    let s = support_run().await;
    let (sharp, cals) = candidate_with("0.5", &s.probe);
    let with = |min_c: &str, min_l: &str| {
        let mut c = s.config.clone();
        for g in &mut c.gates {
            if g.name == "labeled" {
                g.min_comparable_coverage = dec(min_c);
                g.min_labeled_coverage = dec(min_l);
            }
        }
        let ev = |cand: bool| {
            evaluate(&Inputs {
                manifest: &s.manifest,
                split: Split::FinalTest,
                config: &c,
                adapter: &Support,
                bundles: &inputs_of(&s.bundles),
                resolver: &NoExternal,
                replay: &config_for(&scope()),
                candidate: cand.then_some(rustev_eval::report::Candidate {
                    plan: &sharp,
                    calibrations: &cals,
                }),
            })
            .unwrap()
        };
        let g = c
            .gates
            .iter()
            .find(|g| g.name == "labeled")
            .unwrap()
            .clone();
        (g, ev(false), ev(true))
    };
    // Labeled coverage 0.8 meets 0.7 although comparable coverage (0.6)
    // does not: each minimum reads its own series.
    let (g, b, c) = with("0", "0.7");
    assert_eq!(
        count(&b.detail, "coverage").0 * 10,
        6 * count(&b.detail, "coverage").1
    );
    assert!(!matches!(
        evaluate_gate(&g, &b, &c),
        GateResult::Fail { .. }
    ));
    // A configuration swapped for another that declares the same gate is
    // not the report's.
    let (g, b, mut c) = with("0", "0");
    c.config.label_interpretation.push('!');
    assert!(matches!(
        evaluate_gate(&g, &b, &c),
        GateResult::Unknown { reason } if reason.contains("configuration")
    ));
    // The sharper candidate turns the escalation into a labeled proposal:
    // labeled coverage 4/5 for the baseline, 5/6 for the candidate. A 0.82
    // minimum fails the baseline alone, and that fails the gate.
    let (g, b, c) = with("0", "0.82");
    assert_eq!(count(&b.detail, "labeled_proposal_coverage").0, 4);
    assert_eq!(count(&c.detail, "labeled_proposal_coverage").0, 5);
    assert!(matches!(
        evaluate_gate(&g, &b, &c),
        GateResult::Fail { reason } if reason.contains("labeled coverage")
    ));
}

/// Parsed bundles as the evaluation's inputs (spec 015).
fn inputs_of(b: &BTreeMap<String, ReplayBundle>) -> BTreeMap<String, BundleInput> {
    b.iter()
        .map(|(k, v)| (k.clone(), v.clone().into()))
        .collect()
}

/// The support run's bundles with some cases replaced by load failures.
fn with_failures(s: &SupportRun, fail: &[(&str, BundleLoad)]) -> BTreeMap<String, BundleInput> {
    let mut m = inputs_of(&s.bundles);
    for (id, kind) in fail {
        assert!(m.contains_key(*id), "{id} has a bundle to replace");
        m.insert(id.to_string(), LoadFailure::new(*kind, "a note").into());
    }
    m
}

fn case_detail<'a>(d: &'a EvalDetail, id: &str) -> &'a rustev_eval::report::CaseDetail {
    d.cases.iter().find(|c| c.case == id).unwrap()
}

#[tokio::test(flavor = "current_thread")]
async fn an_unusable_bundle_is_incomparable_for_its_case_only() {
    let s = support_run().await;
    let bundles = with_failures(
        &s,
        &[
            ("s-02", BundleLoad::Corrupt),
            ("s-03", BundleLoad::Oversized),
            ("s-04", BundleLoad::Inaccessible),
        ],
    );
    let e = evaluate(&Inputs {
        manifest: &s.manifest,
        split: Split::FinalTest,
        config: &s.config,
        adapter: &Support,
        bundles: &bundles,
        resolver: &NoExternal,
        replay: &config_for(&scope()),
        candidate: None,
    })
    .unwrap();
    let d = &e.detail;
    d.reconcile().unwrap();
    // Inside the coverage denominator, counted under its own reason, beside
    // the reasons the unchanged cases already had.
    let (num, den, why) = count(d, "coverage");
    assert_eq!((num, den), (3, 10));
    assert_eq!(
        why,
        BTreeMap::from([
            ("diverged".to_string(), 1),
            ("incomparable:bundle-corrupt".to_string(), 1),
            ("incomparable:bundle-inaccessible".to_string(), 1),
            ("incomparable:bundle-missing".to_string(), 1),
            ("incomparable:bundle-oversized".to_string(), 1),
            ("incomparable:expired".to_string(), 1),
            ("incomparable:missing".to_string(), 1),
        ])
    );
    for (id, code) in [
        ("s-02", "bundle-corrupt"),
        ("s-03", "bundle-oversized"),
        ("s-04", "bundle-inaccessible"),
    ] {
        let c = case_detail(d, id);
        assert_eq!(c.outcome, "incomparable");
        assert_eq!(c.reason.as_deref(), Some(code));
        assert_eq!(c.scope, None, "no scope from unusable bytes");
    }
    // Excluded from every quality metric: only comparable cases are scored.
    assert_eq!(count(d, "acceptance_coverage").1, 3);
    assert_eq!(count(d, "probability_scored").1, 3);
    // The other cases are evaluated as before.
    assert_eq!(
        case_detail(d, "s-01").outcome,
        case_detail(&run(&s, None).detail, "s-01").outcome
    );
}

#[tokio::test(flavor = "current_thread")]
async fn a_candidate_over_an_unusable_bundle_is_incomparable() {
    let s = support_run().await;
    let base = run(&s, None);
    let (sharp, cals) = candidate_with("0.5", &s.probe);
    let bundles = with_failures(&s, &[("s-02", BundleLoad::Corrupt)]);
    let cand = evaluate(&Inputs {
        manifest: &s.manifest,
        split: Split::FinalTest,
        config: &s.config,
        adapter: &Support,
        bundles: &bundles,
        resolver: &NoExternal,
        replay: &config_for(&scope()),
        candidate: Some(rustev_eval::report::Candidate {
            plan: &sharp,
            calibrations: &cals,
        }),
    })
    .unwrap();
    cand.detail.reconcile().unwrap();
    let c = case_detail(&cand.detail, "s-02");
    assert_eq!(c.outcome, "incomparable");
    assert_eq!(c.reason.as_deref(), Some("bundle-corrupt"));
    // Never reused, never agreement: out of the outcome-change cohort.
    assert_eq!(count(&cand.detail, "candidate_outcome_change").1, 5);
    assert_eq!(
        count(&cand.detail, "coverage").0,
        count(&base.detail, "coverage").0 - 1
    );
}

#[tokio::test(flavor = "current_thread")]
async fn unusable_bundles_fail_the_coverage_gate_and_never_pass_it() {
    let s = support_run().await;
    let (sharp, cals) = candidate_with("0.5", &s.probe);
    let loaded: Vec<String> = s
        .manifest
        .split(Split::FinalTest)
        .map(|c| c.id.clone())
        .filter(|id| s.bundles.contains_key(id))
        .collect();
    let replay = config_for(&scope());
    let with = |keep: Option<&str>| {
        let fail: Vec<(&str, BundleLoad)> = loaded
            .iter()
            .filter(|id| Some(id.as_str()) != keep)
            .map(|id| (id.as_str(), BundleLoad::Corrupt))
            .collect();
        with_failures(&s, &fail)
    };
    let eval = |bundles: &BTreeMap<String, BundleInput>, candidate| {
        evaluate(&Inputs {
            manifest: &s.manifest,
            split: Split::FinalTest,
            config: &s.config,
            adapter: &Support,
            bundles,
            resolver: &NoExternal,
            replay: &replay,
            candidate,
        })
    };
    let cand_of = || {
        Some(rustev_eval::report::Candidate {
            plan: &sharp,
            calibrations: &cals,
        })
    };
    // Both sides read the same damaged bundles: one usable case of ten is
    // below the gate's minimum comparable coverage.
    let one = with(Some("s-01"));
    let base = eval(&one, None).unwrap();
    let cand = eval(&one, cand_of()).unwrap();
    assert_eq!(count(&cand.detail, "coverage").0, 1);
    let g = s.config.gates.iter().find(|g| g.name == "error").unwrap();
    assert!(matches!(
        evaluate_gate(g, &base, &cand),
        GateResult::Fail { reason } if reason.contains("comparable coverage")
    ));
    // Every bundle of the split unusable: quality metrics are unknown and
    // the gate fails on coverage.
    let none = with(None);
    let base = eval(&none, None).unwrap();
    let cand = eval(&none, cand_of()).unwrap();
    assert_eq!(count(&cand.detail, "coverage").0, 0);
    unknown_metric(&cand, "error_among_accepted");
    unknown_metric(&base, "error_among_accepted");
    assert!(matches!(
        evaluate_gate(g, &base, &cand),
        GateResult::Fail { reason } if reason.contains("comparable coverage")
    ));
    // A baseline names its plan from a usable bundle; with none at all it
    // refuses, as it does when every bundle is absent, and reports nothing.
    let only_split: BTreeMap<String, BundleInput> = none
        .into_iter()
        .filter(|(id, _)| loaded.contains(id))
        .collect();
    assert!(matches!(
        eval(&only_split, None),
        Err(rustev_eval::report::EvalError::EmptySplit)
    ));
}

/// An adapter with Support's rules that states them as opaque.
struct OpaqueSupport;

impl TaskAdapter for OpaqueSupport {
    fn adapter(&self) -> AdapterRef {
        Support.adapter()
    }
    fn rules(&self) -> AdapterRules {
        AdapterRules::Opaque
    }
    fn check_label(&self, label: &str) -> Result<(), String> {
        Support.check_label(label)
    }
    fn correct(&self, action: &str, params: &BTreeMap<String, OutValue>, label: &str) -> bool {
        Support.correct(action, params, label)
    }
}

fn eval_with(
    s: &SupportRun,
    config: &EvaluatorConfig,
    adapter: &dyn TaskAdapter,
    candidate: Option<rustev_eval::report::Candidate<'_>>,
) -> Result<Evaluated, rustev_eval::report::EvalError> {
    evaluate(&Inputs {
        manifest: &s.manifest,
        split: Split::FinalTest,
        config,
        adapter,
        bundles: &inputs_of(&s.bundles),
        resolver: &NoExternal,
        replay: &config_for(&scope()),
        candidate,
    })
}

#[tokio::test(flavor = "current_thread")]
async fn gates_need_bound_equal_adapter_rules() {
    let s = support_run().await;
    let (sharp, cals) = candidate_with("0.5", &s.probe);
    let cand_of = || {
        Some(rustev_eval::report::Candidate {
            plan: &sharp,
            calibrations: &cals,
        })
    };
    let g = s.config.gates.iter().find(|g| g.name == "error").unwrap();
    let pair = |config: &EvaluatorConfig, adapter: &dyn TaskAdapter| {
        (
            eval_with(&s, config, adapter, None).unwrap(),
            eval_with(&s, config, adapter, cand_of()).unwrap(),
        )
    };
    let (base, cand) = pair(&s.config, &Support);
    assert_eq!(evaluate_gate(g, &base, &cand), GateResult::Pass);

    // Opaque rules: reports are produced, the gate is unknown.
    let mut opaque = s.config.clone();
    opaque.adapter.rules = Some(AdapterRules::Opaque);
    let (ob, oc) = pair(&opaque, &OpaqueSupport);
    assert!(matches!(
        evaluate_gate(g, &ob, &oc),
        GateResult::Unknown { reason } if reason.contains("baseline's task adapter rules are unbound")
    ));
    assert!(matches!(
        evaluate_gate(g, &base, &oc),
        GateResult::Unknown { reason } if reason.contains("candidate's task adapter rules are unbound")
    ));
    // Only the baseline unbound: that side is named (3.3).
    assert!(matches!(
        evaluate_gate(g, &ob, &cand),
        GateResult::Unknown { reason } if reason.contains("baseline's task adapter rules are unbound")
    ));

    // A rule change alone changes the identity, and the gate names it.
    let mut changed = s.config.clone();
    changed.adapter.rules = Some(AdapterRules::Bound(rules_digest("support-routing rules 2")));
    assert_ne!(changed.id().unwrap(), s.config.id().unwrap());
    struct Changed;
    impl TaskAdapter for Changed {
        fn adapter(&self) -> AdapterRef {
            Support.adapter()
        }
        fn rules(&self) -> AdapterRules {
            AdapterRules::Bound(rules_digest("support-routing rules 2"))
        }
        fn check_label(&self, label: &str) -> Result<(), String> {
            Support.check_label(label)
        }
        fn correct(&self, action: &str, params: &BTreeMap<String, OutValue>, label: &str) -> bool {
            Support.correct(action, params, label)
        }
    }
    let cc = eval_with(&s, &changed, &Changed, cand_of()).unwrap();
    assert!(matches!(
        evaluate_gate(g, &base, &cc),
        GateResult::Unknown { reason } if reason.contains("rules differ")
    ));

    // A configuration binding other rules than the adapter's is refused
    // before any case.
    assert!(matches!(
        eval_with(&s, &changed, &Support, None),
        Err(rustev_eval::report::EvalError::Adapter)
    ));

    // Version 1: evaluable as supplied, identity unchanged, gate unknown.
    let mut v1 = s.config.clone();
    v1.schema = rustev_eval::config::EVALUATOR_CONFIG.into();
    v1.adapter.rules = None;
    let bytes = v1.canonical().unwrap();
    assert!(!String::from_utf8_lossy(&bytes).contains("rules"));
    assert_eq!(
        v1.id().unwrap().to_string(),
        rustev_contract::canonical::tagged_digest(rustev_eval::config::EVALUATOR_CONFIG, &bytes)
    );
    assert_eq!(EvaluatorConfig::parse(&bytes).unwrap(), v1);
    let (vb, vc) = pair(&v1, &Support);
    assert_eq!(vb.config.canonical().unwrap(), bytes);
    assert_eq!(vb.report.evaluator_config, v1.id().unwrap());
    assert!(matches!(
        evaluate_gate(g, &vb, &vc),
        GateResult::Unknown { reason } if reason.contains("unbound")
    ));
    // A version 1 document naming rules, or a version 2 without, is refused.
    let mut bad = v1.clone();
    bad.adapter.rules = Some(Support.rules());
    assert!(bad.check().is_err());
    let mut bad = s.config.clone();
    bad.adapter.rules = None;
    assert!(bad.check().is_err());
}

/// Support's rules and correctness under another name or version.
struct Renamed(&'static str, &'static str);

impl TaskAdapter for Renamed {
    fn adapter(&self) -> AdapterRef {
        AdapterRef {
            name: self.0.into(),
            version: self.1.into(),
        }
    }
    fn rules(&self) -> AdapterRules {
        Support.rules()
    }
    fn check_label(&self, label: &str) -> Result<(), String> {
        Support.check_label(label)
    }
    fn correct(&self, action: &str, params: &BTreeMap<String, OutValue>, label: &str) -> bool {
        Support.correct(action, params, label)
    }
}

/// Spec 014, 3.2.2: a configuration naming another adapter or version than
/// the supplied one is refused even when the rules are equal. Version 1 has
/// no rules, so the name and version are all it can check.
#[tokio::test(flavor = "current_thread")]
async fn another_adapter_name_or_version_is_refused_in_either_configuration() {
    let s = support_run().await;
    let mut v1 = s.config.clone();
    v1.schema = rustev_eval::config::EVALUATOR_CONFIG.into();
    v1.adapter.rules = None;
    for config in [&s.config, &v1] {
        assert!(eval_with(&s, config, &Renamed("support-routing", "1"), None).is_ok());
        for (name, version) in [("support-routing", "2"), ("support-routing-b", "1")] {
            assert!(
                matches!(
                    eval_with(&s, config, &Renamed(name, version), None),
                    Err(rustev_eval::report::EvalError::Adapter)
                ),
                "{} with {name} {version}",
                config.schema
            );
        }
    }
}

/// Spec 014, 3.2.3 and 3.3: stored version 1 configurations are unbound for
/// a gate, even when they carry bound, equal rules and everything else about
/// the reports agrees.
#[tokio::test(flavor = "current_thread")]
async fn rules_inside_a_version_1_configuration_never_satisfy_a_gate() {
    let s = support_run().await;
    let (sharp, cals) = candidate_with("0.5", &s.probe);
    let g = s.config.gates.iter().find(|g| g.name == "error").unwrap();
    let base = eval_with(&s, &s.config, &Support, None).unwrap();
    let candidate = rustev_eval::report::Candidate {
        plan: &sharp,
        calibrations: &cals,
    };
    let cand = eval_with(&s, &s.config, &Support, Some(candidate)).unwrap();
    assert_eq!(evaluate_gate(g, &base, &cand), GateResult::Pass);
    let as_v1 = |e: &Evaluated| {
        let mut e = e.clone();
        e.config.schema = rustev_eval::config::EVALUATOR_CONFIG.into();
        e.report.evaluator_config = e.config.id().unwrap();
        e.detail.config = e.report.evaluator_config.clone();
        e.detail.report = e.report.record_digest().unwrap();
        e
    };
    let (base, cand) = (as_v1(&base), as_v1(&cand));
    assert!(matches!(
        base.config.adapter.rules,
        Some(AdapterRules::Bound(_))
    ));
    assert_eq!(
        evaluate_gate(g, &base, &cand),
        GateResult::Unknown {
            reason: "the baseline's task adapter rules are unbound".into()
        }
    );
}

fn with_cases(
    s: &SupportRun,
    candidate: Option<rustev_eval::report::Candidate<'_>>,
) -> (Evaluated, EvalCases) {
    evaluate_with_cases(
        &Inputs {
            manifest: &s.manifest,
            split: Split::FinalTest,
            config: &s.config,
            adapter: &Support,
            bundles: &inputs_of(&s.bundles),
            resolver: &NoExternal,
            replay: &config_for(&scope()),
            candidate,
        },
        None,
    )
    .unwrap()
}

/// Spec 029, 3.2 and 3.15.1: the case measures reproduce the report bit
/// for bit, and asking for them changes no byte of the report or detail.
#[tokio::test(flavor = "current_thread")]
async fn case_measures_reproduce_the_report_and_change_none_of_its_bytes() {
    let s = support_run().await;
    let base = run(&s, None);
    let (e, cases) = with_cases(&s, None);
    assert_eq!(
        e.report.record_canonical().unwrap(),
        base.report.record_canonical().unwrap()
    );
    assert_eq!(
        e.detail.record_canonical().unwrap(),
        base.detail.record_canonical().unwrap()
    );
    assert_eq!(cases.report, base.report.record_digest().unwrap());
    assert_eq!(cases.cases.len(), base.detail.cases.len());
    reconcile(&e, &cases).unwrap();
    // The document round-trips through its record canonical form.
    let bytes = cases.record_canonical().unwrap();
    let parsed = EvalCases::parse(&bytes).unwrap();
    assert_eq!(parsed, cases);
    assert_eq!(
        parsed.record_digest().unwrap(),
        cases.record_digest().unwrap()
    );
    // Every case has a coverage measure; comparable cases name their run.
    for (c, d) in cases.cases.iter().zip(&base.detail.cases) {
        let comparable = !matches!(d.outcome.as_str(), "incomparable" | "diverged");
        assert_eq!(
            c.measures["coverage"],
            CaseMeasure::Count {
                num: u64::from(comparable),
                den: 1
            }
        );
        assert_eq!(c.run.is_some(), comparable, "{}", c.case);
        assert_eq!(c.top_k, None);
        assert!(
            c.measures.keys().all(|m| form_of(m).is_some()),
            "{:?}",
            c.measures.keys()
        );
    }
    // The baseline measures latency per comparable case.
    assert!(
        cases
            .cases
            .iter()
            .any(|c| c.measures.contains_key("latency_ms/p0.5"))
    );
    assert!(
        cases
            .cases
            .iter()
            .any(|c| c.measures.contains_key("mean_log_loss"))
    );
    assert!(
        cases
            .cases
            .iter()
            .any(|c| c.measures.contains_key("reliability/pro/2/accuracy")
                || c.measures.contains_key("reliability/pro/1/accuracy")
                || c.measures.contains_key("reliability/pro/0/accuracy"))
    );
}

#[tokio::test(flavor = "current_thread")]
async fn a_candidates_case_measures_carry_no_latency_and_count_outcome_changes() {
    let s = support_run().await;
    let (sharp, cals) = candidate_with("0.5", &s.probe);
    let cand = rustev_eval::report::Candidate {
        plan: &sharp,
        calibrations: &cals,
    };
    let plain = run(&s, Some(cand));
    let (e, cases) = with_cases(&s, Some(cand));
    assert_eq!(e.report, plain.report);
    reconcile(&e, &cases).unwrap();
    assert!(cases.cases.iter().all(|c| {
        !c.measures
            .keys()
            .any(|m| m.starts_with("latency_ms/") || m.starts_with("queue_ms/"))
    }));
    let changes = cases
        .cases
        .iter()
        .filter(|c| c.measures.contains_key("candidate_outcome_change"))
        .count() as u64;
    assert_eq!(changes, count(&e.detail, "candidate_outcome_change").1);
}

/// Spec 029, 3.2.6 and section 5: measures that do not reproduce the
/// report are refused.
#[tokio::test(flavor = "current_thread")]
async fn case_measures_that_do_not_reproduce_the_report_are_refused() {
    let s = support_run().await;
    let (e, cases) = with_cases(&s, None);
    let first_comparable = cases.cases.iter().position(|c| c.run.is_some()).unwrap();
    let tamper = |f: &dyn Fn(&mut EvalCases)| {
        let mut x = cases.clone();
        f(&mut x);
        reconcile(&e, &x)
    };
    // A count flipped: coverage no longer reproduces.
    assert!(
        tamper(&|x| {
            x.cases[first_comparable]
                .measures
                .insert("coverage".into(), CaseMeasure::Count { num: 0, den: 1 });
        })
        .is_err()
    );
    // A mean changed.
    let scored = cases
        .cases
        .iter()
        .position(|c| c.measures.contains_key("mean_log_loss"))
        .unwrap();
    assert!(
        tamper(&|x| {
            if let Some(CaseMeasure::Mean { num, .. }) =
                x.cases[scored].measures.get_mut("mean_log_loss")
            {
                *num += 0.25;
            }
        })
        .is_err()
    );
    // An unknown contribution where the report measured a value.
    assert!(
        tamper(&|x| {
            x.cases[scored].measures.insert(
                "mean_log_loss".into(),
                CaseMeasure::Unknown {
                    reason: "SYNTHETIC".into(),
                },
            );
        })
        .is_err()
    );
    // A dropped measure, a measure for an unreported metric, a total.
    assert!(
        tamper(&|x| {
            x.cases[first_comparable]
                .measures
                .remove("acceptance_coverage");
        })
        .is_err()
    );
    assert!(
        tamper(&|x| {
            x.cases[0].measures.insert(
                "candidate_outcome_change".into(),
                CaseMeasure::Count { num: 0, den: 1 },
            );
        })
        .is_err()
    );
    assert!(
        tamper(&|x| {
            x.cases[0].measures.insert(
                "cost_observed_units".into(),
                CaseMeasure::Mean { num: 1.0, den: 1 },
            );
        })
        .is_err()
    );
    // Another report, another case order, another outcome.
    let other =
        rustev_contract::ids::ContentDigest::parse(&format!("sha256:{}", "0".repeat(64))).unwrap();
    assert!(tamper(&|x| x.report = other.clone()).is_err());
    assert!(tamper(&|x| x.cases.swap(0, 1)).is_err());
    assert!(tamper(&|x| x.cases[0].outcome = "abstention:escalation".into()).is_err());
    assert!(
        tamper(&|x| {
            x.cases.pop();
        })
        .is_err()
    );
    reconcile(&e, &cases).unwrap();
    // Runs that do not list the same cases in the same order are refused,
    // never truncated or padded, whichever run comes first.
    let mut shorter = cases.clone();
    shorter.cases.pop();
    let mut swapped = cases.clone();
    swapped.cases.swap(0, 1);
    for runs in [[&cases, &shorter], [&shorter, &cases], [&cases, &swapped]] {
        let err = metric_cases("coverage", Form::CountRatio, &runs).unwrap_err();
        assert!(err.starts_with("mixed-runs"), "{err}");
    }
    let both = metric_cases("coverage", Form::CountRatio, &[&cases, &cases]).unwrap();
    assert_eq!(both.cases.len(), cases.cases.len());
    assert!(both.cases.iter().all(|c| c.len() == 2));
}

fn repeat_config(rule: serde_json::Value, slices: serde_json::Value) -> RepeatConfig {
    let v = json!({
        "schema": "rustev.repeat-config/1",
        "bootstrap": { "method": "percentile-cluster/1",
                       "prng": "xoshiro256starstar-splitmix64/1",
                       "level": "0.9", "resamples": 1000, "seed": "29" },
        "noise": { "rule": rule, "floor": "0", "overrides": {} },
        "slices": slices,
        "stability_metrics": ["coverage", "acceptance_coverage"],
        "top_k": null
    });
    RepeatConfig::parse(v.to_string().as_bytes()).unwrap()
}

fn evaluated_with(
    s: &SupportRun,
    bundles: &BTreeMap<String, ReplayBundle>,
    candidate: Option<rustev_eval::report::Candidate<'_>>,
) -> (Evaluated, EvalCases) {
    evaluate_with_cases(
        &Inputs {
            manifest: &s.manifest,
            split: Split::FinalTest,
            config: &s.config,
            adapter: &Support,
            bundles: &inputs_of(bundles),
            resolver: &NoExternal,
            replay: &config_for(&scope()),
            candidate,
        },
        None,
    )
    .unwrap()
}

fn repeat_of(
    s: &SupportRun,
    source: Source,
    config: &RepeatConfig,
    sets: &[(Evaluated, EvalCases)],
) -> Result<RepeatReport, RepeatError> {
    let runs: Vec<Run<'_>> = sets
        .iter()
        .map(|(e, c)| Run {
            evaluated: e,
            cases: c,
        })
        .collect();
    repeat(&RepeatInputs {
        source,
        config,
        manifest: &s.manifest,
        runs: &runs,
    })
}

fn cohort<'a>(r: &'a RepeatReport, name: &str) -> &'a CohortReport {
    r.cohorts.iter().find(|c| c.name == name).unwrap()
}

fn metric_of<'a>(c: &'a CohortReport, name: &str) -> &'a MetricReport {
    c.metrics.iter().find(|m| m.name == name).unwrap()
}

/// Spec 029, 3.1.2, 3.5.3 and 3.6: a replay set reproduces its runs, has a
/// zero `k_sd` band from deterministic replay, and reports every slice.
#[tokio::test(flavor = "current_thread")]
async fn a_replay_set_has_a_deterministic_band_and_reports_its_slices() {
    let s = support_run().await;
    let one = evaluated_with(&s, &s.bundles, None);
    let config = repeat_config(
        json!({ "k_sd": { "k": "2" } }),
        json!([{ "name": "pro", "min_cases": 1 }, { "name": "free", "min_cases": 1000 }]),
    );
    let r = repeat_of(
        &s,
        Source::Replay,
        &config,
        &[one.clone(), one.clone(), one.clone()],
    )
    .unwrap();
    assert_eq!(r.runs.len(), 3);
    assert_eq!(r.split_role, SplitRole::HeldOut);
    assert!(
        matches!(r.held_out, Some(HeldOut::Unknown { .. })),
        "no ledger: unknown, never zero"
    );
    assert_eq!(r.repeat_config, config.id().unwrap());
    // Distinct run seeds, from the configuration's seed.
    let seeds: BTreeSet<&str> = r.runs.iter().map(|x| x.seed.as_str()).collect();
    assert_eq!(seeds.len(), 3);
    let all = cohort(&r, "all");
    assert_eq!(all.status, CohortStatus::Reported);
    let cov = metric_of(all, "coverage");
    let (num, den, _) = count(&one.0.detail, "coverage");
    assert_eq!(cov.pooled, FigureDoc::Value(num as f64 / den as f64));
    assert_eq!(cov.sd, FigureDoc::Value(0.0));
    assert_eq!(
        cov.band,
        BandDoc::Value {
            value: 0.0,
            basis: BasisDoc::DeterministicReplay
        }
    );
    assert!(matches!(cov.interval, IntervalDoc::Bounds { .. }));
    // The stable cohort is the comparable cases.
    assert_eq!(r.stable_cohort.len() as u64, num);
    // A total has across-run statistics only.
    let total = metric_of(all, "cost_unknown_attempts");
    assert_eq!(
        total.pooled,
        FigureDoc::Unknown("not-case-decomposable".into())
    );
    assert!(
        matches!(&total.interval, IntervalDoc::Unknown { reason, .. } if reason == "not-case-decomposable")
    );
    // Brier: across-run statistics only (D-029-1).
    assert!(matches!(
        metric_of(all, "brier").pooled,
        FigureDoc::Unknown(_)
    ));
    // Latency and cost are the evaluated plan's own observations.
    assert_eq!(
        metric_of(all, "latency_ms/p0.5").observation,
        Some(Observation::Candidate)
    );
    assert_eq!(metric_of(all, "coverage").observation, None);
    // cost_per_1000 is unknown: the configuration does not declare units
    // comparable, and unknown cost is never zero.
    assert!(matches!(
        metric_of(all, "cost_per_1000/observed").pooled,
        FigureDoc::Unknown(_)
    ));
    // A slice with enough stable cases is reported with its own figures; a
    // slice below its minimum is unknown throughout.
    let pro = cohort(&r, "pro");
    assert_eq!(pro.status, CohortStatus::Reported);
    assert!(pro.cases < all.cases);
    let free = cohort(&r, "free");
    assert_eq!(free.status, CohortStatus::BelowMinimum);
    assert!(
        free.metrics
            .iter()
            .all(|m| m.pooled == FigureDoc::Unknown("below_minimum".into())
                && m.band == BandDoc::Unknown("below_minimum".into()))
    );
    // The document round-trips and its digest is stable.
    let bytes = r.record_canonical().unwrap();
    let parsed = RepeatReport::parse(&bytes).unwrap();
    assert_eq!(parsed, r);
    assert_eq!(parsed.record_digest().unwrap(), r.record_digest().unwrap());
    // Deterministic: the same inputs give the same bytes.
    let again = repeat_of(
        &s,
        Source::Replay,
        &config,
        &[one.clone(), one.clone(), one],
    )
    .unwrap();
    assert_eq!(again.record_canonical().unwrap(), bytes);
}

/// Spec 029, 3.1.2, 3.1.3, 3.5.2 and section 5: captured sets vary, keep
/// per-run outcomes, and narrow the stable cohort; one captured run has an
/// unknown `k_sd` band; replay runs that differ are refused.
#[tokio::test(flavor = "current_thread")]
async fn captured_sets_vary_and_differing_replays_are_refused() {
    let s = support_run().await;
    let full = evaluated_with(&s, &s.bundles, None);
    let mut fewer = s.bundles.clone();
    // A case comparable in the full run loses its bundle in the second.
    let dropped = full
        .1
        .cases
        .iter()
        .find(|c| c.run.is_some())
        .unwrap()
        .case
        .clone();
    fewer.remove(&dropped);
    let partial = evaluated_with(&s, &fewer, None);
    let config = repeat_config(json!({ "k_sd": { "k": "2" } }), json!([]));
    let r = repeat_of(
        &s,
        Source::Captured,
        &config,
        &[full.clone(), partial.clone()],
    )
    .unwrap();
    assert!(!r.stable_cohort.contains(&dropped));
    let all = cohort(&r, "all");
    let cov = metric_of(all, "coverage");
    assert!(
        matches!(cov.band, BandDoc::Value { basis: BasisDoc::KSd, value } if value > 0.0),
        "{cov:?}"
    );
    assert!(matches!(&cov.runs[..], [FigureDoc::Value(a), FigureDoc::Value(b)] if a > b));
    // One captured run: the band is unknown, never zero (3.5.2).
    let one = repeat_of(&s, Source::Captured, &config, std::slice::from_ref(&full)).unwrap();
    let cov = metric_of(cohort(&one, "all"), "coverage");
    assert!(matches!(&cov.band, BandDoc::Unknown(_)), "{:?}", cov.band);
    assert!(matches!(&cov.sd, FigureDoc::Unknown(_)));
    // Replay of the same retained bundles must reproduce: refused otherwise.
    let err = repeat_of(&s, Source::Replay, &config, &[full.clone(), partial]).unwrap_err();
    assert_eq!(err.code(), "not-reproducible");
    // Live execution now supplies repeat sets (spec 043).
    let live = repeat_of(&s, Source::Live, &config, std::slice::from_ref(&full)).unwrap();
    assert_eq!(live.source, Source::Live);
    // N outside 1 to 64.
    assert_eq!(
        repeat_of(&s, Source::Captured, &config, &[]).unwrap_err(),
        RepeatError::Runs(0)
    );
    let many = vec![full.clone(); 65];
    assert_eq!(
        repeat_of(&s, Source::Captured, &config, &many).unwrap_err(),
        RepeatError::Runs(65)
    );
}

/// Spec 029, 3.1.3, 3.2.6, 3.3.1 and 3.11.2: mixed runs, unreconciled
/// measures and unreported stability metrics are refused; a candidate's
/// latency and cost are historical.
#[tokio::test(flavor = "current_thread")]
async fn mixed_runs_and_unreconciled_measures_are_refused() {
    let s = support_run().await;
    let base = evaluated_with(&s, &s.bundles, None);
    let (sharp, cals) = candidate_with("0.5", &s.probe);
    let cand = evaluated_with(
        &s,
        &s.bundles,
        Some(rustev_eval::report::Candidate {
            plan: &sharp,
            calibrations: &cals,
        }),
    );
    let config = repeat_config(json!("interval_width"), json!([]));
    let err = repeat_of(&s, Source::Captured, &config, &[base.clone(), cand.clone()]).unwrap_err();
    assert_eq!(err.code(), "mixed-runs");
    let mut tampered = base.clone();
    tampered.1.cases[0]
        .measures
        .insert("coverage".into(), CaseMeasure::Count { num: 0, den: 1 });
    let err = repeat_of(&s, Source::Captured, &config, &[base.clone(), tampered]).unwrap_err();
    assert_eq!(err.code(), "reconcile");
    // A stability metric the configuration does not report is refused.
    let mut v = serde_json::to_value(&config).unwrap();
    v["stability_metrics"] = json!(["rubric_score"]);
    let unreported = RepeatConfig::parse(v.to_string().as_bytes()).unwrap();
    let err = repeat_of(
        &s,
        Source::Captured,
        &unreported,
        std::slice::from_ref(&base),
    )
    .unwrap_err();
    assert_eq!(err.code(), "repeat-config");
    // A candidate set: latency and cost observations are historical.
    let r = repeat_of(&s, Source::Captured, &config, &[cand.clone(), cand]).unwrap();
    assert!(r.candidate);
    let all = cohort(&r, "all");
    assert_eq!(
        metric_of(all, "latency_ms/p0.95").observation,
        Some(Observation::Historical)
    );
    for m in [
        "cost_observed_units",
        "cost_unknown_attempts",
        "cost_liability_units",
    ] {
        assert_eq!(
            metric_of(all, m).observation,
            Some(Observation::Historical),
            "{m}"
        );
    }
    assert_eq!(metric_of(all, "error_among_accepted").observation, None);
    assert_eq!(
        metric_of(all, "cost_per_1000/observed").observation,
        Some(Observation::Historical)
    );
    assert!(matches!(
        metric_of(all, "cost_per_1000/observed").pooled,
        FigureDoc::Unknown(_)
    ));
    // interval_width bands follow the interval.
    let cov = metric_of(all, "coverage");
    match (&cov.interval, &cov.band) {
        (
            IntervalDoc::Bounds { lower, upper },
            BandDoc::Value {
                value,
                basis: BasisDoc::IntervalWidth,
            },
        ) => {
            assert_eq!(*value, upper - lower)
        }
        (
            IntervalDoc::Bounds { .. },
            BandDoc::Value {
                basis: BasisDoc::Floor,
                ..
            },
        ) => {}
        other => panic!("{other:?}"),
    }
}

/// Spec 029, 3.2.5 and 3.11.2: with cost units declared comparable, a
/// baseline's cases carry known cost per 1000, and a candidate's carry none
/// even when the historical runs' costs are all known.
#[tokio::test(flavor = "current_thread")]
async fn cost_per_1000_is_measured_for_a_baseline_and_never_for_a_candidate() {
    let mut s = support_run().await;
    s.config.cost_units_comparable = true;
    let base = evaluated_with(&s, &s.bundles, None);
    let observed: Vec<&CaseMeasure> = base
        .1
        .cases
        .iter()
        .filter_map(|c| c.measures.get("cost_per_1000/observed"))
        .collect();
    assert!(!observed.is_empty());
    assert!(
        observed
            .iter()
            .any(|m| matches!(m, CaseMeasure::Mean { .. }))
    );
    let (sharp, cals) = candidate_with("0.5", &s.probe);
    let cand = evaluated_with(
        &s,
        &s.bundles,
        Some(rustev_eval::report::Candidate {
            plan: &sharp,
            calibrations: &cals,
        }),
    );
    assert!(
        cand.1
            .cases
            .iter()
            .all(|c| !c.measures.keys().any(|m| m.starts_with("cost_per_1000/")))
    );
    let config = repeat_config(json!({ "k_sd": { "k": "2" } }), json!([]));
    let r = repeat_of(&s, Source::Captured, &config, &[cand.clone(), cand]).unwrap();
    let m = metric_of(cohort(&r, "all"), "cost_per_1000/observed");
    assert_eq!(m.observation, Some(Observation::Historical));
    assert!(matches!(m.pooled, FigureDoc::Unknown(_)), "{m:?}");
    let r = repeat_of(&s, Source::Captured, &config, &[base.clone(), base]).unwrap();
    let m = metric_of(cohort(&r, "all"), "cost_per_1000/estimated");
    assert_eq!(m.observation, Some(Observation::Candidate));
    assert!(matches!(m.pooled, FigureDoc::Value(_)), "{m:?}");
}

/// Spec 029, 3.7.3 and 3.7.4: a held-out repeat set is counted against the
/// host's ledger; the new ledger is returned and the input never changes.
#[tokio::test(flavor = "current_thread")]
async fn a_held_out_repeat_set_is_counted_against_the_hosts_ledger() {
    let s = support_run().await;
    let one = evaluated_with(&s, &s.bundles, None);
    let config = repeat_config(json!({ "k_sd": { "k": "2" } }), json!([]));
    let runs = [Run {
        evaluated: &one.0,
        cases: &one.1,
    }];
    let inputs = RepeatInputs {
        source: Source::Replay,
        config: &config,
        manifest: &s.manifest,
        runs: &runs,
    };
    let held = |ledger, lineage: &str| HeldOutInput {
        lineage: h(lineage),
        ledger,
        recorded_at_ms: 7,
    };
    let (r1, l1) = repeat_held_out(&inputs, &held(None, "candidate-a")).unwrap();
    let Some(HeldOut::Counted(c1)) = &r1.held_out else {
        panic!("{:?}", r1.held_out);
    };
    assert_eq!((c1.count, c1.plan_count, c1.dataset_count), (1, 1, 1));
    assert_eq!(c1.ledger_head_before, None);
    assert_eq!(l1.entries[0].runs, vec![r1.runs[0].report.clone()]);
    let kept = l1.clone();
    let (r2, l2) = repeat_held_out(&inputs, &held(Some(&l1), "candidate-a")).unwrap();
    assert_eq!(l1, kept, "the input ledger is never modified");
    let Some(HeldOut::Counted(c2)) = &r2.held_out else {
        panic!();
    };
    assert_eq!((c2.count, c2.plan_count, c2.dataset_count), (2, 2, 2));
    assert_eq!(c2.ledger_head_before, Some(c1.ledger_head_after.clone()));
    let (r3, _) = repeat_held_out(&inputs, &held(Some(&l2), "candidate-b")).unwrap();
    let Some(HeldOut::Counted(c3)) = &r3.held_out else {
        panic!();
    };
    assert_eq!((c3.count, c3.plan_count, c3.dataset_count), (1, 3, 3));
    // A broken chain or another dataset's ledger is refused.
    let mut broken = l2.clone();
    broken.entries[1].prev = None;
    let err = repeat_held_out(&inputs, &held(Some(&broken), "candidate-a")).unwrap_err();
    assert_eq!(err.code(), "holdout-ledger");
    let other = rustev_eval::holdout::HoldoutLedger::new(
        rustev_contract::ids::DatasetId::parse(&format!("sha256:{}", "9".repeat(64))).unwrap(),
    );
    let err = repeat_held_out(&inputs, &held(Some(&other), "candidate-a")).unwrap_err();
    assert_eq!(err.code(), "holdout-ledger");
    // Without a ledger the count is unknown, never zero.
    let plain = repeat(&inputs).unwrap();
    assert!(matches!(plain.held_out, Some(HeldOut::Unknown { .. })));
}

/// Spec 029, 3.8: a baseline binds the repeat set it was recorded from and
/// refuses a report the supplied runs do not reproduce.
#[tokio::test(flavor = "current_thread")]
async fn a_baseline_binds_its_repeat_set() {
    let s = support_run().await;
    let one = evaluated_with(&s, &s.bundles, None);
    let config = repeat_config(json!({ "k_sd": { "k": "2" } }), json!([]));
    let runs = [
        Run {
            evaluated: &one.0,
            cases: &one.1,
        },
        Run {
            evaluated: &one.0,
            cases: &one.1,
        },
    ];
    let inputs = RepeatInputs {
        source: Source::Replay,
        config: &config,
        manifest: &s.manifest,
        runs: &runs,
    };
    let report = repeat(&inputs).unwrap();
    let b = record_baseline("support.v1", &inputs, &report, 42).unwrap();
    assert_eq!(b.repeat_report, report.record_digest().unwrap());
    assert_eq!(b.runs, report.runs);
    assert_eq!(b.n, 2);
    assert_eq!(b.recorded_at_ms, 42);
    assert_eq!(
        b.evaluator_config_version,
        rustev_eval::config::EVALUATOR_CONFIG_V2
    );
    assert!(matches!(b.provenance, DatasetProvenance::Synthetic { .. }));
    assert_eq!(b.cohorts[0].metrics.len(), report.cohorts[0].metrics.len());
    let parsed = Baseline::parse(&b.record_canonical().unwrap()).unwrap();
    assert_eq!(parsed, b);
    for bad in ["", "-lead", "has space", &"x".repeat(65)] {
        assert_eq!(
            record_baseline(bad, &inputs, &report, 42).unwrap_err(),
            BaselineError::Name
        );
    }
    record_baseline(&"x".repeat(64), &inputs, &report, 42).unwrap();
    let mut tampered = report.clone();
    tampered.cohorts[0].metrics[0].pooled = FigureDoc::Value(0.0);
    assert!(matches!(
        record_baseline("support.v1", &inputs, &tampered, 42),
        Err(BaselineError::Binding(_))
    ));
    let mut seeds = report.clone();
    seeds.runs[1].seed = "1".into();
    assert!(record_baseline("support.v1", &inputs, &seeds, 42).is_err());
}

fn set_pooled(r: &mut RepeatReport, metric: &str, v: f64) {
    for c in &mut r.cohorts {
        for m in &mut c.metrics {
            if m.name == metric {
                m.pooled = FigureDoc::Value(v);
            }
        }
    }
}

/// Spec 029, 3.9 and section 5: the reproducibility check fails on drift
/// beyond the baseline's band and passes at exactly the band, at a zero
/// band without drift, and is unknown on an unknown band or another
/// configuration.
#[tokio::test(flavor = "current_thread")]
async fn reproducibility_holds_within_the_baselines_band() {
    let s = support_run().await;
    let one = evaluated_with(&s, &s.bundles, None);
    let config = repeat_config(json!({ "k_sd": { "k": "2" } }), json!([]));
    let runs = [Run {
        evaluated: &one.0,
        cases: &one.1,
    }; 2];
    let inputs = RepeatInputs {
        source: Source::Replay,
        config: &config,
        manifest: &s.manifest,
        runs: &runs,
    };
    let report = repeat(&inputs).unwrap();
    let baseline = record_baseline("support.v1", &inputs, &report, 1).unwrap();
    // Zero band from deterministic replay: identical sets reproduce...
    assert_eq!(
        reproducibility(&baseline, &report, &config),
        Reproducibility::Reproducible
    );
    // ...and a one-ulp drift does not.
    let mut drift = report.clone();
    let FigureDoc::Value(base) = metric_of(cohort(&report, "all"), "coverage").pooled else {
        panic!();
    };
    set_pooled(&mut drift, "coverage", f64::from_bits(base.to_bits() + 1));
    let Reproducibility::NotReproducible { exceedances } =
        reproducibility(&baseline, &drift, &config)
    else {
        panic!();
    };
    assert_eq!(exceedances.len(), 1);
    assert_eq!(
        (exceedances[0].metric.as_str(), exceedances[0].band),
        ("coverage", 0.0)
    );
    // A band of 0.125: drift of exactly the band reproduces, beyond fails.
    let mut wide = baseline.clone();
    for m in &mut wide.cohorts[0].metrics {
        if m.name == "coverage" {
            m.pooled = FigureDoc::Value(0.5);
            m.band = BandDoc::Value {
                value: 0.125,
                basis: BasisDoc::Floor,
            };
        }
    }
    let mut at_band = report.clone();
    set_pooled(&mut at_band, "coverage", 0.625);
    assert_eq!(
        reproducibility(&wide, &at_band, &config),
        Reproducibility::Reproducible
    );
    let mut beyond = report.clone();
    set_pooled(
        &mut beyond,
        "coverage",
        f64::from_bits(0.625f64.to_bits() + 1),
    );
    assert!(matches!(
        reproducibility(&wide, &beyond, &config),
        Reproducibility::NotReproducible { .. }
    ));
    // An unknown baseline band is unknown, never zero; an exceedance with
    // another value unknown is still not reproducible.
    let mut unknown_band = wide.clone();
    for m in &mut unknown_band.cohorts[0].metrics {
        if m.name == "acceptance_coverage" {
            m.band = BandDoc::Unknown("one run".into());
        }
    }
    assert!(matches!(
        reproducibility(&unknown_band, &at_band, &config),
        Reproducibility::Unknown { .. }
    ));
    assert!(matches!(
        reproducibility(&unknown_band, &beyond, &config),
        Reproducibility::NotReproducible { .. }
    ));
    // Binding mismatches cannot hide a definite exceedance (3.9).
    // Preserve every exceedance, including its cohort, delta and band.
    let expected = reproducibility(&baseline, &drift, &config);
    let other = repeat_config(json!({ "k_sd": { "k": "3" } }), json!([]));
    assert_eq!(reproducibility(&baseline, &drift, &other), expected);
    let mut mismatched = drift.clone();
    mismatched.repeat_config = other.id().unwrap();
    assert_eq!(reproducibility(&baseline, &mismatched, &config), expected);
    mismatched = drift.clone();
    mismatched.split = Split::Calibration;
    assert_ne!(mismatched.split, baseline.split);
    assert_eq!(reproducibility(&baseline, &mismatched, &config), expected);
    // With the drift removed, the same split mismatch remains unknown.
    set_pooled(&mut mismatched, "coverage", base);
    assert!(matches!(
        reproducibility(&baseline, &mismatched, &config),
        Reproducibility::Unknown { reasons } if !reasons.is_empty()
    ));
    // Another repeat configuration: unknown.
    let other = repeat_config(json!({ "k_sd": { "k": "3" } }), json!([]));
    assert!(matches!(
        reproducibility(&baseline, &report, &other),
        Reproducibility::Unknown { .. }
    ));
    let mut other_plan = report.clone();
    other_plan.repeat_config = other.id().unwrap();
    assert!(matches!(
        reproducibility(&baseline, &other_plan, &config),
        Reproducibility::Unknown { .. }
    ));
}

impl rustev_eval::measures::MeasuredAdapter for Lodging {
    fn measures(&self) -> rustev_eval::measures::Measures {
        serde_json::from_value(json!({
            "rankings": [{"name": "offers", "param": "ranking", "relevant_at_least": 2,
                          "gain": "exponential",
                          "metrics": ["precision@2", "ndcg@3", "mrr", "hit@1"],
                          "backfill_positions": 1}],
            "constraints": [{"name": "usd", "ranking": "offers", "k": 2,
                             "attribute": "currency", "test": "equals",
                             "against": {"value": "USD"}, "aggregate": "share_at_k"}],
            "fields": []
        }))
        .unwrap()
    }
}

/// Spec 041, 3.2, 3.4, 3.11 and 3.13: a version 3 evaluation of the lodging
/// cohort reports every existing metric unchanged, then the ranking and
/// constraint metrics, and its case measures reconcile bit for bit.
#[tokio::test(flavor = "current_thread")]
async fn version_3_reports_ranking_and_constraint_metrics() {
    use Keep::*;
    use rustev_eval::measured::Measured;
    use rustev_eval::measures::MeasuredAdapter;
    use rustev_eval::report::{EvalError, evaluate_measured, evaluate_measured_with_cases};
    let probe = Probe::passing(lodging_rules());
    let three = || {
        vec![
            candidate("c-1", "120", "USD", 2, true),
            candidate("c-2", "90", "EUR", 4, false),
            candidate("c-3", "250", "USD", 2, true),
        ]
    };
    let claims = || vec![claim("k-1", "verified", "preference", NOW + DAY)];
    let case = |id, snapshot, label, keep| Case {
        id,
        snapshot,
        label,
        subgroups: vec![],
        split: Split::FinalTest,
        keep,
    };
    let cases = vec![
        case(
            "l-01",
            lodging_snapshot(true, three(), claims()),
            Some("c-2"),
            Embedded,
        ),
        case(
            "l-02",
            lodging_snapshot(false, three(), claims()),
            Some("c-1"),
            Embedded,
        ),
        case(
            "l-04",
            lodging_snapshot(true, three(), vec![]),
            None,
            Embedded,
        ),
        case(
            "l-05",
            lodging_snapshot(true, vec![candidate("c-4", "80", "USD", 2, true)], claims()),
            Some("c-4"),
            Altered,
        ),
    ];
    let p = probe.clone();
    let bundles = bundles(&probe, || lodging_fixture(&p, &unlimited()), &cases).await;
    let mut manifest = manifest("lodging gold", Lodging.adapter(), &cases);
    manifest.schema = rustev_eval::dataset::DATASET_V2.into();
    let gold: rustev_eval::gold::Gold = serde_json::from_value(json!({
        "relevance": {"c-1": 2, "c-2": 3, "c-3": 0},
        "items": {"c-1": {"currency": "USD"}, "c-2": {"currency": "EUR"},
                  "c-3": {"currency": "USD"}}
    }))
    .unwrap();
    for c in &mut manifest.cases {
        c.gold = Some(gold.clone());
    }
    let v2 = config(&Lodging, &["ranking"], None);
    let mut v3 = v2.clone();
    v3.schema = rustev_eval::config::EVALUATOR_CONFIG_V3.into();
    v3.adapter.measures = Some(Lodging.measures().digest().unwrap());
    v3.scorers = Some(vec![]);
    v3.rubric_metrics = Some(vec![]);
    v3.human_scales = Some(vec![]);
    v3.agreements = Some(vec![]);
    v3.origin = Some(vec![]);
    for (name, formula) in [
        ("ranking", "per-case ranking measures over condensed lists"),
        ("constraint", "per-case constraint checks over the top k"),
    ] {
        v3.metrics.push(MetricFormula {
            name: name.into(),
            formula: formula.into(),
        });
    }
    let bundle_inputs = inputs_of(&bundles);
    let replay = config_for(&scope());
    let inputs = |config| Inputs {
        manifest: &manifest,
        split: Split::FinalTest,
        config,
        adapter: &Lodging,
        bundles: &bundle_inputs,
        resolver: &NoExternal,
        replay: &replay,
        candidate: None,
    };
    let measured = Measured {
        adapter: &Lodging,
        scores: &[],
    };

    // Version 2 is unchanged by the measured entry point (I-1).
    let base = evaluate(&inputs(&v2)).unwrap();
    let same = evaluate_measured(&inputs(&v2), measured).unwrap();
    assert_eq!(
        serde_json::to_vec(&same.report).unwrap(),
        serde_json::to_vec(&base.report).unwrap()
    );
    assert_eq!(same.detail, base.detail);
    // Plain `evaluate` has no declarations for a version 3 configuration.
    assert!(matches!(evaluate(&inputs(&v3)), Err(EvalError::Adapter)));

    let (e, cases) = evaluate_measured_with_cases(&inputs(&v3), measured, None).unwrap();
    // Every existing metric first, in the same order with the same values.
    let n = base.report.metrics.len();
    assert_eq!(e.report.metrics[..n], base.report.metrics[..]);
    let names: Vec<&str> = e.report.metrics[n..]
        .iter()
        .map(|m| m.name.as_str())
        .collect();
    assert_eq!(
        names,
        [
            "ranking/offers/precision@2",
            "ranking/offers/ndcg@3",
            "ranking/offers/mrr",
            "ranking/offers/hit@1",
            "ranking/offers/short@2",
            "ranking/offers/short@3",
            "ranking/offers/short@1",
            "ranking/offers/backfill@p1",
            "constraint/usd",
        ]
    );
    // The diverged and abstained cases are outside every new metric.
    let (_, den, why) = count(&e.detail, "ranking/offers/precision@2");
    assert_eq!(den, 4);
    assert_eq!(why["diverged"], 1);
    assert_eq!(why["abstained"], 1);
    // A Ranking records no per-position origin.
    let (_, _, why) = count(&e.detail, "ranking/offers/backfill@p1");
    assert_eq!(why["no_origin"], 2);
    for m in &e.report.metrics[n..n + 4] {
        assert!(
            matches!(m.value, MetricValue::Measured { n: 2, .. }),
            "{}: {:?}",
            m.name,
            m.value
        );
    }
    // Spec 029: the case measures carry each new metric and reconcile.
    reconcile(&e, &cases).unwrap();
    assert!(
        cases
            .cases
            .iter()
            .any(|c| c.measures.contains_key("constraint/usd"))
    );
    assert_eq!(
        rustev_eval::eval_cases::form_in("constraint/usd", &[&cases]),
        Some(Form::Mean)
    );
    assert_eq!(form_of("ranking/offers/hit@1"), Some(Form::CountRatio));
    assert_eq!(form_of("ranking/offers/ndcg@3"), Some(Form::Mean));

    // A measures digest other than the declarations' refuses (3.4.1).
    let mut other = v3.clone();
    other.adapter.measures = Some(rules_digest("other measures"));
    assert!(matches!(
        evaluate_measured(&inputs(&other), measured),
        Err(EvalError::Adapter)
    ));
    // A declared human scale with no rating in the manifest evaluates.
    let mut scored = v3.clone();
    scored.human_scales = Some(vec![rustev_eval::scoring::HumanScale {
        name: "rater".into(),
        levels: vec!["low".into(), "high".into()],
    }]);
    assert!(evaluate_measured(&inputs(&scored), measured).is_ok());
    // A rating not on its declared scale refuses the manifest (3.6.4).
    let mut rated = manifest.clone();
    rated.cases[0].gold.as_mut().unwrap().rubric = Some(BTreeMap::from([(
        "rater".to_string(),
        "medium".to_string(),
    )]));
    let refused = evaluate_measured(
        &Inputs {
            manifest: &rated,
            ..inputs(&scored)
        },
        measured,
    );
    assert!(matches!(
        refused,
        Err(EvalError::Dataset(rustev_eval::dataset::DatasetError::Gold { case, .. }))
            if case == "l-01"
    ));

    // Origin families (3.5): the lodging plan has no corroboration,
    // screening or widening construct, so corroboration's metric follows
    // the 3.4 metrics, unknown with every proposal `not_in_plan`, and the
    // families named per screener or step report none.
    let mut origin = v3.clone();
    origin.origin = Some(vec![
        rustev_eval::scoring::OriginFamily::Corroboration,
        rustev_eval::scoring::OriginFamily::Screening,
        rustev_eval::scoring::OriginFamily::AcquisitionTier,
    ]);
    origin.metrics.push(MetricFormula {
        name: "origin".into(),
        formula: "per-case origin counts from the decision evidence".into(),
    });
    let (o, cases) = evaluate_measured_with_cases(&inputs(&origin), measured, None).unwrap();
    assert_eq!(
        o.report.metrics[..e.report.metrics.len()],
        e.report.metrics[..]
    );
    let last = o.report.metrics.last().unwrap();
    assert_eq!(last.name, "origin/corroboration/hint_disagreement_rate");
    assert_eq!(o.report.metrics.len(), e.report.metrics.len() + 1);
    assert!(matches!(&last.value, MetricValue::Unknown { reason }
        if reason.contains("not_in_plan: 2")));
    let (_, den, why) = count(&o.detail, &last.name);
    assert_eq!(den, 0);
    assert_eq!((why["diverged"], why["abstained"]), (1, 1));
    reconcile(&o, &cases).unwrap();
}

/// A deterministic test scorer: a level or bound from the ranking's length.
struct LengthScorer {
    descriptor: rustev_eval::scoring::ScorerDescriptor,
    /// What to return for every entry, overriding the length.
    fixed: Option<rustev_eval::scores::ScoreOutcome>,
}

impl rustev_eval::scores::Scorer for LengthScorer {
    fn descriptor(&self) -> &rustev_eval::scoring::ScorerDescriptor {
        &self.descriptor
    }
    fn score(
        &self,
        case: &rustev_eval::scores::CaseView,
        proposal: &rustev_eval::scores::ProposalView,
    ) -> rustev_eval::scores::ScoreOutcome {
        use rustev_eval::scores::ScoreOutcome;
        // 3.7.4: a scorer that does not read gold never sees it.
        if !self.descriptor.reads_gold {
            assert!(case.gold.is_none());
        } else if case.id == "l-01" {
            assert!(case.gold.is_some());
        }
        let n = match proposal.params.get("ranking") {
            Some(OutValue::Ranking(r)) => r.entries.len(),
            _ => return ScoreOutcome::Unscored("no_ranking".into()),
        };
        match &self.fixed {
            Some(o) => o.clone(),
            None => ScoreOutcome::Score(n.min(2) as f64),
        }
    }
}

fn scorer_descriptor(v: serde_json::Value) -> rustev_eval::scoring::ScorerDescriptor {
    serde_json::from_value(v).unwrap()
}

/// Spec 041, 3.6 and 3.7: score views, scores and rubric metrics, with the
/// scores refusals, withheld gold and model separation.
#[tokio::test(flavor = "current_thread")]
async fn version_3_scores_views_and_reports_rubric_metrics() {
    use Keep::*;
    use rustev_eval::measured::Measured;
    use rustev_eval::measures::MeasuredAdapter;
    use rustev_eval::report::{
        EvalError, evaluate_measured, evaluate_measured_with_cases, evaluate_views,
    };
    use rustev_eval::scores::{ScoreOutcome, Scores, score_views};
    let probe = Probe::passing(lodging_rules());
    let three = || {
        vec![
            candidate("c-1", "120", "USD", 2, true),
            candidate("c-2", "90", "EUR", 4, false),
            candidate("c-3", "250", "USD", 2, true),
        ]
    };
    let claims = || vec![claim("k-1", "verified", "preference", NOW + DAY)];
    let case = |id, snapshot, label, keep| Case {
        id,
        snapshot,
        label,
        subgroups: vec![],
        split: Split::FinalTest,
        keep,
    };
    let cases = vec![
        case(
            "l-01",
            lodging_snapshot(true, three(), claims()),
            Some("c-2"),
            Embedded,
        ),
        case(
            "l-02",
            lodging_snapshot(false, three(), claims()),
            Some("c-1"),
            Embedded,
        ),
        case(
            "l-04",
            lodging_snapshot(true, three(), vec![]),
            None,
            Embedded,
        ),
    ];
    let p = probe.clone();
    let bundles = bundles(&probe, || lodging_fixture(&p, &unlimited()), &cases).await;
    let mut manifest = manifest("lodging scored", Lodging.adapter(), &cases);
    manifest.schema = rustev_eval::dataset::DATASET_V2.into();
    manifest.cases[0].gold =
        Some(serde_json::from_value(json!({"relevance": {"c-2": 3}})).unwrap());
    let levels = json!({"ordinal": {"levels": ["short", "fair", "long"]}});
    let tone = scorer_descriptor(json!({
        "id": "tone", "version": "1", "kind": "deterministic", "output": levels,
        "rules": {"bound": rules_digest("tone rules").to_string()}, "reads_gold": false
    }));
    let size = scorer_descriptor(json!({
        "id": "size", "version": "1", "kind": "deterministic",
        "output": {"bounded": {"min": "0", "max": "10"}},
        "rules": "opaque", "reads_gold": true
    }));
    let judge = scorer_descriptor(json!({
        "id": "judge", "version": "1", "kind": "model", "output": levels,
        "rules": {"bound": rules_digest("judge rules").to_string()}, "reads_gold": false,
        "judge": {"plan": rules_digest("judge plan").to_string(), "artifacts": [],
                  "level_param": "level", "subject_field": "subject"}
    }));
    let mut v3 = config(&Lodging, &["ranking"], None);
    v3.schema = rustev_eval::config::EVALUATOR_CONFIG_V3.into();
    v3.adapter.measures = Some(Lodging.measures().digest().unwrap());
    v3.scorers = Some(vec![tone.clone(), size.clone(), judge.clone()]);
    v3.rubric_metrics = Some(
        serde_json::from_value(json!([
            {"name": "judged", "scorer": "judge", "aggregate": "mean_level_index"},
            {"name": "tone_long", "scorer": "tone", "aggregate": {"share_at_least": "long"}},
            {"name": "size", "scorer": "size", "aggregate": "mean"}
        ]))
        .unwrap(),
    );
    v3.human_scales = Some(vec![]);
    v3.agreements = Some(vec![]);
    v3.origin = Some(vec![]);
    for name in ["ranking", "constraint", "rubric", "model"] {
        v3.metrics.push(MetricFormula {
            name: name.into(),
            formula: "spec 041".into(),
        });
    }
    let bundle_inputs = inputs_of(&bundles);
    let replay = config_for(&scope());
    let inputs = Inputs {
        manifest: &manifest,
        split: Split::FinalTest,
        config: &v3,
        adapter: &Lodging,
        bundles: &bundle_inputs,
        resolver: &NoExternal,
        replay: &replay,
        candidate: None,
    };
    let unscored = Measured {
        adapter: &Lodging,
        scores: &[],
    };

    // Views: the comparable proposals only, the same bytes every time.
    let views = evaluate_views(&inputs, unscored).unwrap();
    assert_eq!(evaluate_views(&inputs, unscored).unwrap(), views);
    let ids: Vec<&str> = views.cases.iter().map(|e| e.case.as_str()).collect();
    assert_eq!(ids, ["l-01", "l-04"]);
    for e in &views.cases {
        assert_eq!(e.subject, e.proposal_view.subject().unwrap());
    }
    assert!(views.cases[0].case_view.gold.is_some());

    // Scoring: gold withheld from a scorer that does not read it; a level
    // outside the scale and a reserved reason become `invalid_score`.
    let score = |d: &rustev_eval::scoring::ScorerDescriptor, fixed| {
        score_views(
            &LengthScorer {
                descriptor: d.clone(),
                fixed,
            },
            &views,
        )
        .unwrap()
    };
    let tone_scores = score(&tone, None);
    let size_scores = score(&size, None);
    let judge_scores = score(&judge, None);
    for (fixed, reason) in [
        (ScoreOutcome::Score(7.0), "invalid_score"),
        (
            ScoreOutcome::Unscored("judge_unresolved".into()),
            "invalid_score",
        ),
        (ScoreOutcome::Unscored("Bad Reason".into()), "invalid_score"),
        (ScoreOutcome::Unscored("no_text".into()), "no_text"),
    ] {
        let s = score(&tone, Some(fixed));
        assert!(
            s.entries
                .iter()
                .all(|e| e.outcome == ScoreOutcome::Unscored(reason.into())),
            "{reason}"
        );
    }

    let all = [
        tone_scores.clone(),
        size_scores.clone(),
        judge_scores.clone(),
    ];
    let measured = Measured {
        adapter: &Lodging,
        scores: &all,
    };
    let (e, cases) = evaluate_measured_with_cases(&inputs, measured, None).unwrap();
    reconcile(&e, &cases).unwrap();
    let names: Vec<&str> = e.report.metrics.iter().map(|m| m.name.as_str()).collect();
    let tail = &names[names.len() - 3..];
    // Deterministic rubric metrics in declaration order, model last (I-3).
    assert_eq!(
        tail,
        ["rubric/tone_long", "rubric/size", "model/rubric/judged"]
    );
    let size_value = measured_metric(&e, "rubric/size");
    let tone_value = measured_metric(&e, "rubric/tone_long");
    assert!((0.0..=2.0).contains(&size_value));
    assert!((0.0..=1.0).contains(&tone_value));

    // A declared scorer with no document: its metrics unknown.
    let partial = [tone_scores.clone()];
    let e2 = evaluate_measured(
        &inputs,
        Measured {
            adapter: &Lodging,
            scores: &partial,
        },
    )
    .unwrap();
    assert!(unknown_metric(&e2, "rubric/size").contains("scores-missing"));

    // An invalid score in a document is unscored, never clamped.
    let mut bad = tone_scores.clone();
    bad.entries[0].outcome = ScoreOutcome::Score(7.0);
    let e3 = evaluate_measured(
        &inputs,
        Measured {
            adapter: &Lodging,
            scores: std::slice::from_ref(&bad),
        },
    )
    .unwrap();
    let (_, _, why) = count(&e3.detail, "rubric/tone_long");
    assert_eq!(why["unscored:invalid_score"], 1);

    // Integrity reads the same verified report counts, across all scorers.
    assert!(
        rustev_eval::integrity::evaluated_counts(&e2)
            .invalid
            .is_err()
    );
    let complete_bad = [bad.clone(), size_scores.clone(), judge_scores.clone()];
    let counted = evaluate_measured(
        &inputs,
        Measured {
            adapter: &Lodging,
            scores: &complete_bad,
        },
    )
    .unwrap();
    assert_eq!(
        rustev_eval::integrity::evaluated_counts(&counted).invalid,
        Ok(1)
    );

    // The refusals of 3.7.5.
    let refused = |scores: &[Scores]| match evaluate_measured(
        &inputs,
        Measured {
            adapter: &Lodging,
            scores,
        },
    ) {
        Err(EvalError::Scores(code)) => code,
        other => panic!("{other:?}"),
    };
    let mut undeclared = tone_scores.clone();
    undeclared.scorer.version = "2".into();
    assert_eq!(refused(&[undeclared]), "scorer-undeclared");
    assert_eq!(
        refused(&[tone_scores.clone(), tone_scores.clone()]),
        "scores-duplicate"
    );
    let mut moved = tone_scores.clone();
    moved.entries[0].subject = moved.entries[1].subject.clone();
    assert_eq!(refused(&[moved]), "scores-mismatch");
    let mut other_views = tone_scores.clone();
    other_views.views = rules_digest("other views");
    assert_eq!(refused(&[other_views]), "scores-mismatch");
    let mut reordered = tone_scores.clone();
    reordered.entries.reverse();
    assert_eq!(refused(&[reordered]), "scores-mismatch");

    // Changing the judge's scores changes no deterministic metric's bytes.
    let mut flipped = judge_scores.clone();
    for e in &mut flipped.entries {
        e.outcome = ScoreOutcome::Score(0.0);
    }
    let again = evaluate_measured(
        &inputs,
        Measured {
            adapter: &Lodging,
            scores: &[tone_scores, size_scores, flipped],
        },
    )
    .unwrap();
    let deterministic = |e: &Evaluated| -> Vec<Vec<u8>> {
        e.report
            .metrics
            .iter()
            .filter(|m| !m.name.starts_with("model/"))
            .map(|m| serde_json::to_vec(m).unwrap())
            .collect()
    };
    assert_eq!(deterministic(&again), deterministic(&e));
    assert_ne!(
        measured_metric(&again, "model/rubric/judged"),
        measured_metric(&e, "model/rubric/judged")
    );
}

#[track_caller]
fn measured_metric(e: &Evaluated, m: &str) -> f64 {
    measured(e, m)
}

/// Hand-built score views over `n` proposals with distinct subjects.
fn judge_views(n: usize) -> rustev_eval::scores::ScoreViews {
    use rustev_contract::ids::{DatasetId, EvaluatorConfigId, PlanId};
    use rustev_eval::scores::{CaseView, ProposalView, SCORE_VIEWS, ScoreViews, ViewEntry};
    let id = |c: char| format!("sha256:{}", c.to_string().repeat(64));
    ScoreViews {
        schema: SCORE_VIEWS.into(),
        dataset: DatasetId::parse(&id('1')).unwrap(),
        split: Split::FinalTest,
        config: EvaluatorConfigId::parse(&id('2')).unwrap(),
        plan: PlanId::parse(&id('3')).unwrap(),
        cases: (1..=n)
            .map(|i| {
                let proposal_view = ProposalView {
                    action: format!("propose_{i}"),
                    params: BTreeMap::new(),
                    derivation: rustev_contract::judgment::Derivation::ModelDerived,
                    notices: vec![],
                };
                ViewEntry {
                    case: format!("j-{i}"),
                    case_view: CaseView {
                        id: format!("j-{i}"),
                        label: Label::Missing,
                        gold: None,
                        subgroups: vec![],
                    },
                    subject: proposal_view.subject().unwrap(),
                    proposal_view,
                }
            })
            .collect(),
    }
}

/// Spec 041, 3.8.3: the support-routing plan, which has a `rubric` step,
/// as a judge whose level is its `priority` enum and whose subject field
/// is `ticket.message`.
#[tokio::test(flavor = "current_thread")]
async fn judge_bundles_reproduce_into_scores() {
    use Keep::*;
    use rustev_eval::judge::{JudgeError, judge_scores};
    use rustev_eval::scores::ScoreOutcome;
    let views = judge_views(5);
    let probe = Probe::passing(support_rules());
    let p = probe.clone();
    // A sharp calibration: an unmatched message is confidently `other`,
    // so the judge proposes rather than escalating as ambiguous.
    let fixture = || support_fixture(&[&p], &unlimited(), "0.1");
    let plan = fixture().compiled.id.clone();
    let judged = |i: usize, keep| {
        let mut s = support_snapshot("pro", &[2, 5], 0);
        for e in &mut s.entries {
            if e.field == "ticket.message" {
                e.value = json!(views.cases[i].subject.to_string());
            }
        }
        Case {
            id: ["j-1", "j-2", "j-3", "j-4", "j-5"][i],
            snapshot: s,
            label: None,
            subgroups: vec![],
            split: Split::FinalTest,
            keep,
        }
    };
    let cases = vec![judged(0, Embedded), judged(1, Embedded), judged(4, Altered)];
    let mut captured = bundles(&probe, fixture, &cases).await;
    // j-3 has no bundle; j-4 carries j-1's, whose subject is not j-4's.
    let j1 = captured["j-1"].clone();
    captured.insert("j-4".into(), j1);
    let descriptor = scorer_descriptor(json!({
        "id": "judge", "version": "1", "kind": "model",
        "output": {"ordinal": {"levels": ["normal", "high", "urgent"]}},
        "rules": {"bound": rules_digest("judge rules").to_string()}, "reads_gold": false,
        "judge": {"plan": plan.to_string(), "artifacts": [],
                  "level_param": "priority", "subject_field": "ticket.message"}
    }));
    let replay = config_for(&scope());
    let scores = judge_scores(
        &views,
        &descriptor,
        &plan,
        &inputs_of(&captured),
        &NoExternal,
        &replay,
    );
    let scores = scores.unwrap();
    assert_eq!(scores.views, views.record_digest().unwrap());
    assert_eq!(scores.scorer, descriptor);
    let outcomes: Vec<&ScoreOutcome> = scores.entries.iter().map(|e| &e.outcome).collect();
    // j-1, j-2: reproduced, the subject supplied, `priority` normal is level
    // 0; j-3 has no bundle; j-4's bundle supplies j-1's subject; j-5's
    // retained judgment was altered, so it does not reproduce.
    assert_eq!(
        outcomes,
        [
            &ScoreOutcome::Score(0.0),
            &ScoreOutcome::Score(0.0),
            &ScoreOutcome::Unscored("judge_bundle_missing".into()),
            &ScoreOutcome::Unscored("subject_mismatch".into()),
            &ScoreOutcome::Unscored("judge_not_reproduced".into()),
        ]
    );
    // A reproduced judgment binds its run record.
    assert_eq!(
        scores.entries[0].judge_run,
        Some(captured_run_digest(&captured["j-1"]))
    );
    assert!(scores.entries[2..].iter().all(|e| e.judge_run.is_none()));

    // An escalation is `judge_unresolved`: at temperature 1.5 an unmatched
    // message is ambiguous.
    let q = probe.clone();
    let soft = || support_fixture(&[&q], &unlimited(), "1.5");
    let soft_plan = soft().compiled.id.clone();
    let soft_captured = bundles(&probe, soft, &[judged(0, Embedded)]).await;
    let mut soft_descriptor = descriptor.clone();
    soft_descriptor.judge.as_mut().unwrap().plan = soft_plan.clone();
    let s = judge_scores(
        &judge_views(1),
        &soft_descriptor,
        &soft_plan,
        &inputs_of(&soft_captured),
        &NoExternal,
        &replay,
    )
    .unwrap();
    assert_eq!(
        s.entries[0].outcome,
        ScoreOutcome::Unscored("judge_unresolved".into())
    );

    // A bundle of another plan refuses the whole call.
    let mut mixed = captured.clone();
    mixed.insert("j-2".into(), soft_captured["j-1"].clone());
    let e = judge_scores(
        &views,
        &descriptor,
        &plan,
        &inputs_of(&mixed),
        &NoExternal,
        &replay,
    )
    .unwrap_err();
    assert_eq!(e, JudgeError::PlanMismatch { case: "j-2".into() });
    assert_eq!(e.code(), "judge-plan-mismatch");

    // An exact-derived judgment under a model descriptor refuses the call.
    let exact = || {
        use rustev_contract::definition::{Cond, Freshness, ProvenanceClass as P};
        use rustev_core::builder::{DefinitionBuilder, out, ty};
        let def = DefinitionBuilder::new("exact-judge", "1.0.0", "rustev-reference")
            .input(
                "ticket.message",
                ty::text(4096),
                &[P::UserSupplied],
                Freshness::NotRequired,
            )
            .rule(
                "judge",
                Cond::Always,
                out::propose("judge", &[("priority", out::lit_enum("normal"))]),
            )
            .limits(limits(3))
            .build()
            .unwrap();
        Fixture {
            compiled: rustev_core::compile_with(&def, &[], &[], &unlimited()).unwrap(),
            descriptors: vec![],
            calibrations: vec![],
        }
    };
    let exact_plan = exact().compiled.id.clone();
    let only_message = |i| {
        let mut c = judged(i, Embedded);
        c.id = "j-1";
        c.snapshot.entries.retain(|e| e.field == "ticket.message");
        c
    };
    let exact_captured = bundles(&probe, exact, &[only_message(0)]).await;
    let mut exact_descriptor = descriptor.clone();
    exact_descriptor.judge.as_mut().unwrap().plan = exact_plan.clone();
    let e = judge_scores(
        &judge_views(1),
        &exact_descriptor,
        &exact_plan,
        &inputs_of(&exact_captured),
        &NoExternal,
        &replay,
    )
    .unwrap_err();
    assert_eq!(e.code(), "judge-derivation-mismatch");
    // Also when the bundle supplies another entry's subject.
    let other_subject = bundles(&probe, exact, &[only_message(1)]).await;
    let e = judge_scores(
        &judge_views(1),
        &exact_descriptor,
        &exact_plan,
        &inputs_of(&other_subject),
        &NoExternal,
        &replay,
    )
    .unwrap_err();
    assert_eq!(e, JudgeError::DerivationMismatch { case: "j-1".into() });

    // Only an ordinal model scorer naming this plan is a judge.
    let mut other = descriptor.clone();
    other.judge.as_mut().unwrap().plan = soft_plan;
    assert!(matches!(
        judge_scores(
            &views,
            &other,
            &plan,
            &inputs_of(&captured),
            &NoExternal,
            &replay
        ),
        Err(JudgeError::NotAJudge(_))
    ));
}

fn captured_run_digest(b: &ReplayBundle) -> rustev_contract::ids::ContentDigest {
    reproduced(replay(b)).run().record_digest().unwrap()
}

/// Lodging with other measure declarations: the same name, version and
/// rules.
struct LodgingOtherMeasures;

impl TaskAdapter for LodgingOtherMeasures {
    fn adapter(&self) -> AdapterRef {
        Lodging.adapter()
    }
    fn rules(&self) -> AdapterRules {
        Lodging.rules()
    }
    fn check_label(&self, label: &str) -> Result<(), String> {
        Lodging.check_label(label)
    }
    fn correct(&self, action: &str, params: &BTreeMap<String, OutValue>, label: &str) -> bool {
        Lodging.correct(action, params, label)
    }
}

impl rustev_eval::measures::MeasuredAdapter for LodgingOtherMeasures {
    fn measures(&self) -> rustev_eval::measures::Measures {
        let mut m = rustev_eval::measures::MeasuredAdapter::measures(&Lodging);
        m.constraints[0].k = 3;
        m
    }
}

/// Spec 041, 3.12.1: a gate over an opaque scorer's metric is unknown,
/// naming the side, and so is a gate whose sides bind different measures.
#[tokio::test(flavor = "current_thread")]
async fn version_3_gates_refuse_opaque_scorers_and_other_measures() {
    use Keep::*;
    use rustev_eval::measured::Measured;
    use rustev_eval::measures::MeasuredAdapter;
    use rustev_eval::report::{Candidate, evaluate_measured, evaluate_views};
    use rustev_eval::scores::{ScoreOutcome, score_views};
    let probe = Probe::passing(lodging_rules());
    let three = || {
        vec![
            candidate("c-1", "120", "USD", 2, true),
            candidate("c-2", "90", "EUR", 4, false),
            candidate("c-3", "250", "USD", 2, true),
        ]
    };
    let claims = || vec![claim("k-1", "verified", "preference", NOW + DAY)];
    let case = |id, snapshot, label| Case {
        id,
        snapshot,
        label,
        subgroups: vec![],
        split: Split::FinalTest,
        keep: Embedded,
    };
    let cases = vec![
        case(
            "g-01",
            lodging_snapshot(true, three(), claims()),
            Some("c-2"),
        ),
        case("g-02", lodging_snapshot(true, three(), vec![]), Some("c-1")),
    ];
    let p = probe.clone();
    let bundles = bundles(&probe, || lodging_fixture(&p, &unlimited()), &cases).await;
    let manifest = manifest("lodging gated", Lodging.adapter(), &cases);
    let tone = scorer_descriptor(json!({
        "id": "tone", "version": "1", "kind": "deterministic",
        "output": {"ordinal": {"levels": ["short", "fair", "long"]}},
        "rules": {"bound": rules_digest("tone rules").to_string()}, "reads_gold": false
    }));
    let size = scorer_descriptor(json!({
        "id": "size", "version": "1", "kind": "deterministic",
        "output": {"bounded": {"min": "0", "max": "10"}},
        "rules": "opaque", "reads_gold": false
    }));
    let v3_for = |adapter: &dyn MeasuredAdapter| {
        let mut c = config(&Lodging, &["ranking"], None);
        c.schema = rustev_eval::config::EVALUATOR_CONFIG_V3.into();
        c.adapter.measures = Some(adapter.measures().digest().unwrap());
        c.scorers = Some(vec![tone.clone(), size.clone()]);
        c.rubric_metrics = Some(
            serde_json::from_value(json!([
                {"name": "tone", "scorer": "tone", "aggregate": "mean_level_index"},
                {"name": "size", "scorer": "size", "aggregate": "mean"}
            ]))
            .unwrap(),
        );
        c.human_scales = Some(vec![]);
        c.agreements = Some(vec![]);
        c.origin = Some(vec![]);
        for name in ["ranking", "constraint", "rubric"] {
            c.metrics.push(MetricFormula {
                name: name.into(),
                formula: "spec 041".into(),
            });
        }
        let g = |name: &str, metric: &str| Gate {
            name: name.into(),
            metric: metric.into(),
            direction: Direction::HigherIsBetter,
            tolerance: dec("0"),
            min_comparable_coverage: dec("0"),
            min_labeled_coverage: dec("0"),
        };
        c.gates = vec![g("tone", "rubric/tone"), g("size", "rubric/size")];
        c
    };
    let config = v3_for(&Lodging);
    let fixture = lodging_fixture(&probe, &unlimited());
    let bundle_inputs = inputs_of(&bundles);
    let replay = config_for(&scope());
    let inputs = |config, candidate| Inputs {
        manifest: &manifest,
        split: Split::FinalTest,
        config,
        adapter: &Lodging,
        bundles: &bundle_inputs,
        resolver: &NoExternal,
        replay: &replay,
        candidate,
    };
    let as_candidate = Some(Candidate {
        plan: &fixture.compiled,
        calibrations: &[],
    });
    struct Fixed(rustev_eval::scoring::ScorerDescriptor);
    impl rustev_eval::scores::Scorer for Fixed {
        fn descriptor(&self) -> &rustev_eval::scoring::ScorerDescriptor {
            &self.0
        }
        fn score(
            &self,
            _: &rustev_eval::scores::CaseView,
            _: &rustev_eval::scores::ProposalView,
        ) -> ScoreOutcome {
            ScoreOutcome::Score(1.0)
        }
    }
    let evaluate_scored = |config, candidate, adapter: &dyn MeasuredAdapter| {
        let views = evaluate_views(&inputs(config, candidate), unscored_for(adapter)).unwrap();
        let scores = vec![
            score_views(&Fixed(tone.clone()), &views).unwrap(),
            score_views(&Fixed(size.clone()), &views).unwrap(),
        ];
        evaluate_measured(
            &inputs(config, candidate),
            Measured {
                adapter,
                scores: &scores,
            },
        )
        .unwrap()
    };
    fn unscored_for(adapter: &dyn MeasuredAdapter) -> Measured<'_> {
        Measured {
            adapter,
            scores: &[],
        }
    }
    let base = evaluate_scored(&config, None, &Lodging);
    let cand = evaluate_scored(&config, as_candidate, &Lodging);
    let tone_gate = &config.gates[0];
    let size_gate = &config.gates[1];
    // A bound scorer's metric is compared.
    assert!(!matches!(
        evaluate_gate(tone_gate, &base, &cand),
        GateResult::Unknown { .. }
    ));
    // An opaque scorer's metric is unknown, naming the side.
    assert!(matches!(
        evaluate_gate(size_gate, &base, &cand),
        GateResult::Unknown { reason } if reason.contains("baseline's gated metric comes from an opaque scorer")
    ));
    // Sides binding different measures are unknown, named explicitly.
    let other = v3_for(&LodgingOtherMeasures);
    let cand_other = evaluate_scored(&other, as_candidate, &LodgingOtherMeasures);
    assert!(matches!(
        evaluate_gate(tone_gate, &base, &cand_other),
        GateResult::Unknown { reason } if reason.contains("adapter measures digests differ")
    ));
}

/// Lodging with the measures of the spec 029 integration: `ndcg@10` among
/// every ranking metric form, and both constraint aggregates.
struct LodgingAtTen;

impl TaskAdapter for LodgingAtTen {
    fn adapter(&self) -> AdapterRef {
        Lodging.adapter()
    }
    fn rules(&self) -> AdapterRules {
        Lodging.rules()
    }
    fn check_label(&self, label: &str) -> Result<(), String> {
        Lodging.check_label(label)
    }
    fn correct(&self, action: &str, params: &BTreeMap<String, OutValue>, label: &str) -> bool {
        Lodging.correct(action, params, label)
    }
}

impl rustev_eval::measures::MeasuredAdapter for LodgingAtTen {
    fn measures(&self) -> rustev_eval::measures::Measures {
        serde_json::from_value(json!({
            "rankings": [{"name": "offers", "param": "ranking", "relevant_at_least": 2,
                          "gain": "exponential",
                          "metrics": ["precision@2", "recall@3", "ndcg@10", "hit@1",
                                      "mrr", "mrr@2"],
                          "backfill_positions": 0}],
            "constraints": [
                {"name": "usd", "ranking": "offers", "k": 2, "attribute": "currency",
                 "test": "equals", "against": {"value": "USD"}, "aggregate": "share_at_k"},
                {"name": "usd_all", "ranking": "offers", "k": 3, "attribute": "currency",
                 "test": "equals", "against": {"value": "USD"}, "aggregate": "all_at_k"}
            ],
            "fields": []
        }))
        .unwrap()
    }
}

/// A test scorer answering a fixed level index per case.
struct ByCase {
    descriptor: rustev_eval::scoring::ScorerDescriptor,
    levels: BTreeMap<&'static str, f64>,
}

impl rustev_eval::scores::Scorer for ByCase {
    fn descriptor(&self) -> &rustev_eval::scoring::ScorerDescriptor {
        &self.descriptor
    }
    fn score(
        &self,
        case: &rustev_eval::scores::CaseView,
        _: &rustev_eval::scores::ProposalView,
    ) -> rustev_eval::scores::ScoreOutcome {
        use rustev_eval::scores::ScoreOutcome;
        self.levels
            .get(case.id.as_str())
            .map_or(ScoreOutcome::Unscored("no_level".into()), |v| {
                ScoreOutcome::Score(*v)
            })
    }
}

/// Spec 041, 3.11 and 3.12.2 (acceptance, spec 029 integration): a replay
/// repeat set over a version 3 configuration reconciles every new metric
/// bit for bit, gives each case-decomposable one a bootstrap interval and
/// `qwk` `not-case-decomposable`, and a selection gate over
/// `ranking/offers/ndcg@10` and `model/rubric/judged` qualifies, rejects,
/// and is unknown when the judge's rules are opaque.
#[tokio::test(flavor = "current_thread")]
async fn version_3_repeat_sets_reconcile_and_select() {
    use rustev_eval::comparison::{NamedCandidate, RepeatEvidence};
    use rustev_eval::measured::Measured;
    use rustev_eval::measures::MeasuredAdapter;
    use rustev_eval::report::{Candidate, evaluate_measured_with_cases, evaluate_views};
    use rustev_eval::scores::score_views;
    use rustev_eval::selection::{ClauseOutcome, SelectionGate, Verdict, evaluate_selection};
    let probe = Probe::passing(lodging_rules());
    let three = || {
        vec![
            candidate("c-1", "120", "USD", 2, true),
            candidate("c-2", "90", "EUR", 4, false),
            candidate("c-3", "250", "USD", 2, true),
        ]
    };
    let claims = || vec![claim("k-1", "verified", "preference", NOW + DAY)];
    let case = |id, snapshot, label| Case {
        id,
        snapshot,
        label,
        subgroups: vec![],
        split: Split::FinalTest,
        keep: Keep::Embedded,
    };
    let two = vec![
        candidate("c-1", "120", "USD", 2, true),
        candidate("c-2", "90", "EUR", 4, false),
    ];
    let cases = vec![
        case(
            "s-01",
            lodging_snapshot(true, three(), claims()),
            Some("c-2"),
        ),
        case("s-03", lodging_snapshot(true, two, claims()), Some("c-1")),
        case("s-04", lodging_snapshot(true, three(), vec![]), None),
    ];
    let p = probe.clone();
    let bundles = bundles(&probe, || lodging_fixture(&p, &unlimited()), &cases).await;
    let mut manifest = manifest("lodging repeated", Lodging.adapter(), &cases);
    manifest.schema = rustev_eval::dataset::DATASET_V2.into();
    for (c, rating) in manifest.cases.iter_mut().zip(["high", "low", "low"]) {
        c.gold = Some(
            serde_json::from_value(json!({
                "relevance": {"c-1": 2, "c-2": 3, "c-3": 0},
                "items": {"c-1": {"currency": "USD"}, "c-2": {"currency": "EUR"},
                          "c-3": {"currency": "USD"}},
                "rubric": {"rater": rating}
            }))
            .unwrap(),
        );
    }
    let levels = json!({"ordinal": {"levels": ["low", "mid", "high"]}});
    let tone = scorer_descriptor(json!({
        "id": "tone", "version": "1", "kind": "deterministic", "output": levels,
        "rules": {"bound": rules_digest("tone rules").to_string()}, "reads_gold": false
    }));
    let judge_with = |rules: serde_json::Value| {
        scorer_descriptor(json!({
            "id": "judge", "version": "1", "kind": "model", "output": levels,
            "rules": rules, "reads_gold": false,
            "judge": {"plan": rules_digest("judge plan").to_string(), "artifacts": [],
                      "level_param": "level", "subject_field": "subject"}
        }))
    };
    let v3_with = |judge: &rustev_eval::scoring::ScorerDescriptor| {
        let mut c = config(&Lodging, &["ranking"], None);
        c.schema = rustev_eval::config::EVALUATOR_CONFIG_V3.into();
        c.adapter.measures = Some(LodgingAtTen.measures().digest().unwrap());
        c.scorers = Some(vec![tone.clone(), judge.clone()]);
        c.rubric_metrics = Some(
            serde_json::from_value(json!([
                {"name": "judged", "scorer": "judge", "aggregate": "mean_level_index"},
                {"name": "tone_high", "scorer": "tone", "aggregate": {"share_at_least": "high"}}
            ]))
            .unwrap(),
        );
        c.human_scales = Some(vec![rustev_eval::scoring::HumanScale {
            name: "rater".into(),
            levels: vec!["low".into(), "mid".into(), "high".into()],
        }]);
        c.agreements = Some(
            serde_json::from_value(json!([
                {"name": "tone", "a": "tone", "b": "human:rater"},
                {"name": "judge", "a": "judge", "b": "human:rater"}
            ]))
            .unwrap(),
        );
        c.origin = Some(vec![]);
        for name in ["ranking", "constraint", "rubric", "agreement", "model"] {
            c.metrics.push(MetricFormula {
                name: name.into(),
                formula: "spec 041".into(),
            });
        }
        c
    };
    let bound = v3_with(&judge_with(
        json!({"bound": rules_digest("judge rules").to_string()}),
    ));
    let opaque = v3_with(&judge_with(json!("opaque")));
    let fixture = lodging_fixture(&probe, &unlimited());
    let bundle_inputs = inputs_of(&bundles);
    let replay = config_for(&scope());
    // One evaluation with its case measures: the views computed, scored by
    // the tone scorer and by a judge answering `judged`, then evaluated.
    let evaluated = |config: &EvaluatorConfig, as_candidate: bool, judged: [f64; 3]| {
        let inputs = Inputs {
            manifest: &manifest,
            split: Split::FinalTest,
            config,
            adapter: &LodgingAtTen,
            bundles: &bundle_inputs,
            resolver: &NoExternal,
            replay: &replay,
            candidate: as_candidate.then_some(Candidate {
                plan: &fixture.compiled,
                calibrations: &[],
            }),
        };
        let unscored = Measured {
            adapter: &LodgingAtTen,
            scores: &[],
        };
        let views = evaluate_views(&inputs, unscored).unwrap();
        let ids = ["s-01", "s-03", "s-04"];
        let by_case = |descriptor: &rustev_eval::scoring::ScorerDescriptor, v: [f64; 3]| {
            score_views(
                &ByCase {
                    descriptor: descriptor.clone(),
                    levels: ids.into_iter().zip(v).collect(),
                },
                &views,
            )
            .unwrap()
        };
        let judge = &config.scorers.as_ref().unwrap()[1];
        let scores = [by_case(&tone, [2.0, 0.0, 1.0]), by_case(judge, judged)];
        evaluate_measured_with_cases(
            &inputs,
            Measured {
                adapter: &LodgingAtTen,
                scores: &scores,
            },
            None,
        )
        .unwrap()
    };
    let repeat_config = repeat_config(json!({ "k_sd": { "k": "2" } }), json!([]));
    let repeated = |set: &(Evaluated, EvalCases)| {
        let runs = [Run {
            evaluated: &set.0,
            cases: &set.1,
        }; 2];
        repeat(&RepeatInputs {
            source: Source::Replay,
            config: &repeat_config,
            manifest: &manifest,
            runs: &runs,
        })
        .unwrap()
    };

    // The repeat set: every new metric measured, reconciled, and pooled to
    // the report's own bits; an interval for each case-decomposable one,
    // `not-case-decomposable` for `qwk`.
    let base = evaluated(&bound, false, [2.0, 1.0, 0.0]);
    reconcile(&base.0, &base.1).unwrap();
    let report = repeated(&base);
    let all = cohort(&report, "all");
    let n = evaluate(&Inputs {
        manifest: &manifest,
        split: Split::FinalTest,
        config: &config(&Lodging, &["ranking"], None),
        adapter: &Lodging,
        bundles: &bundle_inputs,
        resolver: &NoExternal,
        replay: &replay,
        candidate: None,
    })
    .unwrap()
    .report
    .metrics
    .len();
    let new: Vec<&rustev_contract::eval_report::Metric> =
        base.0.report.metrics[n..].iter().collect();
    let names: Vec<&str> = new.iter().map(|m| m.name.as_str()).collect();
    for expected in [
        "ranking/offers/ndcg@10",
        "constraint/usd",
        "constraint/usd_all",
        "rubric/tone_high",
        "agreement/tone/qwk",
        "model/rubric/judged",
        "model/agreement/judge/mean_abs_diff",
        "model/agreement/judge/qwk",
    ] {
        assert!(names.contains(&expected), "{expected} in {names:?}");
    }
    // Every `model/` metric after every deterministic one (3.2.4).
    let first_model = names.iter().position(|m| m.starts_with("model/")).unwrap();
    assert!(names[first_model..].iter().all(|m| m.starts_with("model/")));
    for m in &new {
        let MetricValue::Measured { value, .. } = m.value else {
            panic!("{}: {:?}", m.name, m.value);
        };
        let r = metric_of(all, &m.name);
        if m.name.ends_with("/qwk") {
            assert_eq!(form_in_cases(&m.name, &base.1), None, "{}", m.name);
            assert_eq!(
                r.interval,
                IntervalDoc::Unknown {
                    reason: "not-case-decomposable".into(),
                    undefined: 0
                },
                "{}",
                m.name
            );
            assert_eq!(r.pooled, FigureDoc::Unknown("not-case-decomposable".into()));
            assert_eq!(r.runs, [FigureDoc::Value(value), FigureDoc::Value(value)]);
        } else {
            assert!(form_in_cases(&m.name, &base.1).is_some(), "{}", m.name);
            assert!(
                matches!(r.interval, IntervalDoc::Bounds { .. }),
                "{}: {:?}",
                m.name,
                r.interval
            );
            let FigureDoc::Value(pooled) = r.pooled else {
                panic!("{}: {:?}", m.name, r.pooled);
            };
            assert_eq!(pooled.to_bits(), value.to_bits(), "{}", m.name);
        }
    }

    // Selection over the ranking and the judge's rubric metric.
    let gate = SelectionGate::parse(
        json!({
            "schema": "rustev.selection-gate/1", "gate": "spec041", "per": "variant",
            "metrics": {"ranking/offers/ndcg@10": "higher_is_better",
                        "model/rubric/judged": "higher_is_better"},
            "min_comparable_coverage": "0", "min_labeled_coverage": "0",
            "require": [
                {"metric": "ranking/offers/ndcg@10", "not_worse_than": "baseline",
                 "within": "noise"},
                {"metric": "model/rubric/judged", "not_worse_than": "baseline",
                 "within": "noise"}
            ],
            "rank_by": ["ranking/offers/ndcg@10"]
        })
        .to_string()
        .as_bytes(),
    )
    .unwrap();
    let select = |config: &EvaluatorConfig, judged: [f64; 3]| {
        let b = evaluated(config, false, [2.0, 1.0, 0.0]);
        let c = evaluated(config, true, judged);
        let (br, cr) = (repeated(&b), repeated(&c));
        let b_runs = [Run {
            evaluated: &b.0,
            cases: &b.1,
        }; 2];
        let c_runs = [Run {
            evaluated: &c.0,
            cases: &c.1,
        }; 2];
        let inputs = |runs| RepeatInputs {
            source: Source::Replay,
            config: &repeat_config,
            manifest: &manifest,
            runs,
        };
        let baseline = record_baseline("lodging.v3", &inputs(&b_runs), &br, 0).unwrap();
        evaluate_selection(
            &gate,
            &baseline,
            &RepeatEvidence {
                report: &br,
                inputs: inputs(&b_runs),
            },
            &[NamedCandidate {
                name: "candidate",
                evidence: RepeatEvidence {
                    report: &cr,
                    inputs: inputs(&c_runs),
                },
            }],
        )
        .unwrap()
    };
    // The same judgments qualify and rank.
    let same = select(&bound, [2.0, 1.0, 0.0]);
    assert_eq!(same.candidates[0].verdict, Verdict::Qualifies);
    assert_eq!(same.exit_code(), 0);
    assert_eq!(same.ranked, ["candidate"]);
    // A lower judged level is worse beyond the zero replay band: rejected.
    let worse = select(&bound, [1.0, 1.0, 0.0]);
    assert_eq!(
        worse.candidates[0].verdict,
        Verdict::Rejected {
            clause: "require[1]".into()
        }
    );
    assert_eq!(worse.exit_code(), 11);
    // An opaque judge: its clause is unknown, never qualifies, while the
    // ranking clause still passes.
    let unknown = select(&opaque, [2.0, 1.0, 0.0]);
    assert_eq!(
        unknown.candidates[0].verdict,
        Verdict::Unknown {
            clause: "require[1]".into()
        }
    );
    assert_eq!(unknown.exit_code(), 12);
    let clause = |label: &str| {
        &unknown.candidates[0]
            .clauses
            .iter()
            .find(|c| c.clause == label)
            .unwrap()
            .result
    };
    assert!(matches!(clause("require[0]"), ClauseOutcome::Pass { .. }));
    assert!(matches!(
        clause("require[1]"),
        ClauseOutcome::Unknown { reason } if reason.contains("opaque scorer")
    ));
}

/// Spec 029's form of a metric over one run's case measures.
fn form_in_cases(metric: &str, cases: &EvalCases) -> Option<Form> {
    rustev_eval::eval_cases::form_in(metric, &[cases])
}

/// Spec 029, 3.2.5: one attempt of unknown charge makes the case's observed
/// cost unknown, never lower; its estimated cost stays known.
#[tokio::test(flavor = "current_thread")]
async fn an_unknown_charge_makes_the_observed_cost_unknown() {
    let mut s = support_run().await;
    s.config.cost_units_comparable = true;
    let measure = |bundles: &BTreeMap<String, ReplayBundle>, name: &str| {
        let (_, cases) = evaluated_with(&s, bundles, None);
        let case = cases.cases.iter().find(|c| c.case == "s-01").unwrap();
        case.measures[name].clone()
    };
    let mut charged = s.bundles.clone();
    rewrite_run(charged.get_mut("s-01").unwrap(), |run| {
        run.requests[0].attempts[0].cost.charge = rustev_contract::run::Charge::Unknown;
    });
    for (bundles, known) in [(&s.bundles, true), (&charged, false)] {
        let observed = measure(bundles, "cost_per_1000/observed");
        assert_eq!(
            matches!(observed, CaseMeasure::Mean { .. }),
            known,
            "{observed:?}"
        );
        let estimated = measure(bundles, "cost_per_1000/estimated");
        assert!(
            matches!(estimated, CaseMeasure::Mean { .. }),
            "{estimated:?}"
        );
    }
}
