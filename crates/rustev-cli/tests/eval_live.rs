//! SYNTHETIC fixtures only: live rules execution without network access.
mod common;
use common::Scratch;
use rustev_cli::{Context, Exit, execute};
use rustev_contract::calibration::CalibrationArtifact;
use rustev_contract::definition::Definition;
use rustev_contract::{Document, Identified};
use rustev_live::journal::{BudgetKind, SpendJournal, SystemClock};
use serde_json::{Value, json};
use std::sync::Arc;

/// A decision's deadline runs on the real clock and covers the journal's disk
/// writes before a call is sent. These tests are not about that deadline, so
/// theirs is one a slow disk does not reach; the package's own is 2,000 ms.
const DEADLINE_MS: u64 = 600_000;

/// The support-routing definition with [`DEADLINE_MS`].
fn live_definition() -> (Definition, CalibrationArtifact) {
    let (mut definition, calibration) = common::support_definition();
    definition.limits.deadline_ms = DEADLINE_MS;
    (definition, calibration)
}

struct Fixture {
    s: Scratch,
    args: Vec<String>,
}
impl Fixture {
    fn new() -> Self {
        let s = Scratch::new("eval-live");
        let (definition, calibration) = live_definition();
        s.write("definition.json", &definition.canonical().unwrap());
        s.write(
            "candidates/a/rules/support.json",
            &common::rules_fixture("support-routing.rules.json"),
        );
        s.write(
            "candidates/a/calibrations/topic.json",
            &calibration.canonical().unwrap(),
        );
        let path = |name: &str| s.path(name).to_str().unwrap().to_owned();
        let compiled = execute(
            &[
                "plan".into(),
                "compile".into(),
                "--definition".into(),
                path("definition.json"),
                "--rules".into(),
                path("candidates/a/rules/support.json"),
                "--calibration".into(),
                path("candidates/a/calibrations/topic.json"),
                "--out".into(),
                path("candidates/a/plan.json"),
            ],
            &Context::default(),
        );
        assert_eq!(compiled.code, 0, "{compiled:?}");
        let snapshot = common::support_snapshot_default();
        let probe = common::support_snapshot("basic", &[1], 0);
        for case in ["one", "two"] {
            s.write(
                &format!("snapshots/{case}.json"),
                &snapshot.canonical().unwrap(),
            );
        }
        s.write("probe.json", &probe.canonical().unwrap());
        let backend = common::support_rules();
        let identity =
            json!({"backend_id":"synthetic-rules-support", "artifact":backend.artifact()});
        let config = json!({"schema":"rustev.live-config/1", "budget":"testing", "run_cap_units":1,
            "repeats":1, "evaluation_time":{"fixed":{"ms":common::NOW}},
            "bindings":[{"identity":identity,"cost_unit":"none","max_in_flight":1,"min_interval_ms":0,
                "case_deadline_ms":DEADLINE_MS,"rate_limit_pause_max_ms":0}], "acquisitions":{},
            "probe":{"calls":1,"interval_ms":0,"snapshot":path("probe.json"),"digest":probe.id().unwrap(),"provenance":"synthetic"},
            "authorize":[{"backend_id":"synthetic-rules-support","artifact":backend.artifact(),
                "operations":["classify","proposition","rubric","rank"],"max_exposure_units":100000}]});
        s.write("live.json", &serde_json::to_vec(&config).unwrap());
        let dataset = json!({"schema":"rustev.dataset/1","name":"SYNTHETIC live","provenance":{"synthetic":{"generator":"SYNTHETIC tests"}},
            "adapter":{"name":"test","version":"1"}, "cases":[
                {"id":"one","source":"one","snapshot":snapshot.id().unwrap(),"split":"training","label":"missing","subgroups":[]},
                {"id":"two","source":"two","snapshot":snapshot.id().unwrap(),"split":"training","label":"missing","subgroups":[]}]});
        s.write("dataset.json", &serde_json::to_vec(&dataset).unwrap());
        s.write("adapter.json", br#"{"schema":"rustev.task-adapter/1","name":"test","version":"1","labels":{"values":["yes"],"prefixes":[]},"rules":[{"action":"route_ticket","label":"yes"}]}"#);
        s.write("config.json", br#"{"schema":"rustev.evaluator-config/1","adapter":{"name":"test","version":"1"},"label_interpretation":"SYNTHETIC","agreement":{"params":[]},"probability_step":null,"reliability_bins":["0","1"],"subgroups":[],"latency_quantiles":[],"cost_units_comparable":false,"metrics":[],"gates":[],"temperature_grid":[]}"#);
        s.write("repeat.json", br#"{"schema":"rustev.repeat-config/1","bootstrap":{"method":"percentile-cluster/1","prng":"xoshiro256starstar-splitmix64/1","level":"0.95","resamples":1000,"seed":"1"},"noise":{"rule":"interval_width","floor":"0","overrides":{}},"slices":[],"stability_metrics":["outcome_agreement"],"top_k":null}"#);
        let mut args: Vec<String> = [
            "eval",
            "live",
            "--live",
            "--run-id",
            "synthetic",
            "--split",
            "training",
            "--now-ms",
            "1790164800000",
            "--scope",
            "tenant-only",
            "--tenant",
            "synthetic",
            "--context-revision",
            "1",
        ]
        .map(String::from)
        .to_vec();
        for (flag, file) in [
            ("live-config", "live.json"),
            ("journal", "journal.jsonl"),
            ("dataset", "dataset.json"),
            ("config", "config.json"),
            ("adapter", "adapter.json"),
            ("repeat-config", "repeat.json"),
            ("candidates", "candidates"),
            ("snapshots", "snapshots"),
            ("out", "out"),
        ] {
            args.extend([format!("--{flag}"), path(file)]);
        }
        Self { s, args }.with_reporting()
    }
    /// The command's exit says only that a probe failed, so its report goes to
    /// the test's output, which is shown when the test fails.
    fn run(&self) -> Exit {
        let result = execute(&self.args, &Context::default());
        if result.code == 15 {
            eprintln!("probe: {}", self.json("out/live-run.json")["probe"]);
        }
        result
    }
    fn json(&self, file: &str) -> Value {
        serde_json::from_slice(&self.s.read(file)).unwrap()
    }
    fn change(&self, file: &str, edit: impl FnOnce(&mut Value)) {
        let mut doc = self.json(file);
        edit(&mut doc);
        self.s.write(file, &serde_json::to_vec(&doc).unwrap());
    }
    fn pending(&self) {
        let summary = self.json("out/live-run.json");
        assert_eq!(summary["counts"]["pending"], 2);
        assert_eq!(summary["counts"]["completed"], 0);
        assert!(summary["cases"].as_array().unwrap().is_empty());
        for item in self.json("out/checkpoint.json")["items"]
            .as_array()
            .unwrap()
        {
            assert_eq!(item["states"], json!(["pending"]));
        }
        let journal = String::from_utf8(self.s.read("journal.jsonl")).unwrap();
        assert!(!journal.contains("live/synthetic/a/"), "{journal}");
    }
}
fn expect(result: &Exit, code: u8, text: &str) {
    assert_eq!(result.code, code, "{result:?}");
    assert!(
        String::from_utf8_lossy(&result.stdout).contains(text),
        "{result:?}"
    );
}
#[test]
fn usage_precedes_reads_and_output_creation() {
    let f = Fixture::new();
    for flag in [
        "live",
        "live-config",
        "journal",
        "out",
        "run-id",
        "dataset",
        "split",
        "config",
        "adapter",
        "candidates",
        "repeat-config",
    ] {
        let mut args = f.args.clone();
        let i = args.iter().position(|s| s == &format!("--{flag}")).unwrap();
        args.remove(i);
        if flag != "live" {
            args.remove(i);
        }
        assert_eq!(execute(&args, &Context::default()).code, 2, "{flag}");
    }
    for flags in [
        vec!["--repeat", "2"],
        vec!["--captures", "missing"],
        vec!["--bundles", "missing"],
    ] {
        let mut args = f.args.clone();
        args.extend(flags.into_iter().map(String::from));
        assert_eq!(execute(&args, &Context::default()).code, 2);
    }
    assert!(!f.s.exists("journal.jsonl"));
    assert!(!f.s.exists("out"));
}
#[test]
fn probe_only_has_no_dataset_dispatches() {
    let mut f = Fixture::new();
    f.args.push("--probe-only".into());
    expect(&f.run(), 0, "probed synthetic run_spend=0");
    assert!(f.json("out/live-run.json")["probe"].is_object());
    f.pending();
}
#[test]
fn two_cases_publish_records_and_one_summary_line_with_zero_spend() {
    let f = Fixture::new();
    let result = f.run();
    expect(&result, 0, "evaluated_live synthetic");
    // Rules cost units measure work, not money: cost_unit none spends zero even with a cap of 1.
    assert_eq!(
        String::from_utf8(result.stdout).unwrap(),
        "evaluated_live synthetic run_spend=0 headroom=10000000000 completed=2 unavailable=0 refused=0 interrupted=0 pending=0 new_journal\n"
    );
    assert!(f.s.exists("out/checkpoint.json"));
    let entries: Vec<_> = std::fs::read_dir(f.s.path("out/cases"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        entries.iter().filter(|n| n.ends_with(".live.json")).count(),
        2
    );
    assert_eq!(
        entries.iter().filter(|n| n.ends_with(".run.json")).count(),
        2
    );
    assert_eq!(f.json("out/live-run.json")["counts"]["completed"], 2);
}
#[test]
fn empty_authorization_fails_probe_and_leaves_every_item_pending() {
    let f = Fixture::new();
    f.change("live.json", |c| c["authorize"] = json!([]));
    expect(&f.run(), 15, "probe_failed synthetic");
    f.pending();
}
#[test]
fn locked_journal_is_io_error_before_dispatch() {
    let f = Fixture::new();
    let _journal = SpendJournal::open(
        f.s.path("journal.jsonl"),
        BudgetKind::Testing,
        Arc::new(SystemClock),
    )
    .unwrap();
    let before = f.s.read("journal.jsonl");
    expect(&f.run(), 3, "journal-locked");
    assert_eq!(before, f.s.read("journal.jsonl"));
    assert!(!f.s.exists("out/live-run.json"));
}
#[test]
fn real_declaration_without_admission_is_rejected_before_journal() {
    let f = Fixture::new();
    // The content remains SYNTHETIC; only the provenance declaration exercises admission.
    f.change("dataset.json", |d| d["provenance"] = json!({"real":{"source":"SYNTHETIC","license":"test","labeling":"test","limitations":"synthetic only"}}));
    expect(&f.run(), 4, "data-not-admitted");
    assert!(!f.s.exists("journal.jsonl"));
    assert!(!f.s.exists("out"));
}
#[test]
fn final_test_is_refused_before_reads_with_valid_ledger_flags() {
    let f = Fixture::new();
    let mut args = f.args.clone();
    let i = args.iter().position(|s| s == "training").unwrap();
    args[i] = "final_test".into();
    for (flag, file) in [
        ("lineage", "lineage.json"),
        ("ledger-new", "ledger.json"),
        ("ledger-out", "ledger-out.json"),
    ] {
        args.extend([
            format!("--{flag}"),
            f.s.path(file).to_str().unwrap().to_owned(),
        ]);
    }
    let result = execute(&args, &Context::default());
    assert_eq!(result.code, 2, "{result:?}");
    assert!(!f.s.exists("journal.jsonl"));
    assert!(!f.s.exists("out"));
    assert!(!f.s.exists("ledger-out.json"));
}
#[test]
fn missing_snapshot_is_unavailable_but_identity_mismatch_is_pre_journal() {
    let f = Fixture::new();
    std::fs::remove_file(f.s.path("snapshots/one.json")).unwrap();
    expect(&f.run(), 0, "completed=1 unavailable=1");
    let f = Fixture::new();
    f.s.write("snapshots/one.json", &f.s.read("probe.json"));
    expect(&f.run(), 4, "identity-mismatch");
    assert!(!f.s.exists("journal.jsonl"));
}

impl Fixture {
    fn bundles(&mut self) {
        let snapshot = common::support_snapshot_default();
        let plan = self.json("candidates/a/plan.json");
        let digest = snapshot.record_digest().unwrap();
        let expires = common::NOW + 100_000;
        let retained = |schema: &str| {
            json!({"document_schema":schema,"identity":null,
            "retention":{"external":{"reference":"never-read","digest":digest,"expires_at_ms":expires}}})
        };
        let bundle = json!({"schema":"rustev.replay/1","decision_id":"SYNTHETIC source",
            "scope":{"mode":"tenant_only","tenant":"synthetic","context_revision":"1"},
            "created_at_ms":common::NOW,"expires_at_ms":expires,"evaluation_time_ms":common::NOW,
            "plan_id":rustev_contract::plan::Plan::parse(&serde_json::to_vec(&plan).unwrap()).unwrap().id().unwrap(),
            "plan":retained(rustev_contract::schema::PLAN),"descriptors":[],"calibrations":[],
            "snapshot_id":snapshot.id().unwrap(),"snapshot":{"document_schema":"rustev.snapshot/1","identity":snapshot.id().unwrap(),
                "retention":{"retained":{"bytes":String::from_utf8(snapshot.record_canonical().unwrap()).unwrap(),"digest":digest,"expires_at_ms":expires}}},
            "run":retained("rustev.run/1"),"capture":"disabled","supplies":[]});
        rustev_contract::replay::ReplayBundle::parse(&serde_json::to_vec(&bundle).unwrap())
            .unwrap()
            .check(None)
            .unwrap();
        for id in ["one", "two"] {
            self.s.write(
                &format!("bundles/{id}.json"),
                &serde_json::to_vec(&bundle).unwrap(),
            );
        }
        let i = self.args.iter().position(|s| s == "--snapshots").unwrap();
        self.args[i] = "--bundles".into();
        self.args[i + 1] = self.s.path("bundles").to_str().unwrap().into();
        self.change("live.json", |c| c["evaluation_time"] = json!("source"));
    }
}
#[test]
fn bundles_use_retained_snapshot_and_time_without_restoring_source_execution() {
    let mut f = Fixture::new();
    f.bundles();
    f.change("bundles/two.json", |b| {
        b["schema"] = json!("rustev.replay/2");
        b["plan"]["document_schema"] = json!(rustev_contract::schema::PLAN_V3);
        b["run"]["document_schema"] = json!(rustev_contract::schema::RUN_V3);
    });
    expect(&f.run(), 0, "completed=2 unavailable=0");
}
#[test]
fn expired_corrupt_and_inaccessible_bundles_are_unavailable() {
    let mut f = Fixture::new();
    f.bundles();
    let i = f.args.iter().position(|s| s == "--now-ms").unwrap();
    f.args[i + 1] = (common::NOW + 100_000).to_string();
    f.s.write("bundles/two.json", b"invalid JSON");
    expect(&f.run(), 0, "completed=0 unavailable=2");
    let checkpoint = f.json("out/checkpoint.json");
    assert_eq!(
        checkpoint["items"][0]["states"][1]["unavailable"]["reason"],
        "expired"
    );
    assert_eq!(
        checkpoint["items"][1]["states"][1]["unavailable"]["reason"],
        "bundle-corrupt"
    );
    let mut f = Fixture::new();
    f.bundles();
    std::fs::remove_file(f.s.path("bundles/one.json")).unwrap();
    std::fs::create_dir(f.s.path("bundles/one.json")).unwrap();
    expect(&f.run(), 0, "completed=1 unavailable=1");
}
/// Spec 015, 3.1.1: a live run names a bundle failing its structural checks
/// as `eval` does.
#[test]
fn a_bundle_failing_its_structural_checks_is_corrupt() {
    let mut f = Fixture::new();
    f.bundles();
    f.change("bundles/two.json", |b| b["decision_id"] = json!(""));
    expect(&f.run(), 0, "completed=1 unavailable=1");
    assert_eq!(
        f.json("out/checkpoint.json")["items"][1]["states"][1]["unavailable"]["reason"],
        "bundle-corrupt"
    );
}
#[test]
fn admission_and_candidate_bytes_are_bound_in_checkpoint() {
    let mut f = Fixture::new();
    f.s.write(
        "admission.json",
        br#"{"declaration":"SYNTHETIC admission fixture"}"#,
    );
    f.args.extend([
        "--admission".into(),
        f.s.path("admission.json").to_str().unwrap().into(),
    ]);
    expect(&f.run(), 0, "evaluated_live");
    let checkpoint = f.json("out/checkpoint.json");
    let digests = checkpoint["bindings"]["input_digests"].as_object().unwrap();
    for path in [
        "dataset.json",
        "config.json",
        "adapter.json",
        "repeat.json",
        "admission.json",
        "candidates/a/plan.json",
        "candidates/a/rules/support.json",
        "candidates/a/calibrations/topic.json",
    ] {
        assert!(
            digests.contains_key(f.s.path(path).to_str().unwrap()),
            "{path}"
        );
    }
}
#[test]
fn first_matching_authorization_rule_decides_and_unknown_backends_refuse_early() {
    let f = Fixture::new();
    f.change("live.json", |c| {
        let allow = c["authorize"][0].clone();
        c["authorize"][0]["operations"] = json!([]);
        c["authorize"].as_array_mut().unwrap().push(allow);
    });
    expect(&f.run(), 15, "probe_failed");
    f.pending();
    for unit in ["none", "nano_usd"] {
        let f = Fixture::new();
        f.change("live.json", |c| {
            c["bindings"][0]["identity"]["backend_id"] = json!("not-linked");
            c["bindings"][0]["cost_unit"] = json!(unit);
        });
        expect(
            &f.run(),
            4,
            if unit == "none" {
                "spend-unit"
            } else {
                "live-config"
            },
        );
        assert!(!f.s.exists("journal.jsonl"));
    }
}
#[test]
fn an_authorization_rule_covers_exposure_up_to_its_maximum() {
    // The largest exposure any attempt of this run reserves.
    let f = Fixture::new();
    expect(&f.run(), 0, "completed=2");
    let mut largest = 0;
    for dir in ["out/probe", "out/cases"] {
        for entry in std::fs::read_dir(f.s.path(dir)).unwrap() {
            let name = entry.unwrap().file_name().to_string_lossy().into_owned();
            if name.ends_with(".live.json") {
                for effect in f.json(&format!("{dir}/{name}"))["effects"]
                    .as_array()
                    .unwrap()
                {
                    largest = largest.max(effect["exposure"]["reserved_units"].as_u64().unwrap());
                }
            }
        }
    }
    assert!(largest > 0);
    for (max, allowed) in [(largest, true), (largest - 1, false)] {
        let f = Fixture::new();
        f.change("live.json", |c| {
            c["authorize"][0]["max_exposure_units"] = json!(max);
        });
        let r = f.run();
        let all = String::from_utf8_lossy(&r.stdout).contains("completed=2");
        assert_eq!((r.code == 0 && all), allowed, "{max}: {r:?}");
    }
}
#[test]
fn source_time_requires_bundles_and_resume_binds_input_bytes() {
    let f = Fixture::new();
    f.change("live.json", |c| c["evaluation_time"] = json!("source"));
    expect(&f.run(), 4, "evaluation-time-unavailable");
    assert!(!f.s.exists("journal.jsonl"));
    let mut f = Fixture::new();
    expect(&f.run(), 0, "evaluated_live");
    f.args.push("--resume".into());
    expect(&f.run(), 0, "completed=2");
    f.change("config.json", |c| {
        c["label_interpretation"] = json!("SYNTHETIC changed")
    });
    expect(&f.run(), 4, "checkpoint-mismatch");
}

#[test]
fn journal_budget_mismatch_and_cancellation_have_distinct_statuses() {
    let f = Fixture::new();
    drop(
        SpendJournal::open(
            f.s.path("journal.jsonl"),
            BudgetKind::Production,
            Arc::new(SystemClock),
        )
        .unwrap(),
    );
    let before = f.s.read("journal.jsonl");
    expect(&f.run(), 4, "journal-budget");
    assert_eq!(before, f.s.read("journal.jsonl"));
    let f = Fixture::new();
    let context = Context::default();
    context.cancel.raise();
    expect(&execute(&f.args, &context), 16, "interrupted synthetic");
    f.pending();
}
#[test]
fn bad_live_config_and_probe_are_refused_before_journal() {
    for edit in [0, 1, 2] {
        let f = Fixture::new();
        match edit {
            0 => f.change("live.json", |c| {
                c.as_object_mut().unwrap().remove("authorize");
            }),
            1 => f.change("live.json", |c| {
                c["bindings"][0]["max_in_flight"] = json!(0)
            }),
            _ => {
                f.s.write("probe.json", &f.s.read("snapshots/one.json"));
            }
        }
        expect(
            &f.run(),
            4,
            if edit == 2 {
                "probe-snapshot"
            } else {
                "live-config"
            },
        );
        assert!(!f.s.exists("journal.jsonl"));
        assert!(!f.s.exists("out"));
    }
}

#[test]
fn evaluated_outputs_are_consumable_repeat_sets_and_rendered_comparison() {
    let f = Fixture::new();
    expect(&f.run(), 0, "evaluated_live");
    for name in [
        "dataset",
        "config",
        "adapter",
        "repeat-config",
        "repeat",
        "run-0.report",
        "run-0.detail",
        "run-0.cases",
    ] {
        assert!(f.s.exists(&format!("out/a/{name}.json")), "{name}");
    }
    let comparison =
        rustev_eval::comparison::Comparison::parse(&f.s.read("out/comparison.json")).unwrap();
    assert_eq!(
        f.s.read("out/comparison.md"),
        rustev_eval::comparison::render_markdown(&comparison).as_bytes()
    );
    assert_eq!(f.json("out/a/repeat.json")["source"], "live");
    let adapter =
        rustev_surface::adapter::TaskAdapterDoc::parse(&f.s.read("adapter.json")).unwrap();
    assert_eq!(f.s.read("out/a/adapter.json"), adapter.canonical().unwrap());
}

#[test]
fn capped_run_publishes_no_repeat_outputs() {
    let f = Fixture::new();
    f.change("live.json", |c| {
        c["bindings"][0]["cost_unit"] = json!("nano_usd")
    });
    expect(&f.run(), 14, "spend_capped");
    for path in [
        "out/a",
        "out/comparison.json",
        "out/comparison.md",
        "out/adapter.json",
    ] {
        assert!(!f.s.exists(path), "{path}");
    }
    assert_eq!(f.json("out/live-run.json")["repeat_reports"], json!([]));
}

#[test]
fn source_comparison_refuses_snapshots_before_journal() {
    let f = Fixture::new();
    f.change("live.json", |c| c["compare_with_source"] = json!(true));
    expect(&f.run(), 4, "live-config");
    assert!(!f.s.exists("journal.jsonl"));
}

#[test]
fn retained_source_comparison_completes_after_fresh_execution() {
    let mut f = Fixture::new();
    let mut args: Vec<String> = [
        "run",
        "--decision-id",
        "historical",
        "--evaluation-time",
        "1790164800000",
        "--now-ms",
        "1790164800000",
        "--scope",
        "tenant-only",
        "--tenant",
        "synthetic",
        "--context-revision",
        "1",
        "--capture-bytes",
        "16777216",
        "--retain",
        "embedded",
    ]
    .map(String::from)
    .to_vec();
    for (flag, file) in [
        ("plan", "candidates/a/plan.json"),
        ("rules", "candidates/a/rules/support.json"),
        ("calibration", "candidates/a/calibrations/topic.json"),
        ("snapshot", "snapshots/one.json"),
        ("record-out", "source.run.json"),
        ("bundle-out", "source.bundle.json"),
    ] {
        args.extend([format!("--{flag}"), f.s.path(file).to_str().unwrap().into()]);
    }
    expect(&execute(&args, &Context::default()), 0, "judged");
    let bundle = f.s.read("source.bundle.json");
    f.bundles();
    for id in ["one", "two"] {
        f.s.write(&format!("bundles/{id}.json"), &bundle);
    }
    f.change("live.json", |c| c["compare_with_source"] = json!(true));
    let result = f.run();
    assert!(
        String::from_utf8_lossy(&result.stdout).contains("completed=2"),
        "{result:?} {}",
        f.json("out/checkpoint.json")
    );
    let live = f.json("out/cases/a.1.one.live.json");
    assert!(live["comparison"].is_object(), "{live}");
    assert!(
        !live["comparison"].to_string().contains("incomparable"),
        "{live}"
    );
}

#[test]
fn captured_page_is_loaded_and_used_without_a_source_backend() {
    use rustev_contract::acquisition::{AcquisitionPage, AcquisitionRequest};
    use rustev_contract::source::SourceDescriptor;
    use rustev_core::seams::DecisionBackend;
    let mut f = Fixture::new();
    let source: SourceDescriptor = serde_json::from_value(json!({
        "schema":"rustev.source/1", "name":"catalog", "version":"1.0.0", "operations":[{
            "name":"search", "cancellation":"acknowledges", "request":[], "max_request_bytes":2048,
            "item":[{"name":"id", "type":"integer", "provenance":"system-of-record", "max_grade":"cached", "reliability":"reliable", "freshness":"not_required"}],
            "max_page_items":4, "max_page_bytes":1024, "paging":"offset", "cost":{"bounded":{"max_units":3}}, "idempotent":true, "cache":"not_cacheable"
        }]})).unwrap();
    let (mut definition, calibration) = live_definition();
    definition.schema = "rustev.definition/2".into();
    definition.limits.acquisition = Some(
        serde_json::from_value(json!({"max_calls":8,"max_items":20,"max_bytes":16384})).unwrap(),
    );
    definition.steps.push(serde_json::from_value(json!({"id":"lookup", "body":{"acquire":{
        "source":"catalog", "operation":"search", "request":{}, "when":"always",
        "limits":{"max_pages":1,"max_items":4,"max_attempts":1,"retry_on":[],"delay":"none","deadline_share":"0.5","as_of_skew_ms":100},
        "stop":"none", "on_failure":"unresolved"
    }}})).unwrap());
    let backend = common::support_rules();
    let compiled = rustev_core::compile_with_sources(
        &definition,
        &[backend.descriptor().clone()],
        &[calibration],
        std::slice::from_ref(&source),
        None,
    )
    .unwrap();
    f.s.write(
        "candidates/a/plan.json",
        &compiled.plan.canonical().unwrap(),
    );
    f.s.write(
        "candidates/a/sources/catalog.json",
        &source.canonical().unwrap(),
    );
    f.change("live.json", |c| {
        c["acquisitions"] = json!({source.id().unwrap().to_string(): "captured"})
    });
    let request: AcquisitionRequest = serde_json::from_value(json!({"schema":"rustev.acquisition-request/1", "source":source.id().unwrap(), "operation":"search", "fields":[], "page":"first"})).unwrap();
    let page: AcquisitionPage = serde_json::from_value(json!({"schema":"rustev.acquisition-page/1", "request":request.id().unwrap(), "as_of_ms":common::NOW, "items":[{"id":1}], "next":"none"})).unwrap();
    f.s.write("captures/page.json", &page.record_canonical().unwrap());
    f.args.extend([
        "--captures".into(),
        f.s.path("captures").to_str().unwrap().into(),
    ]);
    let result = f.run();
    assert_eq!(result.code, 0, "{result:?}");
    let case = f.json("out/cases/a.1.one.case.json");
    let acquisition = &case["acquisitions"][source.id().unwrap().to_string()];
    assert_eq!(
        acquisition["captured"]["capture_digests"],
        json!([page.record_digest().unwrap()])
    );
    let checkpoint = f.json("out/checkpoint.json");
    assert!(
        checkpoint["bindings"]["input_digests"]
            .get(f.s.path("captures/page.json").to_str().unwrap())
            .is_some()
    );
}

#[test]
fn resume_refuses_conflicting_rendered_output_without_partial_publication() {
    let mut f = Fixture::new();
    expect(&f.run(), 0, "evaluated_live");
    std::fs::remove_file(f.s.path("out/a/adapter.json")).unwrap();
    f.s.write("out/comparison.md", b"existing evidence");
    f.args.push("--resume".into());
    expect(&f.run(), 3, "io_error");
    assert!(!f.s.exists("out/a/adapter.json"));
    assert_eq!(f.s.read("out/comparison.md"), b"existing evidence");
}

impl Fixture {
    fn with_reporting(self) -> Self {
        use rustev_eval::metrics::TaskAdapter;
        let f = self;
        let adapter =
            rustev_surface::adapter::TaskAdapterDoc::parse(&f.s.read("adapter.json")).unwrap();
        f.change("config.json", |c| {
            c["schema"] = json!("rustev.evaluator-config/2");
            c["adapter"] = serde_json::to_value(rustev_eval::config::ConfigAdapter::v2(adapter.adapter(), adapter.rules())).unwrap();
            c["metrics"] = json!([
                {"name":"coverage","formula":"comparable cases / all cases"},
                {"name":"acceptance_coverage","formula":"proposals / comparable cases"},
                {"name":"labeled_proposal_coverage","formula":"labeled proposals / proposals"},
                {"name":"error_among_accepted","formula":"wrong labeled proposals / labeled proposals"},
                {"name":"candidate_outcome_change","formula":"changed outcomes / comparable cases"},
                {"name":"mean_log_loss","formula":"mean negative log probability of label"},
                {"name":"brier","formula":"mean sum of squared probability errors"},
                {"name":"reliability","formula":"per bin mean confidence and accuracy"},
                {"name":"latency_ms","formula":"quantile of elapsed minus queued"},
                {"name":"queue_ms","formula":"quantile of queued"},
                {"name":"cost_observed_units","formula":"sum of observed units"},
                {"name":"cost_estimated_units","formula":"sum of estimated units"},
                {"name":"cost_unknown_attempts","formula":"attempts with unknown charge"},
                {"name":"cost_liability_units","formula":"units kept as liability"}
            ]);
        });
        f.change("repeat.json", |c| {
            c["stability_metrics"] = json!(["coverage"])
        });
        f
    }
}

fn set_flag(f: &mut Fixture, flag: &str, value: String) {
    let i = f.args.iter().position(|arg| arg == flag).unwrap();
    f.args[i + 1] = value;
}

#[test]
fn require_existing_journal_is_a_pre_output_invalid_input_refusal() {
    let mut f = Fixture::new();
    f.args.push("--require-existing-journal".into());
    expect(&f.run(), 4, "journal-missing");
    for path in ["journal.jsonl", "journal.jsonl.lock", "out"] {
        assert!(!f.s.exists(path), "{path}");
    }
    let help = execute(&["help".into()], &Context::default());
    assert!(String::from_utf8_lossy(&help.stdout).contains("--require-existing-journal"));
}

#[test]
fn journal_identity_visibility_and_existing_option() {
    let mut f = Fixture::new();
    expect(&f.run(), 0, "new_journal");
    let first = f.json("out/live-run.json");
    assert_eq!(first["journal"]["created"], "this_run");
    assert_eq!(first["journal"]["created_at_ms"], common::NOW);
    assert!(
        first["journal"]["id"]
            .as_str()
            .unwrap()
            .starts_with("sha256:")
    );
    let header = f.s.read("journal.jsonl");
    std::fs::remove_dir_all(f.s.path("out")).unwrap();
    f.args.push("--require-existing-journal".into());
    let required = f.run();
    expect(&required, 0, "evaluated_live");
    assert!(!String::from_utf8_lossy(&required.stdout).contains("new_journal"));
    let second = f.json("out/live-run.json");
    assert_eq!(second["journal"]["created"], "earlier");
    assert_eq!(second["journal"]["id"], first["journal"]["id"]);
    assert_eq!(second["journal_before"], first["journal_after"]);
    assert!(f.s.read("journal.jsonl").starts_with(&header));
    std::fs::remove_dir_all(f.s.path("out")).unwrap();
    f.args.pop();
    let optional = f.run();
    assert_eq!(optional.code, required.code);
    assert_eq!(optional.stdout, required.stdout);
    let third = f.json("out/live-run.json");
    for key in [
        "journal",
        "journal_before",
        "journal_after",
        "run_spend",
        "status",
        "counts",
    ] {
        assert_eq!(third[key], second[key], "{key}");
    }
    std::fs::remove_dir_all(f.s.path("out")).unwrap();
    std::fs::remove_file(f.s.path("journal.jsonl")).unwrap();
    set_flag(&mut f, "--now-ms", (common::NOW + 1).to_string());
    expect(&f.run(), 0, "new_journal");
    assert_ne!(
        f.json("out/live-run.json")["journal"]["id"],
        first["journal"]["id"]
    );
}

#[test]
fn replaced_journal_is_refused_on_resume_without_modifying_evidence() {
    let mut f = Fixture::new();
    expect(&f.run(), 0, "evaluated_live");
    let cp = f.s.read("out/checkpoint.json");
    std::fs::remove_file(f.s.path("journal.jsonl")).unwrap();
    drop(
        SpendJournal::open_for_run(
            f.s.path("journal.jsonl"),
            BudgetKind::Testing,
            Arc::new(rustev_live::journal::SetClock::new(1)),
            "replacement",
        )
        .unwrap(),
    );
    let bytes = f.s.read("journal.jsonl");
    f.args.push("--resume".into());
    expect(&f.run(), 4, "checkpoint-mismatch");
    assert_eq!(f.s.read("journal.jsonl"), bytes);
    assert_eq!(f.s.read("out/checkpoint.json"), cp);
    assert!(!f.s.exists("journal.jsonl.lock"));
}

#[test]
fn legacy_journal_is_reported_without_rewriting_header() {
    let f = Fixture::new();
    let header =
        b"{\"schema\":\"rustev-jev.spend-journal/1\",\"budget\":\"testing\",\"cap\":10000000000}\n";
    f.s.write("journal.jsonl", header);
    let result = f.run();
    expect(&result, 0, "evaluated_live");
    assert!(!String::from_utf8_lossy(&result.stdout).contains("new_journal"));
    assert_eq!(
        f.json("out/live-run.json")["journal"],
        json!({"id":null,"created_at_ms":null,"created":"legacy"})
    );
    assert!(f.s.read("journal.jsonl").starts_with(header));
}
