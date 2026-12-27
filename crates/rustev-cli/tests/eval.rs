//! Spec 006, 3.8 to 3.10: evaluation reports through declarative adapters
//! for both reference tasks, as baseline and with a candidate; gates that
//! pass, fail and stay unknown; temperature fitting and qualification.
//! SYNTHETIC only: the numbers establish mechanics, never quality (R-04).

mod common;

use common::*;
use rustev_contract::Document;
use rustev_contract::Identified;
use rustev_contract::eval_report::{DatasetProvenance, Split};
use rustev_contract::snapshot::Snapshot;
use rustev_eval::config::{
    AdapterRules, Agreement, ConfigAdapter, Direction, EvaluatorConfig, Gate, MetricFormula,
};
use rustev_eval::dataset::{AdapterRef, DatasetCase, DatasetManifest, Label};
use rustev_eval::report::EvalDetail;
use serde_json::{Value as Json, json};

const LATER: &str = "1800003600000";

fn scope() -> Vec<String> {
    [
        "--tenant",
        "tenant-a",
        "--context-revision",
        "rev-1",
        "--principal-scope",
        "scope-p",
    ]
    .iter()
    .map(|x| x.to_string())
    .collect()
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
    split: Split,
}

fn support_cases() -> Vec<Case> {
    let c = |id, text, tier, f: &[i64], label, split| Case {
        id,
        snapshot: message(text, tier, f),
        label,
        split,
    };
    vec![
        c(
            "s-1",
            "the invoice total looks wrong",
            "free",
            &[],
            Some("billing"),
            Split::FinalTest,
        ),
        c(
            "s-2",
            "our api integration fails",
            "pro",
            &[],
            Some("integration_defect"),
            Split::FinalTest,
        ),
        c(
            "s-3",
            "I am locked out after 2fa",
            "enterprise",
            &[],
            Some("account_access"),
            Split::FinalTest,
        ),
        c(
            "s-4",
            "payment failed",
            "free",
            &[3],
            None,
            Split::FinalTest,
        ),
        c(
            "s-5",
            "just saying thanks",
            "free",
            &[],
            None,
            Split::FinalTest,
        ),
        c(
            "s-6",
            "refund please",
            "pro",
            &[],
            Some("billing"),
            Split::Calibration,
        ),
        c(
            "s-7",
            "sdk crashes",
            "pro",
            &[],
            Some("integration_defect"),
            Split::Calibration,
        ),
        c(
            "s-8",
            "cannot sign in",
            "pro",
            &[],
            Some("account_access"),
            Split::Calibration,
        ),
    ]
}

fn manifest(name: &str, adapter: &str, cases: &[Case]) -> DatasetManifest {
    DatasetManifest {
        schema: rustev_eval::dataset::DATASET.into(),
        name: name.into(),
        provenance: DatasetProvenance::Synthetic {
            generator: "rustev-cli tests, hand-authored".into(),
        },
        adapter: AdapterRef {
            name: adapter.into(),
            version: "1".into(),
        },
        cases: cases
            .iter()
            .map(|c| DatasetCase {
                id: c.id.into(),
                source: format!("src:{}", c.id),
                snapshot: c.snapshot.id().unwrap(),
                split: c.split,
                label: c.label.map_or(Label::Missing, |l| Label::Value(l.into())),
                subgroups: vec![],
                gold: None,
            })
            .collect(),
    }
}

fn formulas() -> Vec<MetricFormula> {
    [
        "coverage",
        "acceptance_coverage",
        "labeled_proposal_coverage",
        "error_among_accepted",
        "candidate_outcome_change",
        "mean_log_loss",
        "brier",
        "reliability",
        "latency_ms",
        "queue_ms",
        "cost_observed_units",
        "cost_estimated_units",
        "cost_unknown_attempts",
        "cost_liability_units",
    ]
    .iter()
    .map(|n| MetricFormula {
        name: n.to_string(),
        formula: format!("SYNTHETIC formula for {n}"),
    })
    .collect()
}

/// The rules digest the CLI binds for an adapter document (spec 014,
/// 3.1.4): over its canonical bytes, tagged with its schema.
fn adapter_rules(doc: &str) -> AdapterRules {
    let a: Json = serde_json::from_str(doc).unwrap();
    let bytes = rustev_contract::canonical::canonical_value_bytes(&a).unwrap();
    AdapterRules::Bound(
        rustev_contract::ids::ContentDigest::parse(&rustev_contract::canonical::tagged_digest(
            "rustev.task-adapter/1",
            &bytes,
        ))
        .unwrap(),
    )
}

/// A version 2 configuration binding the named adapter document's rules.
fn config(adapter: &str, params: &[&str], probability_step: Option<&str>) -> EvaluatorConfig {
    let gate = |name: &str, metric: &str, direction, tol: &str| Gate {
        name: name.into(),
        metric: metric.into(),
        direction,
        tolerance: dec(tol),
        min_comparable_coverage: dec("0.5"),
        min_labeled_coverage: dec("0"),
    };
    let mut fully_labeled = gate(
        "fully-labeled",
        "acceptance_coverage",
        Direction::HigherIsBetter,
        "0.1",
    );
    fully_labeled.min_labeled_coverage = dec("1");
    let doc = match adapter {
        "support-routing" => SUPPORT_ADAPTER,
        "lodging" => LODGING_ADAPTER,
        other => panic!("no adapter document for {other}"),
    };
    EvaluatorConfig {
        schema: rustev_eval::config::EVALUATOR_CONFIG_V2.into(),
        adapter: ConfigAdapter::v2(
            AdapterRef {
                name: adapter.into(),
                version: "1".into(),
            },
            adapter_rules(doc),
        ),
        label_interpretation: "SYNTHETIC authored label".into(),
        agreement: Agreement {
            params: params.iter().map(|s| s.to_string()).collect(),
        },
        probability_step: probability_step.map(Into::into),
        reliability_bins: vec![dec("0"), dec("0.5"), dec("1")],
        subgroups: vec![],
        latency_quantiles: vec![dec("0.5")],
        cost_units_comparable: false,
        metrics: formulas(),
        gates: vec![
            gate(
                "accept",
                "acceptance_coverage",
                Direction::HigherIsBetter,
                "0.1",
            ),
            gate(
                "error",
                "error_among_accepted",
                Direction::LowerIsBetter,
                "0",
            ),
            gate("latency", "latency_ms/p0.5", Direction::LowerIsBetter, "0"),
            fully_labeled,
        ],
        scorers: None,
        rubric_metrics: None,
        human_scales: None,
        agreements: None,
        origin: None,
        temperature_grid: vec![dec("0.5"), dec("1"), dec("1.5"), dec("2"), dec("3")],
    }
}

const SUPPORT_ADAPTER: &str = r#"{"schema":"rustev.task-adapter/1","name":"support-routing","version":"1",
"labels":{"values":["billing","integration_defect","account_access","other"],"prefixes":[]},
"rules":[{"action":"route_ticket","param":"queue","select":"enum",
"map":{"billing":"billing","billing-priority":"billing","engineering":"integration_defect","identity":"account_access"},
"otherwise":"other"}]}"#;

const LODGING_ADAPTER: &str = r#"{"schema":"rustev.task-adapter/1","name":"lodging","version":"1",
"labels":{"values":["none"],"prefixes":["c-"]},
"rules":[{"action":"present_ranked_lodging","param":"ranking","select":"first_ranked","map":{},"otherwise":null},
{"action":"no_eligible_lodging","label":"none"}]}"#;

/// Run every case with capture on into `bundles/<id>.json`.
fn capture_cases(s: &Scratch, task: &str, cases: &[Case]) {
    std::fs::create_dir_all(s.path("bundles")).unwrap();
    std::fs::create_dir_all(s.path("records")).unwrap();
    for c in cases {
        let snap = format!("snap-{}.json", c.id);
        s.write(&snap, &canonical(&c.snapshot));
        let mut a = run_args(task, c.id, &format!("records/{}.json", c.id));
        let i = a
            .iter()
            .position(|x| x == &format!("{task}.snapshot.json"))
            .unwrap();
        a[i] = snap;
        a.extend(
            [
                "--capture-bytes",
                "16777216",
                "--bundle-out",
                &format!("bundles/{}.json", c.id),
                "--now-ms",
                "1800000000000",
                "--retain",
                "embedded",
            ]
            .iter()
            .map(|x| x.to_string()),
        );
        a.extend(scope());
        let r = s.rustev_owned(&a);
        assert_eq!(r.code, 0, "{} {}", c.id, r.stdout_str());
    }
}

fn eval_args(dataset: &str, split: &str, config: &str, adapter: &str, out: &str) -> Vec<String> {
    let mut v: Vec<String> = [
        "eval",
        "--dataset",
        dataset,
        "--split",
        split,
        "--config",
        config,
        "--adapter",
        adapter,
        "--bundles",
        "bundles",
        "--now-ms",
        LATER,
        "--out",
        out,
    ]
    .iter()
    .map(|x| x.to_string())
    .collect();
    v.extend(scope());
    v
}

fn support_setup(s: &Scratch) {
    run_inputs(s);
    let cases = support_cases();
    capture_cases(s, "support", &cases);
    s.write(
        "support.dataset.json",
        &canonical(&manifest("support synthetic", "support-routing", &cases)),
    );
    s.write(
        "support.config.json",
        &canonical(&config("support-routing", &["queue"], Some("topic"))),
    );
    s.write("support.adapter.json", SUPPORT_ADAPTER.as_bytes());
}

fn detail(s: &Scratch, dir: &str) -> EvalDetail {
    EvalDetail::parse(&s.read(&format!("{dir}/detail.json"))).unwrap()
}

#[test]
fn a_support_baseline_report_reconciles_and_names_its_companions() {
    let s = Scratch::new("eval-support");
    support_setup(&s);
    std::fs::create_dir(s.path("base")).unwrap();
    let r = s.rustev_owned(&eval_args(
        "support.dataset.json",
        "final_test",
        "support.config.json",
        "support.adapter.json",
        "base",
    ));
    let j = r.expect(0, "reported");
    assert_eq!(j["candidate"], false);
    let d = detail(&s, "base");
    d.reconcile().unwrap();
    assert_eq!(d.cases.len(), 5);
    assert_eq!(d.count("coverage").unwrap().numerator, 5, "{d:?}");
    // The envelope, its detail and configuration are bound together.
    let report =
        rustev_contract::eval_report::EvalReport::parse(&s.read("base/report.json")).unwrap();
    assert_eq!(d.report, report.record_digest().unwrap());
    assert_eq!(
        j["report_digest"],
        report.record_digest().unwrap().to_string()
    );
    let cfg = EvaluatorConfig::parse(&s.read("base/config.json")).unwrap();
    assert_eq!(cfg.id().unwrap(), report.evaluator_config);
    assert_eq!(s.read("base/adapter.json"), {
        let a: Json = serde_json::from_str(SUPPORT_ADAPTER).unwrap();
        rustev_contract::canonical::canonical_value_bytes(&a).unwrap()
    });
    // Synthetic provenance is carried, never upgraded.
    assert!(String::from_utf8_lossy(&s.read("base/report.json")).contains("synthetic"));
    // Outputs are never overwritten.
    s.rustev_owned(&eval_args(
        "support.dataset.json",
        "final_test",
        "support.config.json",
        "support.adapter.json",
        "base",
    ))
    .expect(3, "io_error");
}

fn compile_with_temperature(s: &Scratch, temperature: &str, out: &str) -> String {
    let cal = rules_calibration(support_rules().artifact(), temperature);
    let cal_path = format!("cal-{temperature}.json");
    s.write(&cal_path, &canonical(&cal));
    let def = support_routing_builder(&cal).build().unwrap();
    let def_path = format!("def-{temperature}.json");
    s.write(&def_path, &canonical(&def));
    s.rustev(&[
        "plan",
        "compile",
        "--definition",
        &def_path,
        "--rules",
        "support.rules.json",
        "--calibration",
        &cal_path,
        "--out",
        out,
    ])
    .expect(0, "compiled");
    cal_path
}

#[test]
fn gates_pass_fail_and_stay_unknown() {
    let s = Scratch::new("eval-gates");
    support_setup(&s);
    for d in ["base", "same", "hot", "other-adapter"] {
        std::fs::create_dir(s.path(d)).unwrap();
    }
    s.rustev_owned(&eval_args(
        "support.dataset.json",
        "final_test",
        "support.config.json",
        "support.adapter.json",
        "base",
    ))
    .expect(0, "reported");
    let candidate_with = |plan: &str, cal: &str, out: &str, adapter: &str, config: &str| {
        let mut a = eval_args("support.dataset.json", "final_test", config, adapter, out);
        a.extend(
            [
                "--candidate-plan",
                plan,
                "--rules",
                "support.rules.json",
                "--calibration",
                cal,
            ]
            .iter()
            .map(|x| x.to_string()),
        );
        s.rustev_owned(&a).expect(0, "reported")
    };
    let candidate = |plan: &str, cal: &str, out: &str, adapter: &str| {
        candidate_with(plan, cal, out, adapter, "support.config.json")
    };
    // The same plan as a candidate, and a much hotter calibration that
    // flattens the topic distribution into escalations.
    candidate(
        "support.plan.json",
        "topic.calibration.json",
        "same",
        "support.adapter.json",
    );
    let hot = compile_with_temperature(&s, "50", "hot.plan.json");
    let j = candidate("hot.plan.json", &hot, "hot", "support.adapter.json");
    assert_eq!(j["candidate"], true);
    // A changed adapter rule under an unchanged name and version.
    let other = SUPPORT_ADAPTER.replace(
        "\"billing-priority\":\"billing\"",
        "\"billing-priority\":\"other\"",
    );
    s.write("other.adapter.json", other.as_bytes());
    // The support configuration binds the original rules: refused before
    // any case (spec 014, 3.2.2). The output directory exists, so the
    // refusal is the adapter's, not spec 072 3.2's.
    std::fs::create_dir(s.path("refused")).unwrap();
    let mut a = eval_args(
        "support.dataset.json",
        "final_test",
        "support.config.json",
        "other.adapter.json",
        "refused",
    );
    a.extend(
        [
            "--candidate-plan",
            "support.plan.json",
            "--rules",
            "support.rules.json",
        ]
        .iter()
        .map(|x| x.to_string()),
    );
    let r = s.rustev_owned(&a).expect(4, "invalid_input");
    assert!(r["detail"].to_string().contains("adapter rules"), "{r}");
    let mut other_cfg = config("support-routing", &["queue"], Some("topic"));
    other_cfg.adapter.rules = Some(adapter_rules(&other));
    s.write("other.config.json", &canonical(&other_cfg));
    candidate_with(
        "support.plan.json",
        "topic.calibration.json",
        "other-adapter",
        "other.adapter.json",
        "other.config.json",
    );
    // A rule change alone changes the configuration's identity.
    let id = |dir: &str| {
        rustev_contract::eval_report::EvalReport::parse(&s.read(&format!("{dir}/report.json")))
            .unwrap()
            .evaluator_config
    };
    assert_ne!(id("other-adapter"), id("same"));

    let gate = |cand: &str, name: &str| {
        s.rustev(&[
            "gate",
            "--baseline",
            "base",
            "--candidate",
            cand,
            "--gate",
            name,
        ])
    };
    gate("same", "accept").expect(0, "pass");
    // An unlabeled proposal (s-4) is below a minimum labeled coverage of 1.
    let f = gate("same", "fully-labeled").expect(11, "fail");
    assert!(
        f["reason"].as_str().unwrap().contains("labeled coverage"),
        "{f}"
    );
    // Every case escalates: no proposal to measure, so unknown, never pass.
    let u = gate("hot", "accept").expect(12, "unknown");
    assert!(
        u["reason"].as_str().unwrap().contains("zero denominator"),
        "{u}"
    );
    // A candidate's latency is never measured: unknown, never pass.
    gate("same", "latency").expect(12, "unknown");
    gate("same", "no-such-gate").expect(12, "unknown");
    let u = gate("other-adapter", "accept").expect(12, "unknown");
    assert!(u["reason"].as_str().unwrap().contains("adapter"), "{u}");
    // The baseline in the candidate's place: the roles do not hold.
    gate("base", "accept").expect(12, "unknown");
}

/// Spec 014, 3.4: `gate` compares the two adapter documents itself. Here the
/// configurations still bind equal rules, so only that comparison can tell.
#[test]
fn a_gate_compares_the_written_adapters_byte_for_byte() {
    let s = Scratch::new("eval-gate-adapters");
    support_setup(&s);
    let args = |out: &str| {
        std::fs::create_dir(s.path(out)).unwrap();
        eval_args(
            "support.dataset.json",
            "final_test",
            "support.config.json",
            "support.adapter.json",
            out,
        )
    };
    s.rustev_owned(&args("base")).expect(0, "reported");
    let mut candidate = args("same");
    candidate.extend(
        [
            "--candidate-plan",
            "support.plan.json",
            "--rules",
            "support.rules.json",
            "--calibration",
            "topic.calibration.json",
        ]
        .map(String::from),
    );
    s.rustev_owned(&candidate).expect(0, "reported");
    let gate = || {
        s.rustev(&[
            "gate",
            "--baseline",
            "base",
            "--candidate",
            "same",
            "--gate",
            "accept",
        ])
    };
    gate().expect(0, "pass");
    let mut adapter: Json = serde_json::from_slice(&s.read("same/adapter.json")).unwrap();
    adapter["rules"][0]["map"]["billing-priority"] = json!("other");
    s.write(
        "same/adapter.json",
        &rustev_contract::canonical::canonical_value_bytes(&adapter).unwrap(),
    );
    let u = gate().expect(12, "unknown");
    assert!(
        u["reason"]
            .as_str()
            .unwrap()
            .contains("different task adapters"),
        "{u}"
    );
}

#[test]
fn a_lodging_report_reads_rankings_through_the_adapter() {
    let s = Scratch::new("eval-lodging");
    run_inputs(&s);
    let snap = |cands: Vec<Json>| {
        lodging_snapshot(
            true,
            cands,
            vec![claim("k-1", "verified", "preference", NOW + DAY)],
        )
    };
    let cases = vec![
        Case {
            id: "l-1",
            snapshot: lodging_snapshot_default(),
            label: Some("c-1"),
            split: Split::FinalTest,
        },
        Case {
            id: "l-2",
            snapshot: snap(vec![candidate("c-9", "900", "USD", 1, false)]),
            label: Some("none"),
            split: Split::FinalTest,
        },
    ];
    capture_cases(&s, "lodging", &cases);
    s.write(
        "lodging.dataset.json",
        &canonical(&manifest("lodging synthetic", "lodging", &cases)),
    );
    s.write(
        "lodging.config.json",
        &canonical(&config("lodging", &[], None)),
    );
    s.write("lodging.adapter.json", LODGING_ADAPTER.as_bytes());
    std::fs::create_dir(s.path("out")).unwrap();
    let r = s.rustev_owned(&eval_args(
        "lodging.dataset.json",
        "final_test",
        "lodging.config.json",
        "lodging.adapter.json",
        "out",
    ));
    r.expect(0, "reported");
    let d = detail(&s, "out");
    d.reconcile().unwrap();
    assert_eq!(d.count("coverage").unwrap().numerator, 2, "{d:?}");
}

#[test]
fn eval_input_errors_stop_the_command() {
    let s = Scratch::new("eval-errors");
    support_setup(&s);
    std::fs::create_dir(s.path("o")).unwrap();
    // A candidate's dependencies without a candidate plan.
    let mut a = eval_args(
        "support.dataset.json",
        "final_test",
        "support.config.json",
        "support.adapter.json",
        "o",
    );
    a.extend(["--rules".into(), "support.rules.json".into()]);
    assert_eq!(s.rustev_owned(&a).code, 2);
    // An adapter of another name.
    s.write(
        "renamed.adapter.json",
        SUPPORT_ADAPTER
            .replace("support-routing", "other")
            .as_bytes(),
    );
    let r = s.rustev_owned(&eval_args(
        "support.dataset.json",
        "final_test",
        "support.config.json",
        "renamed.adapter.json",
        "o",
    ));
    r.expect(4, "invalid_input");
    // A case id that is not a bundle file name.
    let mut m = manifest("bad ids", "support-routing", &support_cases());
    m.cases[0].id = "../s-1".into();
    s.write("bad-ids.json", &canonical(&m));
    let r = s.rustev_owned(&eval_args(
        "bad-ids.json",
        "final_test",
        "support.config.json",
        "support.adapter.json",
        "o",
    ));
    assert!(
        r.expect(4, "invalid_input")["detail"]
            .as_str()
            .unwrap()
            .contains("bundle file name")
    );
    // 3.9.1: it starts with an alphanumeric and is at most 128 bytes.
    let longest = "a".repeat(128);
    let past = "a".repeat(129);
    for id in [".s-1", "-s-1", "_s-1", past.as_str(), longest.as_str()] {
        let mut m = manifest("shapes", "support-routing", &support_cases());
        m.cases[0].id = id.into();
        s.write("shapes.json", &canonical(&m));
        let r = s.rustev_owned(&eval_args(
            "shapes.json",
            "final_test",
            "support.config.json",
            "support.adapter.json",
            "o",
        ));
        // The longest valid id has no bundle, which is its case's to report.
        if id == longest {
            r.expect(0, "reported");
            for name in ["report", "detail", "config", "adapter"] {
                std::fs::remove_file(s.path(&format!("o/{name}.json"))).unwrap();
            }
            continue;
        }
        let j = r.expect(4, "invalid_input");
        assert!(
            j["detail"].as_str().unwrap().contains("bundle file name"),
            "{id}: {j}"
        );
    }
    // Case ids equal ignoring case.
    let mut m = manifest("case ids", "support-routing", &support_cases());
    m.cases[1].id = "S-1".into();
    s.write("case-ids.json", &canonical(&m));
    let r = s.rustev_owned(&eval_args(
        "case-ids.json",
        "final_test",
        "support.config.json",
        "support.adapter.json",
        "o",
    ));
    r.expect(4, "invalid_input");
    // Nothing was written by any failed run.
    assert_eq!(std::fs::read_dir(s.path("o")).unwrap().count(), 0);
}

#[test]
fn an_unusable_bundle_is_reported_per_case_not_fatal() {
    let s = Scratch::new("eval-unusable");
    support_setup(&s);
    // Absent, truncated, one byte past the document limit, a directory.
    std::fs::remove_file(s.path("bundles/s-3.json")).unwrap();
    s.write("bundles/s-2.json", b"{");
    s.write(
        "bundles/s-4.json",
        &vec![b' '; rustev_contract::limits::REPLAY_V1.max_bytes + 1],
    );
    std::fs::remove_file(s.path("bundles/s-5.json")).unwrap();
    std::fs::create_dir(s.path("bundles/s-5.json")).unwrap();
    std::fs::create_dir(s.path("o")).unwrap();
    s.rustev_owned(&eval_args(
        "support.dataset.json",
        "final_test",
        "support.config.json",
        "support.adapter.json",
        "o",
    ))
    .expect(0, "reported");
    let d = detail(&s, "o");
    d.reconcile().unwrap();
    for (id, reason) in [
        ("s-2", "bundle-corrupt"),
        ("s-3", "bundle-missing"),
        ("s-4", "bundle-oversized"),
        ("s-5", "bundle-inaccessible"),
    ] {
        let c = d.cases.iter().find(|c| c.case == id).unwrap();
        assert_eq!(c.outcome, "incomparable", "{c:?}");
        assert_eq!(c.reason.as_deref(), Some(reason), "{c:?}");
        assert_eq!(c.scope, None, "{c:?}");
    }
    // Inside the coverage denominator; s-1 is still evaluated.
    let cov = d.count("coverage").unwrap();
    assert_eq!((cov.numerator, cov.denominator), (1, 5));
    let s1 = d.cases.iter().find(|c| c.case == "s-1").unwrap();
    assert_ne!(s1.outcome, "incomparable", "{s1:?}");
}

/// Spec 015, 3.3.1: a bundle that exists and cannot be opened is
/// inaccessible, never missing, for `eval` and for `calibrate fit`.
#[cfg(unix)]
#[test]
fn a_bundle_that_cannot_be_opened_is_inaccessible_not_missing() {
    use std::os::unix::fs::PermissionsExt;
    let s = Scratch::new("eval-unreadable");
    support_setup(&s);
    for id in ["s-5", "s-7"] {
        let path = s.path(&format!("bundles/{id}.json"));
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
        // A privileged user opens the file anyway: nothing to observe.
        if std::fs::File::open(&path).is_ok() {
            return;
        }
    }
    std::fs::create_dir(s.path("o")).unwrap();
    s.rustev_owned(&eval_args(
        "support.dataset.json",
        "final_test",
        "support.config.json",
        "support.adapter.json",
        "o",
    ))
    .expect(0, "reported");
    let d = detail(&s, "o");
    let c = d.cases.iter().find(|c| c.case == "s-5").unwrap();
    assert_eq!(c.reason.as_deref(), Some("bundle-inaccessible"), "{c:?}");
    let mut fit: Vec<String> = [
        "calibrate",
        "fit",
        "--dataset",
        "support.dataset.json",
        "--config",
        "support.config.json",
        "--step",
        "topic",
        "--bundles",
        "bundles",
        "--now-ms",
        LATER,
        "--out",
        "fit",
    ]
    .map(String::from)
    .into();
    fit.extend(scope());
    std::fs::create_dir(s.path("fit")).unwrap();
    let j = s.rustev_owned(&fit).expect(0, "fitted");
    assert_eq!(j["fitted"], 2, "{j}");
    assert_eq!(j["skipped"], json!({ "bundle-inaccessible": 1 }), "{j}");
}

/// Spec 015, 3.1.1: only bytes past the document limit are oversized. A
/// valid bundle of exactly the limit is evaluated.
#[test]
fn a_bundle_of_exactly_the_document_limit_is_evaluated() {
    let s = Scratch::new("eval-at-limit");
    support_setup(&s);
    let mut bundle = s.read("bundles/s-1.json");
    bundle.resize(rustev_contract::limits::REPLAY_V1.max_bytes, b' ');
    s.write("bundles/s-1.json", &bundle);
    std::fs::create_dir(s.path("o")).unwrap();
    s.rustev_owned(&eval_args(
        "support.dataset.json",
        "final_test",
        "support.config.json",
        "support.adapter.json",
        "o",
    ))
    .expect(0, "reported");
    let d = detail(&s, "o");
    let c = d.cases.iter().find(|c| c.case == "s-1").unwrap();
    assert_ne!(c.outcome, "incomparable", "{c:?}");
}

/// Spec 015, 3.1.1 and 3.3.1: a version 1 bundle that parses and fails the
/// structural checks is corrupt, for `eval` and for `calibrate fit`.
#[test]
fn a_version_1_bundle_failing_its_structural_checks_is_corrupt() {
    let s = Scratch::new("eval-structure");
    support_setup(&s);
    for id in ["s-1", "s-7"] {
        let path = format!("bundles/{id}.json");
        let mut b: Json = serde_json::from_slice(&s.read(&path)).unwrap();
        assert_eq!(b["schema"], "rustev.replay/1");
        // The second supply repeats the first one's step and instance.
        b["supplies"][1] = b["supplies"][0].clone();
        b["supplies"][1]["sequence"] = json!(1);
        let bytes = serde_json::to_vec(&b).unwrap();
        let parsed = rustev_contract::replay::ReplayBundle::parse(&bytes).unwrap();
        assert!(parsed.check(None).is_err());
        s.write(&path, &bytes);
    }
    std::fs::create_dir(s.path("o")).unwrap();
    s.rustev_owned(&eval_args(
        "support.dataset.json",
        "final_test",
        "support.config.json",
        "support.adapter.json",
        "o",
    ))
    .expect(0, "reported");
    let d = detail(&s, "o");
    d.reconcile().unwrap();
    let c = d.cases.iter().find(|c| c.case == "s-1").unwrap();
    assert_eq!(c.outcome, "incomparable", "{c:?}");
    assert_eq!(c.reason.as_deref(), Some("bundle-corrupt"), "{c:?}");
    assert_eq!(c.scope, None, "{c:?}");
    let cov = d.count("coverage").unwrap();
    assert_eq!((cov.numerator, cov.denominator), (4, 5));

    let mut fit: Vec<String> = [
        "calibrate",
        "fit",
        "--dataset",
        "support.dataset.json",
        "--config",
        "support.config.json",
        "--step",
        "topic",
        "--bundles",
        "bundles",
        "--now-ms",
        LATER,
        "--out",
        "fit",
    ]
    .map(String::from)
    .into();
    fit.extend(scope());
    std::fs::create_dir(s.path("fit")).unwrap();
    let j = s.rustev_owned(&fit).expect(0, "fitted");
    assert_eq!(j["fitted"], 2, "{j}");
    assert_eq!(j["skipped"], json!({ "bundle-corrupt": 1 }), "{j}");
}

#[test]
fn fitting_uses_the_calibration_split_and_qualification_needs_lineage() {
    let s = Scratch::new("calibrate");
    support_setup(&s);
    std::fs::create_dir(s.path("fit")).unwrap();
    let mut a: Vec<String> = [
        "calibrate",
        "fit",
        "--dataset",
        "support.dataset.json",
        "--config",
        "support.config.json",
        "--step",
        "topic",
        "--bundles",
        "bundles",
        "--now-ms",
        LATER,
        "--out",
        "fit",
    ]
    .iter()
    .map(|x| x.to_string())
    .collect();
    a.extend(scope());
    // A corrupt calibration bundle is skipped by reason; the fit uses the
    // rest (spec 015, 3.2.3).
    let kept = s.read("bundles/s-7.json");
    s.write("bundles/s-7.json", b"[]");
    std::fs::create_dir(s.path("fit-corrupt")).unwrap();
    let mut c = a.clone();
    let at = c.iter().position(|x| x == "--out").unwrap() + 1;
    c[at] = "fit-corrupt".into();
    let j = s.rustev_owned(&c).expect(0, "fitted");
    assert_eq!(j["fitted"], 2, "{j}");
    assert_eq!(j["skipped"]["bundle-corrupt"], 1, "{j}");
    // A bundle of another snapshot is no sample of the case (3.10.1).
    s.write("bundles/s-7.json", &s.read("bundles/s-1.json"));
    std::fs::create_dir(s.path("fit-other")).unwrap();
    c[at] = "fit-other".into();
    let j = s.rustev_owned(&c).expect(0, "fitted");
    assert_eq!(j["fitted"], 2, "{j}");
    assert_eq!(j["skipped"]["dataset-mismatch"], 1, "{j}");
    s.write("bundles/s-7.json", &kept);
    let j = s.rustev_owned(&a).expect(0, "fitted");
    assert_eq!(j["fitted"], 3, "{j}");
    let fit = rustev_eval::fit::CalibrationFit::parse(&s.read("fit/calibration-fit.json")).unwrap();
    let cal =
        rustev_contract::calibration::CalibrationArtifact::parse(&s.read("fit/calibration.json"))
            .unwrap();
    assert_eq!(fit.calibration, cal.id().unwrap());
    assert_eq!(j["calibration"], cal.id().unwrap().to_string());
    assert_eq!(cal.binding.artifact, *support_rules().artifact());
    assert_eq!(fit.cases, vec!["s-6", "s-7", "s-8"]);
    // The grid winner is one of the configured temperatures.
    assert!(
        config("support-routing", &[], None)
            .temperature_grid
            .contains(&fit.temperature)
    );

    let q = |split: &str, with_fit: bool| {
        let mut a = vec![
            "calibrate",
            "qualify",
            "--calibration",
            "fit/calibration.json",
            "--dataset",
            "support.dataset.json",
            "--split",
            split,
        ];
        if with_fit {
            a.extend(["--fit", "fit/calibration-fit.json"]);
        }
        s.rustev(&a)
    };
    q("final_test", true).expect(0, "qualified");
    q("calibration", true).expect(11, "refused_qualification");
    q("final_test", false).expect(12, "unknown");
}

#[test]
fn a_fallback_output_is_never_fitted_as_the_primarys() {
    use rustev_contract::execution::{CostPolicy, Delay, FailureClass};
    let s = Scratch::new("calibrate-fallback");
    reference_inputs(&s);
    // A primary whose topic task always fails, and the original program
    // under another backend id as its declared runtime fallback.
    let mut primary: Json =
        serde_json::from_slice(&rules_fixture("support-routing.rules.json")).unwrap();
    for t in primary["tasks"].as_array_mut().unwrap() {
        if t["task"] == "support.frustration" {
            t["rules"] = json!([]);
            t["on_no_match"] = json!("fail");
        }
    }
    let mut fallback: Json =
        serde_json::from_slice(&rules_fixture("support-routing.rules.json")).unwrap();
    fallback["backend_id"] = json!("synthetic-rules-fallback");
    let primary = serde_json::to_vec(&primary).unwrap();
    let fallback = serde_json::to_vec(&fallback).unwrap();
    s.write("primary.rules.json", &primary);
    s.write("fallback.rules.json", &fallback);
    let p = rustev_backend_rules::RulesBackend::from_bytes(&primary).unwrap();
    let cal = rules_calibration(p.artifact(), "1.5");
    s.write("fb.calibration.json", &canonical(&cal));
    let mut def = support_routing_builder(&cal).build().unwrap();
    for st in &mut def.steps {
        if let rustev_contract::definition::StepBody::Semantic(d) = &mut st.body {
            d.backend.binding = rustev_contract::definition::BindingChoice::Backend(
                "synthetic-rules-support".into(),
            );
        }
    }
    s.write("fb.definition.json", &canonical(&def));
    let policy = execution(
        CostPolicy::Unlimited,
        vec![step_exec(
            "frustration",
            1,
            &[],
            Delay::None,
            &["synthetic-rules-fallback"],
            &[FailureClass::Permanent],
        )],
    );
    s.write("fb.execution.json", &canonical(&policy));
    let r = s.rustev(&[
        "plan",
        "compile",
        "--definition",
        "fb.definition.json",
        "--rules",
        "primary.rules.json",
        "--rules",
        "fallback.rules.json",
        "--calibration",
        "fb.calibration.json",
        "--execution",
        "fb.execution.json",
        "--out",
        "fb.plan.json",
    ]);
    r.expect(0, "compiled");
    let cases: Vec<Case> = support_cases()
        .into_iter()
        .filter(|c| c.split == Split::Calibration)
        // Labels of the fitted step's options.
        .map(|c| Case {
            label: Some("calm"),
            ..c
        })
        .collect();
    std::fs::create_dir_all(s.path("bundles")).unwrap();
    for c in &cases {
        let snap = format!("snap-{}.json", c.id);
        s.write(&snap, &canonical(&c.snapshot));
        let mut a: Vec<String> = [
            "run",
            "--plan",
            "fb.plan.json",
            "--rules",
            "primary.rules.json",
            "--rules",
            "fallback.rules.json",
            "--calibration",
            "fb.calibration.json",
            "--snapshot",
            &snap,
            "--evaluation-time",
            NOW_ARG,
            "--decision-id",
            c.id,
            "--record-out",
            &format!("{}.record.json", c.id),
            "--capture-bytes",
            "16777216",
            "--bundle-out",
            &format!("bundles/{}.json", c.id),
            "--now-ms",
            "1800000000000",
            "--retain",
            "embedded",
        ]
        .iter()
        .map(|x| x.to_string())
        .collect();
        a.extend(scope());
        assert_eq!(s.rustev_owned(&a).code, 0, "{}", c.id);
    }
    s.write(
        "fb.dataset.json",
        &canonical(&manifest("fallback synthetic", "support-routing", &cases)),
    );
    s.write(
        "fb.config.json",
        &canonical(&config("support-routing", &[], None)),
    );
    std::fs::create_dir(s.path("fit")).unwrap();
    let mut a: Vec<String> = [
        "calibrate",
        "fit",
        "--dataset",
        "fb.dataset.json",
        "--config",
        "fb.config.json",
        "--step",
        "frustration",
        "--bundles",
        "bundles",
        "--now-ms",
        LATER,
        "--out",
        "fit",
    ]
    .iter()
    .map(|x| x.to_string())
    .collect();
    a.extend(scope());
    // Every frustration output came from the fallback: nothing to fit.
    let j = s.rustev_owned(&a).expect(4, "invalid_input");
    assert!(j["detail"].as_str().unwrap().contains("Empty"), "{j}");
    assert!(!s.exists("fit/calibration.json"));
}

fn repeat_config(s: &Scratch) {
    // Fix synthetic input timing before evaluation, including its retained digest.
    // Output goldens themselves are never normalized.
    for case in support_cases() {
        let path = format!("bundles/{}.json", case.id);
        let mut bundle = rustev_contract::replay::ReplayBundle::parse(&s.read(&path)).unwrap();
        if let rustev_contract::retention::Retention::Retained { bytes, digest, .. } =
            &mut bundle.run.retention
        {
            let mut value: Json = serde_json::from_str(bytes).unwrap();
            normalize_timing(&mut value);
            let record =
                rustev_contract::run::RunRecord::parse(&serde_json::to_vec(&value).unwrap())
                    .unwrap();
            let raw = record.record_canonical().unwrap();
            *digest = rustev_contract::ids::ContentDigest::parse(
                &rustev_contract::canonical::tagged_digest(rustev_contract::schema::RUN, &raw),
            )
            .unwrap();
            *bytes = String::from_utf8(raw).unwrap();
        }
        s.write(&path, &bundle.canonical().unwrap());
    }
    s.write("repeat-config.json", json!({"schema":"rustev.repeat-config/1","bootstrap":{"method":"percentile-cluster/1","prng":"xoshiro256starstar-splitmix64/1","level":"0.95","resamples":1000,"seed":"29"},"noise":{"rule":{"k_sd":{"k":"2"}},"floor":"0","overrides":{}},"slices":[],"stability_metrics":["coverage"],"top_k":null}).to_string().as_bytes());
}
fn repeat_args(out: &str) -> Vec<String> {
    let mut a = eval_args(
        "support.dataset.json",
        "calibration",
        "support.config.json",
        "support.adapter.json",
        out,
    );
    a.extend(["--repeat-config", "repeat-config.json", "--repeat", "2"].map(str::to_owned));
    a
}

#[test]
fn repeat_eval_replay_captured_held_out_and_atomic_outputs() {
    let s = Scratch::new("repeat-eval");
    support_setup(&s);
    repeat_config(&s);
    for dir in ["a", "b", "captured", "held", "held2", "failed"] {
        std::fs::create_dir(s.path(dir)).unwrap();
    }
    // Preserve the required output directory in the harvested inputs.
    s.write("b/.keep", b"");
    let a = repeat_args("a");
    s.rustev_owned(&a).expect(0, "reported");
    let out = s.rustev_owned(&repeat_args("b"));
    let j = out.expect(0, "reported");
    common::cli_golden("repeat-reported.stdout", &out.stdout);
    common::cli_golden("repeat-report.json", &s.read("b/repeat.json"));
    assert_eq!(j["n"], 2);
    assert_eq!(j["source"], "replay");
    for name in [
        "dataset.json",
        "config.json",
        "adapter.json",
        "repeat-config.json",
        "repeat.json",
        "run-0.report.json",
        "run-0.detail.json",
        "run-0.cases.json",
        "run-1.report.json",
        "run-1.detail.json",
        "run-1.cases.json",
    ] {
        assert_eq!(s.read(&format!("a/{name}")), s.read(&format!("b/{name}")));
    }
    let mut captured = repeat_args("captured");
    captured.extend(["--bundles", "bundles"].map(str::to_owned));
    assert_eq!(
        s.rustev_owned(&captured).expect(0, "reported")["source"],
        "captured"
    );
    let mut held = repeat_args("held");
    let i = held.iter().position(|x| x == "calibration").unwrap();
    held[i] = "final_test".into();
    held.extend(
        [
            "--lineage",
            "release",
            "--ledger-new",
            "--ledger-out",
            "ledger.json",
        ]
        .map(str::to_owned),
    );
    s.rustev_owned(&held).expect(0, "reported");
    let ledger = s.read("ledger.json");
    let mut next = held.clone();
    let i = next.iter().position(|x| x == "held").unwrap();
    next[i] = "held2".into();
    let i = next.iter().position(|x| x == "--ledger-new").unwrap();
    next.splice(i..=i, ["--ledger".into(), "ledger.json".into()]);
    let i = next.iter().rposition(|x| x == "ledger.json").unwrap();
    next[i] = "ledger2.json".into();
    s.rustev_owned(&next).expect(0, "reported");
    assert_eq!(s.read("ledger.json"), ledger);
    let report: Json = serde_json::from_slice(&s.read("held2/repeat.json")).unwrap();
    assert_eq!(report["held_out"]["counted"]["count"], 2);
    let mut fail = repeat_args("failed");
    fail.extend(["--candidate-plan", "absent"].map(str::to_owned));
    s.write("failed/run-1.cases.json", b"keep");
    s.rustev_owned(&fail).expect(3, "io_error");
    assert!(!s.exists("failed/repeat.json"));
}

#[test]
fn repeat_usage_rules_precede_every_read() {
    let s = Scratch::new("repeat-usage");
    let basic = repeat_args("absent");
    let mutate = |remove: &[&str], extra: &[&str]| {
        let mut a = basic.clone();
        for flag in remove {
            let i = a.iter().position(|x| x == flag).unwrap();
            a.drain(i..i + 2);
        }
        a.extend(extra.iter().map(|s| s.to_string()));
        a
    };
    let cases = vec![
        mutate(
            &["--split"],
            &[
                "--split",
                "final_test",
                "--purpose",
                "optimization",
                "--lineage",
                "x",
                "--ledger-new",
                "--ledger-out",
                "l",
            ],
        ),
        mutate(&["--repeat-config"], &[]),
        mutate(&["--repeat"], &[]),
        mutate(&["--repeat"], &["--repeat", "0"]),
        mutate(&["--repeat"], &["--repeat", "65"]),
        mutate(&[], &["--purpose", "other"]),
        mutate(&[], &["--ledger-new"]),
        mutate(&["--split"], &["--split", "final_test"]),
        mutate(
            &["--split"],
            &["--split", "final_test", "--purpose", "optimization"],
        ),
        mutate(
            &["--split"],
            &["--split", "final_test", "--lineage", "x", "--ledger-new"],
        ),
        mutate(
            &["--split"],
            &[
                "--split",
                "final_test",
                "--lineage",
                "",
                "--ledger-new",
                "--ledger-out",
                "l",
            ],
        ),
        mutate(
            &["--split"],
            &[
                "--split",
                "final_test",
                "--lineage",
                "x",
                "--ledger-new",
                "--ledger",
                "l",
                "--ledger-out",
                "l2",
            ],
        ),
        mutate(&[], &["--bundles", "b", "--bundles", "c"]),
        mutate(&["--repeat-config", "--repeat"], &["--bundles", "b"]),
        mutate(
            &["--repeat-config", "--repeat"],
            &["--purpose", "measurement"],
        ),
        mutate(&[], &["--descriptor", "absent"]),
    ];
    for a in cases {
        let r = s.rustev_owned(&a);
        assert_eq!(r.code, 2, "{a:?}: {r:?}");
        assert!(r.stdout.is_empty());
    }
}

#[test]
fn repeat_candidates_publish_all_and_selection_uses_library_exit_codes() {
    let s = Scratch::new("repeat-candidates");
    support_setup(&s);
    repeat_config(&s);
    s.write("variants/z/plan.json", &s.read("support.plan.json"));
    s.write("variants/z/rules/rules.json", &s.read("support.rules.json"));
    s.write(
        "variants/z/calibrations/cal.json",
        &s.read("topic.calibration.json"),
    );
    s.write("comparison/.keep", b"");
    let mut a = repeat_args("comparison");
    a.insert(1, "candidates".into());
    a.extend(["--candidates", "variants"].map(str::to_owned));
    let compared = s.rustev_owned(&a);
    compared.expect(0, "compared");
    common::cli_golden("repeat-compared.stdout", &compared.stdout);
    common::cli_golden(
        "repeat-comparison.json",
        &s.read("comparison/comparison.json"),
    );
    common::cli_golden("repeat-comparison.md", &s.read("comparison/comparison.md"));
    assert!(s.exists("comparison/z/repeat.json"));
    assert!(s.exists("comparison/comparison.md"));
    s.rustev(&[
        "baseline",
        "record",
        "--name",
        "base",
        "--eval",
        "comparison",
        "--now-ms",
        "0",
        "--out",
        "baseline.json",
    ])
    .expect(0, "recorded");
    for (name, metric, clause, code, status) in [
        ("pass", "coverage", "not_worse_than", 0, "selected"),
        ("fail", "coverage", "better_than", 11, "none_qualified"),
        ("unknown", "latency_ms/p0.5", "better_than", 12, "unknown"),
    ] {
        let mut c = json!({"metric":metric,clause:"baseline"});
        if clause == "not_worse_than" {
            c["within"] = json!("noise");
        }
        s.write("gate.json",json!({"schema":"rustev.selection-gate/1","gate":"test","per":"variant","metrics":{metric:"higher_is_better"},"min_comparable_coverage":"0","min_labeled_coverage":"0","require":[c],"rank_by":[metric]}).to_string().as_bytes());
        s.rustev(&[
            "gate",
            "select",
            "--selection-gate",
            "gate.json",
            "--baseline",
            "baseline.json",
            "--baseline-eval",
            "comparison",
            "--candidates",
            "comparison",
            "--out",
            &format!("{name}.json"),
        ])
        .expect(code, status);
    }
}

#[test]
fn repeat_refuses_invalid_documents_and_rolls_back_failed_publication() {
    let s = Scratch::new("repeat-refusals");
    support_setup(&s);
    repeat_config(&s);
    for d in ["bad", "held", "failed", "multi"] {
        std::fs::create_dir(s.path(d)).unwrap();
    }
    let original = s.read("repeat-config.json");
    s.write("repeat-config.json", b"{}");
    s.rustev_owned(&repeat_args("bad"))
        .expect(4, "invalid_input");
    assert!(!s.exists("bad/repeat.json"));
    s.write("repeat-config.json", &original);
    let mut held = repeat_args("held");
    let i = held.iter().position(|x| x == "calibration").unwrap();
    held[i] = "final_test".into();
    held.extend(
        [
            "--lineage",
            "release",
            "--ledger-new",
            "--ledger-out",
            "ledger.json",
        ]
        .map(str::to_owned),
    );
    s.rustev_owned(&held).expect(0, "reported");
    let original = s.read("ledger.json");
    let mut ledger: Json = serde_json::from_slice(&original).unwrap();
    ledger["entries"][0]["prev"] = json!(format!("sha256:{:064x}", 1));
    s.write("broken.json", ledger.to_string().as_bytes());
    let mut a = held.clone();
    let i = a.iter().position(|x| x == "held").unwrap();
    a[i] = "failed".into();
    let i = a.iter().position(|x| x == "--ledger-new").unwrap();
    a.splice(i..=i, ["--ledger".into(), "broken.json".into()]);
    let i = a.iter().rposition(|x| x == "ledger.json").unwrap();
    a[i] = "next.json".into();
    s.rustev_owned(&a).expect(4, "invalid_input");
    assert!(!s.exists("failed/repeat.json"));
    assert_eq!(s.read("ledger.json"), original);
    let i = a.iter().position(|x| x == "broken.json").unwrap();
    a[i] = "ledger.json".into();
    let i = a.iter().position(|x| x == "next.json").unwrap();
    a[i] = "missing-parent/next.json".into();
    s.rustev_owned(&a).expect(3, "io_error");
    assert_eq!(std::fs::read_dir(s.path("failed")).unwrap().count(), 0);
    // A later invalid candidate leaves no candidate directory or baseline output.
    s.write("variants/a/plan.json", &s.read("support.plan.json"));
    s.write("variants/a/rules/rules.json", &s.read("support.rules.json"));
    s.write(
        "variants/a/calibrations/cal.json",
        &s.read("topic.calibration.json"),
    );
    s.write("variants/z/plan.json", b"{}");
    let mut a = repeat_args("multi");
    a.insert(1, "candidates".into());
    a.extend(["--candidates", "variants"].map(str::to_owned));
    s.rustev_owned(&a).expect(4, "invalid_input");
    assert_eq!(std::fs::read_dir(s.path("multi")).unwrap().count(), 0);
    std::fs::create_dir(s.path("multi/a")).unwrap();
    s.rustev_owned(&a).expect(3, "io_error");
}

// Spec 041, 3.10: version 3 evaluation through the CLI.

const LODGING_ADAPTER_V2: &str = r#"{"schema":"rustev.task-adapter/2","name":"lodging","version":"1",
"labels":{"values":["none"],"prefixes":["c-"]},
"rules":[{"action":"present_ranked_lodging","param":"ranking","select":"first_ranked","map":{},"otherwise":null},
{"action":"no_eligible_lodging","label":"none"}],
"measures":{"rankings":[{"name":"offers","param":"ranking","relevant_at_least":2,"gain":"exponential",
"metrics":["precision@2","ndcg@3","mrr"],"backfill_positions":0}],"constraints":[],"fields":[]}}"#;

fn tagged(schema: &str, bytes: &[u8]) -> rustev_contract::ids::ContentDigest {
    rustev_contract::ids::ContentDigest::parse(&rustev_contract::canonical::tagged_digest(
        schema, bytes,
    ))
    .unwrap()
}

/// A deterministic scorer: 1 when the lodging decision presented a
/// ranking, else 0.
struct Presented(rustev_eval::scoring::ScorerDescriptor);

impl rustev_eval::scores::Scorer for Presented {
    fn descriptor(&self) -> &rustev_eval::scoring::ScorerDescriptor {
        &self.0
    }
    fn score(
        &self,
        _: &rustev_eval::scores::CaseView,
        p: &rustev_eval::scores::ProposalView,
    ) -> rustev_eval::scores::ScoreOutcome {
        let presented = p.action == "present_ranked_lodging";
        rustev_eval::scores::ScoreOutcome::Score(if presented { 1.0 } else { 0.0 })
    }
}

/// The scorer of the cross-language fixture (spec 041, 3.9.2): 1 when the
/// lodging decision presented a ranking, else unscored with an ordinary
/// reason. `integrations/rustev-node/test/scorer.test.mjs` holds the same
/// scorer in TypeScript.
struct Shown(rustev_eval::scoring::ScorerDescriptor);

impl rustev_eval::scores::Scorer for Shown {
    fn descriptor(&self) -> &rustev_eval::scoring::ScorerDescriptor {
        &self.0
    }
    fn score(
        &self,
        _: &rustev_eval::scores::CaseView,
        p: &rustev_eval::scores::ProposalView,
    ) -> rustev_eval::scores::ScoreOutcome {
        if p.action == "present_ranked_lodging" {
            rustev_eval::scores::ScoreOutcome::Score(1.0)
        } else {
            rustev_eval::scores::ScoreOutcome::Unscored("not_presented".into())
        }
    }
}

/// The lodging cohort with gold under `rustev.dataset/2`, a version 2
/// adapter and a version 3 configuration declaring the `presented` scorer
/// and the `judge` scorer, whose judge plan is `judge_plan`.
fn v3_setup(s: &Scratch, judge_plan: &str) -> EvaluatorConfig {
    let snap = |cands: Vec<Json>| {
        lodging_snapshot(
            true,
            cands,
            vec![claim("k-1", "verified", "preference", NOW + DAY)],
        )
    };
    let cases = vec![
        Case {
            id: "l-1",
            snapshot: lodging_snapshot_default(),
            label: Some("c-1"),
            split: Split::FinalTest,
        },
        Case {
            id: "l-2",
            snapshot: snap(vec![candidate("c-9", "900", "USD", 1, false)]),
            label: Some("none"),
            split: Split::FinalTest,
        },
    ];
    capture_cases(s, "lodging", &cases);
    let mut m = manifest("lodging gold", "lodging", &cases);
    m.schema = rustev_eval::dataset::DATASET_V2.into();
    let gold: rustev_eval::gold::Gold = serde_json::from_value(json!({
        "relevance": {"c-1": 2, "c-2": 3, "c-3": 0}
    }))
    .unwrap();
    for c in &mut m.cases {
        c.gold = Some(gold.clone());
    }
    s.write("lodging.dataset.json", &canonical(&m));
    s.write("lodging.adapter.json", LODGING_ADAPTER_V2.as_bytes());
    let adapter: Json = serde_json::from_str(LODGING_ADAPTER_V2).unwrap();
    let adapter_bytes = rustev_contract::canonical::canonical_value_bytes(&adapter).unwrap();
    let measures = rustev_contract::canonical::canonical_value_bytes(&adapter["measures"]).unwrap();
    let mut c = serde_json::to_value(config("lodging", &[], None)).unwrap();
    c["schema"] = json!(rustev_eval::config::EVALUATOR_CONFIG_V3);
    c["adapter"]["rules"] = json!({"bound": tagged("rustev.task-adapter/2", &adapter_bytes)});
    c["adapter"]["measures"] = json!(tagged("rustev.task-adapter/2", &measures));
    for (name, formula) in [
        ("ranking", "per-case ranking measures over condensed lists"),
        ("rubric", "deterministic rubric metrics"),
        ("model", "model-derived metrics"),
    ] {
        c["metrics"]
            .as_array_mut()
            .unwrap()
            .push(json!({"name": name, "formula": format!("SYNTHETIC {formula}")}));
    }
    c["scorers"] = json!([
        {"id": "presented", "version": "1", "kind": "deterministic",
         "output": {"bounded": {"min": "0", "max": "1"}},
         "rules": {"bound": tagged("test", b"presented")}, "reads_gold": false},
        {"id": "judge", "version": "1", "kind": "model",
         "output": {"ordinal": {"levels": ["normal", "high", "urgent"]}},
         "rules": {"bound": tagged("test", b"judge")}, "reads_gold": false,
         "judge": {"plan": judge_plan, "artifacts": [],
                   "level_param": "priority", "subject_field": "ticket.message"}}
    ]);
    c["rubric_metrics"] = json!([
        {"name": "presented", "scorer": "presented", "aggregate": "mean"},
        {"name": "judged", "scorer": "judge", "aggregate": "mean_level_index"}
    ]);
    for k in ["human_scales", "agreements", "origin"] {
        c[k] = json!([]);
    }
    let config = EvaluatorConfig::parse(&serde_json::to_vec(&c).unwrap()).unwrap();
    config.check().unwrap();
    s.write("lodging.config.json", &canonical(&config));
    config
}

fn views_args(out: &str) -> Vec<String> {
    let mut a = eval_args(
        "lodging.dataset.json",
        "final_test",
        "lodging.config.json",
        "lodging.adapter.json",
        out,
    );
    a.insert(1, "views".into());
    a
}

fn metric<'a>(report: &'a Json, name: &str) -> &'a Json {
    report["metrics"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["name"] == name)
        .unwrap_or_else(|| panic!("no metric {name} in {report}"))
}

/// Spec 041 3.11 and spec 029 3.4: `eval --repeat-config` evaluates each
/// run with the adapter's measures, so a version 3 configuration is
/// accepted and the ranking metrics join every run's report and the case
/// measures the repeat reconciles.
#[test]
fn version_3_repeat_evaluates_the_measures_in_every_run() {
    let s = Scratch::new("eval-041-repeat");
    run_inputs(&s);
    v3_setup(&s, &format!("sha256:{}", "e".repeat(64)));
    s.write("repeat-config.json", json!({"schema":"rustev.repeat-config/1","bootstrap":{"method":"percentile-cluster/1","prng":"xoshiro256starstar-splitmix64/1","level":"0.95","resamples":1000,"seed":"41"},"noise":{"rule":{"k_sd":{"k":"2"}},"floor":"0","overrides":{}},"slices":[],"stability_metrics":["coverage"],"top_k":null}).to_string().as_bytes());
    std::fs::create_dir(s.path("repeated")).unwrap();
    let mut a = eval_args(
        "lodging.dataset.json",
        "final_test",
        "lodging.config.json",
        "lodging.adapter.json",
        "repeated",
    );
    a.extend(
        [
            "--repeat-config",
            "repeat-config.json",
            "--repeat",
            "2",
            "--lineage",
            "release",
            "--ledger-new",
            "--ledger-out",
            "ledger.json",
        ]
        .map(str::to_owned),
    );
    let j = s.rustev_owned(&a).expect(0, "reported");
    assert_eq!(
        (j["n"].as_u64(), j["source"].as_str()),
        (Some(2), Some("replay"))
    );
    for run in 0..2 {
        let report: Json =
            serde_json::from_slice(&s.read(&format!("repeated/run-{run}.report.json"))).unwrap();
        assert!(
            metric(&report, "ranking/offers/precision@2")["value"]["measured"].is_object(),
            "{report}"
        );
        let cases = String::from_utf8(s.read(&format!("repeated/run-{run}.cases.json"))).unwrap();
        assert!(cases.contains("ranking/offers/precision@2"), "{cases}");
    }
    assert!(
        String::from_utf8(s.read("repeated/repeat.json"))
            .unwrap()
            .contains("ranking/offers/ndcg@3")
    );
}

/// Spec 041, 3.10.2 and 3.10.3: `eval views` writes the views `eval`
/// computes; `eval --scores` reads a scorer's document and adds
/// `views.json` to `out`; a declared scorer without a document is unknown.
#[test]
fn version_3_eval_writes_views_and_reads_scores() {
    use rustev_eval::scores::{ScoreViews, Scores, score_views};
    let s = Scratch::new("eval-041-scores");
    run_inputs(&s);
    let plan_id = format!("sha256:{}", "e".repeat(64));
    let config = v3_setup(&s, &plan_id);
    let r = s.rustev_owned(&views_args("views.json"));
    let j = r.expect(0, "viewed");
    let views = ScoreViews::parse(&s.read("views.json")).unwrap();
    assert_eq!(
        j["views_digest"],
        views.record_digest().unwrap().to_string()
    );
    assert_eq!(j["cases"], 2);
    assert_eq!(views.config, config.id().unwrap());
    // The output file is never overwritten.
    s.rustev_owned(&views_args("views.json"))
        .expect(3, "io_error");

    let presented = Presented(config.scorers.as_ref().unwrap()[0].clone());
    let scores = score_views(&presented, &views).unwrap();
    s.write("presented.scores.json", &scores.record_canonical().unwrap());
    std::fs::create_dir(s.path("scored")).unwrap();
    let mut a = eval_args(
        "lodging.dataset.json",
        "final_test",
        "lodging.config.json",
        "lodging.adapter.json",
        "scored",
    );
    a.extend(["--scores".into(), "presented.scores.json".into()]);
    let j = s.rustev_owned(&a).expect(0, "reported");
    // `views.json` is the same document `eval views` wrote.
    assert_eq!(s.read("scored/views.json"), s.read("views.json"));
    assert_eq!(
        serde_json::from_slice::<Json>(&s.read("scored/adapter.json")).unwrap(),
        serde_json::from_str::<Json>(LODGING_ADAPTER_V2).unwrap()
    );
    let report: Json = serde_json::from_slice(&s.read("scored/report.json")).unwrap();
    assert_eq!(j["metrics"], report["metrics"]);
    assert!(metric(&report, "ranking/offers/precision@2")["value"].is_object());
    assert_eq!(
        metric(&report, "rubric/presented")["value"]["measured"]["n"],
        2,
        "{report}"
    );
    // The judge has no scores document: its metric is unknown.
    let judged = metric(&report, "model/rubric/judged");
    assert!(judged["value"]["unknown"].is_object(), "{judged}");
    let d = detail(&s, "scored");
    d.reconcile().unwrap();

    // Without `--scores`, every scorer's metric is unknown, and the views
    // are still written.
    std::fs::create_dir(s.path("unscored")).unwrap();
    s.rustev_owned(&eval_args(
        "lodging.dataset.json",
        "final_test",
        "lodging.config.json",
        "lodging.adapter.json",
        "unscored",
    ))
    .expect(0, "reported");
    assert_eq!(s.read("unscored/views.json"), s.read("views.json"));
    let report: Json = serde_json::from_slice(&s.read("unscored/report.json")).unwrap();
    assert!(metric(&report, "rubric/presented")["value"]["unknown"].is_object());

    // A scores document whose subjects are not this evaluation's is
    // refused, naming its code, and nothing is written.
    let mut other: Scores = scores.clone();
    other.entries.swap(0, 1);
    s.write("other.scores.json", &other.record_canonical().unwrap());
    std::fs::create_dir(s.path("refused")).unwrap();
    let mut a = eval_args(
        "lodging.dataset.json",
        "final_test",
        "lodging.config.json",
        "lodging.adapter.json",
        "refused",
    );
    a.extend(["--scores".into(), "other.scores.json".into()]);
    let j = s.rustev_owned(&a).expect(4, "invalid_input");
    assert_eq!(j["input"], "--scores");
    assert!(
        j["detail"].as_str().unwrap().contains("scores-mismatch"),
        "{j}"
    );
    assert_eq!(std::fs::read_dir(s.path("refused")).unwrap().count(), 0);

    // A version 1 adapter cannot declare a version 3 configuration's
    // measures.
    s.write("v1.adapter.json", LODGING_ADAPTER.as_bytes());
    let r = s.rustev_owned(&eval_args(
        "lodging.dataset.json",
        "final_test",
        "lodging.config.json",
        "v1.adapter.json",
        "refused",
    ));
    let j = r.expect(4, "invalid_input");
    assert!(
        j["detail"]
            .as_str()
            .unwrap()
            .contains("rustev.task-adapter/2"),
        "{j}"
    );
}

/// Spec 041, 3.10.2 and 3.10.5: `--scores` is a usage error with a version
/// 1 or 2 configuration, past 16 documents and with `--repeat-config`;
/// `eval views` needs a version 3 configuration.
#[test]
fn scores_usage_and_version_rules() {
    let s = Scratch::new("eval-041-usage");
    support_setup(&s);
    std::fs::create_dir(s.path("o")).unwrap();
    let base = eval_args(
        "support.dataset.json",
        "final_test",
        "support.config.json",
        "support.adapter.json",
        "o",
    );
    let with_scores = |n: usize| {
        let mut a = base.clone();
        for _ in 0..n {
            a.extend(["--scores".into(), "absent.scores.json".into()]);
        }
        a
    };
    let r = s.rustev_owned(&with_scores(1));
    assert_eq!(r.code, 2, "{}", r.stdout_str());
    assert!(r.stdout.is_empty());
    assert_eq!(s.rustev_owned(&with_scores(17)).code, 2);
    let mut a = with_scores(1);
    a.extend(["--repeat-config".into(), "repeat.json".into()]);
    assert_eq!(s.rustev_owned(&a).code, 2);
    assert_eq!(std::fs::read_dir(s.path("o")).unwrap().count(), 0);
    // `eval views` over a version 2 configuration is invalid input.
    let mut a = base.clone();
    a.insert(1, "views".into());
    *a.iter_mut().find(|x| *x == "o").unwrap() = "views.json".into();
    let j = s.rustev_owned(&a).expect(4, "invalid_input");
    assert_eq!(j["input"], "support.config.json");
    assert!(!s.exists("views.json"));
}

/// Spec 041, 3.10.4: `eval judge` reproduces each view's judge bundle and
/// writes the judge's scores, which `eval --scores` then reads.
#[test]
fn eval_judge_writes_scores_from_judge_bundles() {
    use rustev_eval::scores::{ScoreOutcome, ScoreViews, Scores};
    let s = Scratch::new("eval-041-judge");
    run_inputs(&s);
    // A sharp calibration: an unmatched message is confidently `other`,
    // so the judge proposes rather than escalating.
    let cal = compile_with_temperature(&s, "0.1", "judge.plan.json");
    let compiled = s
        .rustev(&[
            "plan",
            "show",
            "--plan",
            "judge.plan.json",
            "--rules",
            "support.rules.json",
            "--calibration",
            &cal,
        ])
        .expect(0, "ok");
    let plan_id = compiled["plan_id"].as_str().unwrap().to_string();
    v3_setup(&s, &plan_id);
    s.rustev_owned(&views_args("views.json"))
        .expect(0, "viewed");
    let views = ScoreViews::parse(&s.read("views.json")).unwrap();

    // l-1's judge run supplies its subject; l-2 has no bundle.
    std::fs::create_dir_all(s.path("judge-bundles")).unwrap();
    let mut snap = support_snapshot("pro", &[2, 5], 0);
    for e in &mut snap.entries {
        if e.field == "ticket.message" {
            e.value = json!(views.cases[0].subject.to_string());
        }
    }
    s.write("judge-snap.json", &canonical(&snap));
    let mut a: Vec<String> = [
        "run",
        "--plan",
        "judge.plan.json",
        "--rules",
        "support.rules.json",
        "--calibration",
        &cal,
        "--snapshot",
        "judge-snap.json",
        "--evaluation-time",
        NOW_ARG,
        "--decision-id",
        "judge-l-1",
        "--record-out",
        "judge-l-1.record.json",
        "--capture-bytes",
        "16777216",
        "--bundle-out",
        "judge-bundles/l-1.json",
        "--now-ms",
        "1800000000000",
        "--retain",
        "embedded",
    ]
    .iter()
    .map(|x| x.to_string())
    .collect();
    a.extend(scope());
    s.rustev_owned(&a).expect(0, "judged");

    let judge = |scorer: &str, out: &str| {
        let mut a: Vec<String> = [
            "eval",
            "judge",
            "--config",
            "lodging.config.json",
            "--views",
            "views.json",
            "--judge-plan",
            "judge.plan.json",
            "--rules",
            "support.rules.json",
            "--calibration",
            &cal,
            "--bundles",
            "judge-bundles",
            "--now-ms",
            LATER,
            "--scorer",
            scorer,
            "--out",
            out,
        ]
        .iter()
        .map(|x| x.to_string())
        .collect();
        a.extend(scope());
        s.rustev_owned(&a)
    };
    let j = judge("judge", "judge.scores.json").expect(0, "scored");
    let scores = Scores::parse(&s.read("judge.scores.json")).unwrap();
    assert_eq!(
        j["scores_digest"],
        scores.record_digest().unwrap().to_string()
    );
    assert_eq!(
        j["outcomes"],
        json!({"judge_bundle_missing": 1, "scored": 1})
    );
    assert_eq!(scores.views, views.record_digest().unwrap());
    assert!(matches!(scores.entries[0].outcome, ScoreOutcome::Score(_)));
    assert!(scores.entries[0].judge_run.is_some());

    // The judge's scores are read by `eval`.
    std::fs::create_dir(s.path("judged")).unwrap();
    let mut a = eval_args(
        "lodging.dataset.json",
        "final_test",
        "lodging.config.json",
        "lodging.adapter.json",
        "judged",
    );
    a.extend(["--scores".into(), "judge.scores.json".into()]);
    s.rustev_owned(&a).expect(0, "reported");
    let report: Json = serde_json::from_slice(&s.read("judged/report.json")).unwrap();
    assert_eq!(
        metric(&report, "model/rubric/judged")["value"]["measured"]["n"],
        1,
        "{report}"
    );

    // A scorer the configuration does not declare, and a deterministic
    // scorer, are refused as invalid input; nothing is written.
    let j = judge("absent", "x.json").expect(4, "invalid_input");
    assert_eq!(j["input"], "lodging.config.json");
    let j = judge("presented", "x.json").expect(4, "invalid_input");
    assert!(j["detail"].as_str().unwrap().contains("not-a-judge"), "{j}");
    assert!(!s.exists("x.json"));
    // Views computed under another configuration are refused.
    let mut other = views.clone();
    other.config =
        rustev_contract::ids::EvaluatorConfigId::parse(&format!("sha256:{}", "2".repeat(64)))
            .unwrap();
    s.write("other.views.json", &other.record_canonical().unwrap());
    let mut a: Vec<String> = [
        "eval",
        "judge",
        "--config",
        "lodging.config.json",
        "--views",
        "other.views.json",
        "--judge-plan",
        "judge.plan.json",
        "--rules",
        "support.rules.json",
        "--calibration",
        &cal,
        "--bundles",
        "judge-bundles",
        "--now-ms",
        LATER,
        "--scorer",
        "judge",
        "--out",
        "x.json",
    ]
    .iter()
    .map(|x| x.to_string())
    .collect();
    a.extend(scope());
    let j = s.rustev_owned(&a).expect(4, "invalid_input");
    assert_eq!(j["input"], "other.views.json");
}

/// The fixture's committed files: the inputs, then the outputs.
const SCORER_INPUTS: [&str; 5] = [
    "lodging.dataset.json",
    "lodging.config.json",
    "lodging.adapter.json",
    "bundles/l-1.json",
    "bundles/l-2.json",
];
const SCORER_OUTPUTS: [&str; 3] = ["views.json", "shown.scores.json", "report.json"];

/// Spec 041, 3.9.2: the fixture a TypeScript scorer reproduces byte for
/// byte through the Node binding
/// (`integrations/rustev-node/test/scorer.test.mjs`). Over the committed
/// inputs, the CLI's views, the Rust scorer's scores and the report read
/// with them must equal the committed outputs. `RUSTEV_BLESS=1` captures
/// the inputs afresh and rewrites every file.
#[test]
fn the_scorer_fixture_reproduces() {
    use rustev_eval::scores::{ScoreViews, score_views};
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden/scorer");
    let bless = std::env::var("RUSTEV_BLESS").as_deref() == Ok("1");
    let s = Scratch::new("eval-041-fixture");
    if bless {
        run_inputs(&s);
        v3_setup(&s, &format!("sha256:{}", "e".repeat(64)));
    } else {
        for name in SCORER_INPUTS {
            s.write(name, &std::fs::read(root.join(name)).unwrap());
        }
    }
    s.rustev_owned(&views_args("views.json"))
        .expect(0, "viewed");
    let views = ScoreViews::parse(&s.read("views.json")).unwrap();
    let config = EvaluatorConfig::parse(&s.read("lodging.config.json")).unwrap();
    let shown = Shown(config.scorers.as_ref().unwrap()[0].clone());
    let scores = score_views(&shown, &views).unwrap();
    s.write("shown.scores.json", &scores.record_canonical().unwrap());
    std::fs::create_dir(s.path("scored")).unwrap();
    let mut a = eval_args(
        "lodging.dataset.json",
        "final_test",
        "lodging.config.json",
        "lodging.adapter.json",
        "scored",
    );
    a.extend(["--scores".into(), "shown.scores.json".into()]);
    s.rustev_owned(&a).expect(0, "reported");
    s.write("report.json", &s.read("scored/report.json"));
    let report: Json = serde_json::from_slice(&s.read("report.json")).unwrap();
    let presented = metric(&report, "rubric/presented");
    assert_eq!(presented["value"]["measured"]["n"], 1, "{presented}");
    for name in SCORER_INPUTS.iter().chain(&SCORER_OUTPUTS) {
        if bless {
            let p = root.join(name);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, s.read(name)).unwrap();
        }
        assert_eq!(
            s.read(name),
            std::fs::read(root.join(name)).unwrap(),
            "fixture {name}"
        );
    }
}

/// 3.10.1: cases reproduced under two plans are never fitted together.
#[test]
fn cases_of_different_plans_are_not_fitted_together() {
    let s = Scratch::new("calibrate-plans");
    support_setup(&s);
    // One calibration case captured again under another calibration's plan.
    let cal = compile_with_temperature(&s, "3", "other.plan.json");
    let mut a: Vec<String> = [
        "run",
        "--plan",
        "other.plan.json",
        "--rules",
        "support.rules.json",
        "--calibration",
        &cal,
        "--snapshot",
        "snap-s-7.json",
        "--evaluation-time",
        NOW_ARG,
        "--decision-id",
        "s-7",
        "--record-out",
        "other.record.json",
        "--capture-bytes",
        "16777216",
        "--bundle-out",
        "other.bundle.json",
        "--now-ms",
        "1800000000000",
        "--retain",
        "embedded",
    ]
    .map(String::from)
    .to_vec();
    a.extend(scope());
    s.rustev_owned(&a).expect(0, "judged");
    std::fs::rename(s.path("other.bundle.json"), s.path("bundles/s-7.json")).unwrap();
    std::fs::create_dir(s.path("fit")).unwrap();
    let mut a: Vec<String> = [
        "calibrate",
        "fit",
        "--dataset",
        "support.dataset.json",
        "--config",
        "support.config.json",
        "--step",
        "topic",
        "--bundles",
        "bundles",
        "--now-ms",
        LATER,
        "--out",
        "fit",
    ]
    .map(String::from)
    .to_vec();
    a.extend(scope());
    let j = s.rustev_owned(&a).expect(4, "invalid_input");
    assert!(
        j["detail"].as_str().unwrap().contains("different plans"),
        "{j}"
    );
    assert_eq!(std::fs::read_dir(s.path("fit")).unwrap().count(), 0);
}

/// 3.3.2 and spec 015, 3.3.2: one command reads at most 256 MiB, and an
/// exhausted budget stops it instead of counting against a case.
#[test]
fn an_exhausted_read_budget_stops_the_command() {
    let limit = rustev_contract::limits::REPLAY_V1.max_bytes;
    let count = 256 * 1024 * 1024 / limit;
    let s = Scratch::new("eval-budget");
    s.write("support.adapter.json", SUPPORT_ADAPTER.as_bytes());
    s.write(
        "support.config.json",
        &canonical(&config("support-routing", &["queue"], Some("topic"))),
    );
    std::fs::create_dir(s.path("bundles")).unwrap();
    std::fs::create_dir(s.path("o")).unwrap();
    let mut m = manifest("budget", "support-routing", &support_cases()[..1]);
    let case = m.cases.remove(0);
    for i in 0..count {
        let id = format!("s-{i}");
        // Sparse: each is read whole and is no bundle.
        let f = std::fs::File::create(s.path(&format!("bundles/{id}.json"))).unwrap();
        f.set_len(limit as u64).unwrap();
        m.cases.push(DatasetCase { id, ..case.clone() });
    }
    s.write("support.dataset.json", &canonical(&m));
    let a = eval_args(
        "support.dataset.json",
        "final_test",
        "support.config.json",
        "support.adapter.json",
        "o",
    );
    // The bundles alone are the whole budget; the other inputs pass it.
    let j = s.rustev_owned(&a).expect(3, "io_error");
    assert_eq!(j["path"], format!("bundles/s-{}.json", count - 1));
    assert!(j["detail"].as_str().unwrap().contains("budget"), "{j}");
    assert_eq!(std::fs::read_dir(s.path("o")).unwrap().count(), 0);
    // One bundle fewer fits: every case is read, and the library answers.
    std::fs::remove_file(s.path("bundles/s-0.json")).unwrap();
    let j = s.rustev_owned(&a).expect(4, "invalid_input");
    assert_eq!(j["detail"], "EmptySplit", "no bundle is usable: {j}");
    // Spec 015, section 5: of a larger file only the limit plus one byte is
    // read, so one bundle cannot use up the budget.
    let f = std::fs::File::create(s.path("bundles/s-1.json")).unwrap();
    f.set_len(512 * 1024 * 1024).unwrap();
    let j = s.rustev_owned(&a).expect(4, "invalid_input");
    assert_eq!(j["detail"], "EmptySplit", "{j}");
}
