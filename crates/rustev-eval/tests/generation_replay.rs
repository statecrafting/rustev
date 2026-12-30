//! Synthetic capture, replay and exact text metrics for spec 037.
mod common;
#[allow(dead_code)]
#[path = "../../rustev-runtime/src/testdata/scripted.rs"]
mod scripted;
use common::core::*;
use rustev_contract::definition::*;
use rustev_contract::descriptor::{BackendDescriptor, OutputKind, TextStructure};
use rustev_contract::generation::*;
use rustev_contract::generation_result::*;
use rustev_contract::output::{RawOutput, TextValue};
use rustev_contract::retention::{Availability, Retention};
use rustev_contract::run::{Charge, CoreEvidence};
use rustev_contract::{Document, Identified};
use rustev_core::compile_with_templates;
use rustev_core::seams::*;
use rustev_eval::replay::{Incomparable, ReplayOutcome};
use rustev_runtime::{CaptureConfig, MAX_CAPTURE_BYTES, ManualClock, Runtime};
use scripted::*;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;
fn fixture() -> (Definition, PromptTemplate, BackendDescriptor) {
    let mut d = support_routing();
    d.schema = "rustev.definition/2".into();
    d.inputs.clear();
    d.policy=serde_json::from_value(json!({"on_unresolved":[],"rules":[{"id":"default","when":"always","then":{"propose":{"action":"recommend","params":[]}}}],"adjustments":[]})).unwrap();
    let p:PromptTemplate=serde_json::from_value(json!({"schema":"rustev.prompt-template/1","id":"item-text","version":"1.0.0","instructions":"Describe the item.","params":[]})).unwrap();
    let mut g: Value = serde_json::from_str(include_str!(
        "../../rustev-contract/tests/fixtures/generate-step.json"
    ))
    .unwrap();
    let body = &mut g["body"]["generate"];
    body["for_each"] = json!("none");
    body["template"]["params"] = json!({});
    body["template"]["digest"] = json!(p.id().unwrap());
    body["projection"] = json!([]);
    body["carry"] = json!([]);
    body["backstop"]["fields"] =
        json!({"headline":{"text":"An option"},"why":{"text":"A useful choice."}});
    d.steps = vec![serde_json::from_value(g).unwrap()];
    let mut b = linear_head();
    b.operations = vec![support(
        Operation::Generate,
        OutputKind::TextRecord {
            structure: TextStructure::JsonSchema,
            max_output_bytes: 4096,
            languages: vec!["en-GB".into()],
            streaming: true,
        },
        32,
    )];
    (d, p, b)
}

use rustev_contract::optimization::{
    EvictionOrder, ExpiryBasis, MemoryCachePolicy, OptimizationAdmission, OptimizationPolicy,
};
fn cached() -> rustev_contract::execution::ExecutionPolicy {
    let mut policy = common::unlimited();
    policy.optimization = Some(OptimizationPolicy {
        key_schema_version: 1,
        cache_namespace_version: 1,
        admission: OptimizationAdmission::Refuse,
        expiry: ExpiryBasis::InjectedRuntimeTime,
        batch: None,
        memory_cache: Some(MemoryCachePolicy {
            acquisition_pages: false,
            max_bytes: 1_000_000,
            max_entries: 64,
            max_entry_bytes: 65_536,
            max_scope_bytes: 1_000_000,
            ttl_ms: 60_000,
            eviction: EvictionOrder::Fifo,
        }),
        shared_calls: None,
        persistent_cache: None,
        decision_cache: None,
    });
    policy
}
fn output() -> RawOutput {
    RawOutput::TextRecord(BTreeMap::from([
        (
            "headline".into(),
            TextValue::Text("Hello synthetic reader".into()),
        ),
        ("why".into(), TextValue::Text("A useful choice".into())),
        ("tags".into(), TextValue::List(vec!["quiet".into()])),
    ]))
}
fn answer() -> Answer {
    Answer::Output(output(), Charge::Observed { units: 1 })
}
struct Sink;
impl EvidenceSink for Sink {
    fn accepts(&self, _: &str) -> bool {
        true
    }
    fn deliver<'a>(
        &'a self,
        _: &'a rustev_contract::run::RunRecord,
    ) -> BoxFuture<'a, Result<String, String>> {
        Box::pin(async { Ok("receipt".into()) })
    }
}
struct Harness {
    rt: Runtime,
    fixture: common::Fixture,
    backend: Arc<Scripted>,
}
impl Harness {
    fn new(
        edit: impl FnOnce(&mut Definition),
        f: impl Fn(&Call) -> Answer + Send + Sync + 'static,
    ) -> Self {
        Self::with_policy(edit, f, &cached())
    }
    fn with_policy(
        edit: impl FnOnce(&mut Definition),
        f: impl Fn(&Call) -> Answer + Send + Sync + 'static,
        policy: &rustev_contract::execution::ExecutionPolicy,
    ) -> Self {
        let (mut d, p, mut b) = fixture();
        edit(&mut d);
        if matches!(&d.steps[0].body, StepBody::Generate(g) if matches!(g.screen.output, ScreenOutput::Screener { .. }))
        {
            output_screening::configure(&mut d, &mut b);
        }
        let compiled =
            compile_with_templates(&d, std::slice::from_ref(&b), &[], &[], Some(policy), &[p])
                .unwrap();
        let backend = Scripted::new(b.clone(), f);
        let rt = Runtime::builder(
            Arc::new(ManualClock::new()),
            Arc::new(Sink),
            rustev_runtime::RuntimeConfig {
                max_in_flight: 4,
                max_queued: 4,
                max_parallel_requests: 4,
                sink: rustev_runtime::SinkPolicy::FailDecision { timeout_ms: 1_000 },
            },
        )
        .backend(Arc::new(Handle(backend.clone())), 1)
        .build()
        .unwrap();
        Self {
            rt,
            fixture: common::Fixture {
                compiled,
                descriptors: vec![b],
                calibrations: vec![],
            },
            backend,
        }
    }
    async fn capture(&self, id: &str) -> (common::Retained, TextResult) {
        let plan = self.rt.prepare(self.fixture.compiled.clone()).unwrap();
        let snapshot = snapshot(vec![]);
        let c = self
            .rt
            .decide_with_capture(
                &plan,
                common::decision(id, snapshot.clone()),
                &CancelSignal::new(),
                &CaptureConfig {
                    scope: common::scope(),
                    max_bytes: MAX_CAPTURE_BYTES,
                },
            )
            .await
            .unwrap();
        let text = c.result.as_ref().unwrap().text_result.clone().unwrap();
        let fixture = common::Fixture {
            compiled: self.fixture.compiled.clone(),
            descriptors: self.fixture.descriptors.clone(),
            calibrations: vec![],
        };
        (common::retained(fixture, snapshot, c), text)
    }
    fn replay(&self, r: &common::Retained, text: &TextResult) {
        let before = self.backend.dispatched().len();
        let bundle = common::embedded(r);
        assert_eq!(bundle.schema, "rustev.replay/2");
        assert!(bundle.sources.is_none());
        let bundle =
            rustev_contract::replay::ReplayBundle::parse(&bundle.record_canonical().unwrap())
                .unwrap();
        let got = common::reproduced(common::replay(&bundle));
        assert_eq!(
            got.text_result().unwrap().record_canonical().unwrap(),
            text.record_canonical().unwrap()
        );
        assert_eq!(
            self.backend.dispatched().len(),
            before,
            "offline replay dispatched"
        );
        let CoreEvidence::Recorded(e) = &r.run.core else {
            panic!()
        };
        assert_eq!(
            got.judgment().record_canonical().unwrap(),
            e.judgment.record_canonical().unwrap()
        );
    }
}
#[tokio::test]
async fn generation_replay_omits_sources() {
    use rustev_contract::replay::ReplayBundle;

    let h = Harness::new(|_| {}, |_| answer());
    let (retained, text) = h.capture("absent-sources").await;
    h.replay(&retained, &text);
    let bundle = common::embedded(&retained);
    let wire: Value = serde_json::from_slice(&bundle.record_canonical().unwrap()).unwrap();
    assert!(wire.get("sources").is_none());
    let parsed = ReplayBundle::parse(&serde_json::to_vec(&wire).unwrap()).unwrap();
    assert!(parsed.sources.is_none());
    parsed.check(None).unwrap();
}
#[tokio::test]
async fn generation_supply_without_recorded_origin_is_incomparable() {
    use rustev_contract::replay::ItemLocation;
    use rustev_contract::run::RequestResult;
    use rustev_eval::replay::Inconsistency;

    let h = Harness::new(|_| {}, |_| answer());
    let (mut retained, text) = h.capture("missing-origin").await;
    h.replay(&retained, &text);
    for result in [RequestResult::NotSupplied, RequestResult::Withdrawn] {
        retained.run.requests[0].result = result;
        assert_eq!(retained.run.requests[0].supplied_from(), None);
        assert!(matches!(
            common::replay(&common::embedded(&retained)),
            ReplayOutcome::Incomparable(Incomparable::Inconsistent {
                location: ItemLocation::Supply(0),
                what: Inconsistency::NotInRun,
            })
        ));
    }
}

/// Spec 040, 3.2.1: `supply/<n>` is the supply's sequence number, which
/// acquisition pages share in a version 2 bundle, not its place in the list.
#[tokio::test]
async fn an_explanation_cites_a_supply_by_its_sequence_number() {
    use rustev_contract::explanation::{Claim, Explanation, Query, RefusalCode};
    use rustev_contract::redaction::{Action, FieldClass, RedactionPolicy};
    use rustev_contract::replay::ReplayBundle;
    use rustev_eval::explain::{Evidence, ExplainOptions, explain, explain_diff};

    let mut bundles = vec![];
    for headline in ["One", "Two"] {
        let h = Harness::new(
            |_| {},
            move |_| {
                let RawOutput::TextRecord(mut fields) = output() else {
                    unreachable!()
                };
                fields.insert("headline".into(), TextValue::Text(headline.into()));
                Answer::Output(RawOutput::TextRecord(fields), Charge::Observed { units: 1 })
            },
        );
        bundles.push(common::embedded(&h.capture("cited").await.0));
    }
    let evidence = |bytes: &[u8], f: &dyn Fn(&Evidence<'_>)| {
        f(&Evidence::Bundle {
            bundle: bytes,
            scope: &common::scope(),
            now_ms: common::wall(common::WALL + 1),
            resolver: &rustev_eval::resolve::NoExternal,
        })
    };
    let cites = |e: &Explanation, claim: Claim| -> Vec<String> {
        e.facts
            .iter()
            .filter(|f| f.claim == claim)
            .flat_map(|f| f.cites.iter().map(|c| c.as_str().to_string()))
            .collect()
    };
    let diff_under = |a: &ReplayBundle, b: &ReplayBundle, options: &ExplainOptions| {
        let (a, b) = (a.record_canonical().unwrap(), b.record_canonical().unwrap());
        let mut out = vec![];
        let cell = std::cell::RefCell::new(&mut out);
        evidence(&a, &|a| {
            evidence(&b, &|b| {
                let e = explain_diff(a, b, options).unwrap();
                cell.borrow_mut().extend(cites(&e, Claim::Difference));
            })
        });
        out
    };
    let diff = |a: &ReplayBundle, b: &ReplayBundle| {
        let mut all = diff_under(a, b, &ExplainOptions::default());
        all.retain(|c| c.contains("supply/"));
        all
    };
    // The same supply is cited as 0, and as 3 once three entries precede it.
    assert_eq!(
        diff(&bundles[0], &bundles[1]),
        ["a.supply/0:", "b.supply/0:"]
    );
    for b in &mut bundles {
        b.supplies[0].sequence = 3;
        b.check(None).unwrap();
    }
    assert_eq!(
        diff(&bundles[0], &bundles[1]),
        ["a.supply/3:", "b.supply/3:"]
    );
    // 3.13.3: a sequence number is a number. A policy that withholds numbers
    // leaves the list the supply is in.
    let policy = RedactionPolicy {
        schema: rustev_contract::redaction::REDACTION.into(),
        classes: [(FieldClass::Number, Action::Drop)].into(),
        fields: vec![],
        content_events: vec![],
    };
    let options = ExplainOptions {
        redaction: Some(&policy),
    };
    let all = diff_under(&bundles[0], &bundles[1], &options);
    assert!(!all.iter().any(|c| c.contains("supply/")), "{all:?}");
    for side in ["a", "b"] {
        assert!(all.contains(&format!("{side}.bundle:/supplies")), "{all:?}");
    }
    let Retention::Retained { bytes, .. } = &mut bundles[0].supplies[0].value.retention else {
        panic!("embedded")
    };
    bytes.push(' ');
    evidence(&bundles[0].record_canonical().unwrap(), &|e| {
        let e = explain(e, &Query::Models, &ExplainOptions::default()).unwrap_err();
        assert_eq!(e.code, RefusalCode::EvidenceIntegrity);
        assert_eq!(e.subject, "supply/3");
    });
}

#[tokio::test]
async fn capture_replay_and_cached_origins_are_byte_identical() {
    let h = Harness::new(|_| {}, |_| answer());
    let (cold, text) = h.capture("cold/with,escapes%").await;
    assert_eq!(cold.capture.supplies.len(), 1);
    h.replay(&cold, &text);
    let (warm, cached) = h.capture("warm").await;
    assert_eq!(h.backend.dispatched().len(), 1);
    assert_eq!(
        warm.capture.supplies[0].attempt_id,
        cold.capture.supplies[0].attempt_id
    );
    for f in cached.steps[0].items[0].generated.values() {
        assert_eq!(f.origin, FieldOrigin::Generated);
        assert_eq!(
            f.source,
            TextSource::ServedFromCache {
                original_decision_id: "cold/with,escapes%".into()
            }
        );
    }
    let evidence = warm.run.record_canonical().unwrap();
    assert!(!String::from_utf8_lossy(&evidence).contains("Hello synthetic reader"));
    h.replay(&warm, &cached);
}
#[tokio::test]
async fn repair_backstop_absent_and_cached_invalid_outputs_keep_origins() {
    let h = Harness::new(
        |_| {},
        |c| {
            let fields = if !c.attempt_id.contains("repair:1") {
                BTreeMap::from([("headline".into(), TextValue::Text("Good".into()))])
            } else {
                BTreeMap::from([("why".into(), TextValue::Text("Repaired text".into()))])
            };
            Answer::Output(RawOutput::TextRecord(fields), Charge::Observed { units: 1 })
        },
    );
    let (cold, text) = h.capture("repair").await;
    assert_eq!(text.counts.generated, 1);
    assert_eq!(text.counts.repaired, 1);
    assert_eq!(text.counts.absent, 1);
    h.replay(&cold, &text);
    let (warm, text) = h.capture("repair-warm").await;
    assert_eq!(h.backend.dispatched().len(), 2);
    assert_eq!(text.counts.repaired, 1);
    h.replay(&warm, &text);

    let h = Harness::new(
        |d| {
            let StepBody::Generate(g) = &mut d.steps[0].body else {
                panic!()
            };
            g.repair.max_attempts = 0;
        },
        |_| {
            Answer::Output(
                RawOutput::TextRecord(BTreeMap::new()),
                Charge::Observed { units: 1 },
            )
        },
    );
    for id in ["fallback", "fallback-warm"] {
        let (r, text) = h.capture(id).await;
        assert_eq!(text.counts.backstop, 2);
        assert_eq!(text.counts.absent, 1);
        h.replay(&r, &text);
    }
    assert_eq!(h.backend.dispatched().len(), 1);
}
#[tokio::test]
async fn uncaptured_generation_and_changed_evidence_never_reproduce() {
    let h = Harness::new(|_| {}, |_| answer());
    let (mut r, _) = h.capture("retention").await;
    let mut b = common::embedded(&r);
    let item = &mut b.supplies[0].value;
    let Retention::Retained {
        digest,
        expires_at_ms,
        ..
    } = &item.retention
    else {
        panic!()
    };
    item.retention = Retention::DigestOnly {
        digest: digest.clone(),
        expires_at_ms: *expires_at_ms,
    };
    assert!(matches!(
        common::replay(&b),
        ReplayOutcome::Incomparable(Incomparable::Unavailable {
            availability: Availability::Missing,
            ..
        })
    ));
    b = common::embedded(&r);
    b.supplies.clear();
    assert!(matches!(common::replay(&b), ReplayOutcome::Incomparable(_)));
    let CoreEvidence::Recorded(e) = &mut r.run.core else {
        panic!()
    };
    e.generation.as_mut().unwrap()[0].items[0]
        .generated
        .get_mut("headline")
        .unwrap()
        .byte_length = Some(999);
    assert!(matches!(
        common::replay(&common::embedded(&r)),
        ReplayOutcome::Diverged { .. }
    ));
}
#[tokio::test]
async fn fixed_fixture_metrics_include_every_origin_reason_and_zero_slots() {
    let good = Harness::new(|_| {}, |_| answer());
    let (a, _) = good.capture("a").await;
    let (b, _) = good.capture("b").await;
    let fallback = Harness::new(
        |d| {
            let StepBody::Generate(g) = &mut d.steps[0].body else {
                panic!()
            };
            g.repair.max_attempts = 0;
        },
        |_| {
            Answer::Output(
                RawOutput::TextRecord(BTreeMap::new()),
                Charge::Observed { units: 1 },
            )
        },
    );
    let (c, _) = fallback.capture("c").await;
    let skipped = Harness::new(
        |d| {
            d.policy = serde_json::from_value(json!({"on_unresolved":[],"rules":[{"id":"skip","when":"always","then":{"propose":{"action":"other","params":[]}}},{"id":"default","when":"always","then":{"propose":{"action":"recommend","params":[]}}}],"adjustments":[]})).unwrap();
        },
        |_| panic!("skipped dispatch"),
    );
    let (d, text) = skipped.capture("d").await;
    skipped.replay(&d, &text);
    let repair = Harness::new(
        |_| {},
        |c| {
            let fields = if c.attempt_id.contains("repair:1") {
                BTreeMap::from([("why".into(), TextValue::Text("Repaired".into()))])
            } else {
                BTreeMap::from([("headline".into(), TextValue::Text("Generated".into()))])
            };
            Answer::Output(RawOutput::TextRecord(fields), Charge::Observed { units: 1 })
        },
    );
    let (e, _) = repair.capture("e").await;
    let metrics = rustev_eval::metrics::generation(&[&a.run, &b.run, &c.run, &d.run, &e.run]);
    let bytes = serde_json::to_string_pretty(&metrics).unwrap() + "\n";
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/generation-metrics.json");
    if std::env::var_os("RUSTEV_BLESS").is_some() {
        std::fs::write(&path, &bytes).unwrap();
    }
    assert_eq!(std::fs::read_to_string(path).unwrap(), bytes);
    use rustev_contract::eval_report::MetricValue;
    for prefix in ["text", "text/step/item_text"] {
        for (name, value) in [
            ("field_slots", 12.),
            ("origin/generated", 7.),
            ("origin/repaired", 1.),
            ("origin/backstop", 2.),
            ("origin/absent", 2.),
            ("served_from_cache", 3.),
            ("text_origin/none", 1.),
            ("text_origin/generated", 2.),
            ("text_origin/backstop", 1.),
            ("text_origin/partial", 1.),
            ("reason/invalid_output", 4.),
            ("reason/deadline", 0.),
            ("reason/screen_blocked", 0.),
            ("reason/screen_unavailable", 0.),
            ("reason/retries_exhausted", 0.),
            ("reason/backend_unavailable", 0.),
            ("reason/budget_exhausted", 0.),
            ("reason/not_attempted", 0.),
        ] {
            let m = metrics
                .iter()
                .find(|m| m.name == format!("{prefix}/{name}"))
                .unwrap();
            assert_eq!(m.value, MetricValue::Measured { value, n: 5 }, "{}", m.name);
        }
        assert_eq!(
            metrics
                .iter()
                .find(|m| m.name == format!("{prefix}/backstop_rate"))
                .unwrap()
                .value,
            MetricValue::Measured {
                value: 1. / 3.,
                n: 12
            }
        );
    }
    let empty = rustev_eval::metrics::generation(&[&d.run]);
    assert!(
        empty
            .iter()
            .filter(|m| m.name.ends_with("backstop_rate"))
            .all(|m| matches!(m.value, MetricValue::Unknown { .. }))
    );
    assert!(rustev_eval::metrics::generation(&[]).is_empty());
}

#[tokio::test]
async fn report_includes_text_metrics_and_generation_artifact() {
    use rustev_contract::eval_report::{DatasetProvenance, Split};
    use rustev_eval::config::{
        AdapterRules, Agreement, ConfigAdapter, EvaluatorConfig, MetricFormula,
    };
    use rustev_eval::dataset::{AdapterRef, DatasetCase, DatasetManifest, Label};
    use rustev_eval::metrics::TaskAdapter;
    struct Adapter;
    impl TaskAdapter for Adapter {
        fn adapter(&self) -> AdapterRef {
            AdapterRef {
                name: "generation".into(),
                version: "1".into(),
            }
        }
        fn rules(&self) -> AdapterRules {
            AdapterRules::Opaque
        }
        fn check_label(&self, _: &str) -> Result<(), String> {
            Ok(())
        }
        fn correct(
            &self,
            _: &str,
            _: &BTreeMap<String, rustev_contract::judgment::OutValue>,
            _: &str,
        ) -> bool {
            true
        }
    }
    let h = Harness::new(|_| {}, |_| answer());
    let (r, _) = h.capture("report").await;
    let manifest = DatasetManifest {
        schema: rustev_eval::dataset::DATASET.into(),
        name: "generation mechanics".into(),
        provenance: DatasetProvenance::Synthetic {
            generator: "fixed fixture".into(),
        },
        adapter: Adapter.adapter(),
        cases: vec![DatasetCase {
            id: "case".into(),
            source: "fixture".into(),
            snapshot: r.snapshot.id().unwrap(),
            split: Split::FinalTest,
            label: Label::Missing,
            subgroups: vec![],
            gold: None,
        }],
    };
    let config = EvaluatorConfig {
        schema: rustev_eval::config::EVALUATOR_CONFIG_V2.into(),
        adapter: ConfigAdapter::v2(Adapter.adapter(), Adapter.rules()),
        label_interpretation: "synthetic".into(),
        agreement: Agreement { params: vec![] },
        probability_step: None,
        reliability_bins: vec![dec("0"), dec("1")],
        subgroups: vec![],
        latency_quantiles: vec![],
        cost_units_comparable: true,
        metrics: [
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
            "text",
        ]
        .into_iter()
        .map(|name| MetricFormula {
            name: name.into(),
            formula: "exact counts and rates over reproduced cases".into(),
        })
        .collect(),
        gates: vec![],
        scorers: None,
        rubric_metrics: None,
        human_scales: None,
        agreements: None,
        origin: None,
        temperature_grid: vec![],
    };
    let bundles = BTreeMap::from([(
        "case".into(),
        rustev_eval::bundle::BundleInput::Loaded(Box::new(common::embedded(&r))),
    )]);
    let report = rustev_eval::report::evaluate(&rustev_eval::report::Inputs {
        manifest: &manifest,
        split: Split::FinalTest,
        config: &config,
        adapter: &Adapter,
        bundles: &bundles,
        resolver: &rustev_eval::resolve::NoExternal,
        replay: &common::config_for(&common::scope()),
        candidate: None,
    })
    .unwrap();
    let expected = rustev_eval::metrics::generation(&[&r.run]);
    for metric in expected {
        assert!(report.report.metrics.contains(&metric));
    }
    assert_eq!(report.report.artifacts.len(), 1);
    assert!(report.report.record_canonical().is_ok());
}

#[tokio::test]
async fn runtime_failure_reason_is_captured_and_replayed() {
    let h = Harness::new(
        |_| {},
        |_| {
            Answer::Fail(
                AdapterFailure::Permanent,
                "synthetic".into(),
                Charge::Observed { units: 1 },
            )
        },
    );
    let (r, text) = h.capture("failed").await;
    assert!(matches!(
        r.capture.supplies[0].value,
        rustev_contract::replay::CapturedValue::Reason(_)
    ));
    assert_eq!(
        text.counts.reasons.get(&TextReason::BackendUnavailable),
        Some(&3)
    );
    h.replay(&r, &text);
}

#[tokio::test]
async fn retry_counts_come_from_the_retained_run() {
    use rustev_contract::execution::{CostPolicy, Delay, FailureClass};
    let policy = execution(
        CostPolicy::Unlimited,
        vec![step_exec(
            "item_text",
            2,
            &[FailureClass::Transient],
            Delay::None,
            &[],
            &[],
        )],
    );
    let h = Harness::with_policy(
        |_| {},
        |_| {
            Answer::Fail(
                AdapterFailure::Transient,
                "retry".into(),
                Charge::Observed { units: 1 },
            )
        },
        &policy,
    );
    let (r, text) = h.capture("retries").await;
    assert_eq!(r.run.requests[0].attempts.len(), 2);
    assert_eq!(
        text.counts.reasons.get(&TextReason::RetriesExhausted),
        Some(&3)
    );
    h.replay(&r, &text);
}

#[tokio::test]
async fn multiple_steps_replay_in_order_and_have_separate_metrics() {
    let h = Harness::new(
        |d| {
            let mut second = d.steps[0].clone();
            second.id = "second_text".into();
            d.steps.push(second);
            d.limits.max_semantic_requests = 4;
        },
        |_| answer(),
    );
    let (r, text) = h.capture("two-steps").await;
    assert_eq!(r.capture.supplies.len(), 2);
    h.replay(&r, &text);
    let metrics = rustev_eval::metrics::generation(&[&r.run]);
    for (name, value) in [
        ("text/field_slots", 6.),
        ("text/step/item_text/field_slots", 3.),
        ("text/step/second_text/field_slots", 3.),
    ] {
        assert_eq!(
            metrics.iter().find(|m| m.name == name).unwrap().value,
            rustev_contract::eval_report::MetricValue::Measured { value, n: 1 }
        );
    }
}

/// Spec 037 3.14 under spec 044's decision cache (A-64): a cache of
/// outputs, so slots rendered from reused outputs keep their origin and
/// name the original decision, and a backstop slot is rendered again.
fn decision_cached() -> rustev_contract::execution::ExecutionPolicy {
    let mut policy = common::unlimited();
    policy.optimization = Some(
        serde_json::from_value(json!({"key_schema_version":1,"cache_namespace_version":1,
        "admission":"refuse","expiry":"injected_runtime_time","decision_cache":{"tiers":["memory"],
        "max_entry_bytes":65536,"max_entries":8,"ttl_ms":60000,"volatile":[],"key_dimensions":[],
        "on_refresh_failure":"unresolved"}}))
        .unwrap(),
    );
    policy
}
fn with_tags_backstop(d: &mut Definition) {
    let StepBody::Generate(g) = &mut d.steps[0].body else {
        panic!()
    };
    g.backstop
        .fields
        .insert("tags".into(), BackstopField::List(vec!["quiet".into()]));
}
impl Harness {
    async fn decide(&self, id: &str) -> rustev_runtime::Decided {
        let plan = self.rt.prepare(self.fixture.compiled.clone()).unwrap();
        self.rt
            .decide(
                &plan,
                common::decision(id, snapshot(vec![])),
                &CancelSignal::new(),
            )
            .await
            .unwrap()
    }
}

#[tokio::test]
async fn decision_cache_preserves_generation_origins() {
    let fixture: Value =
        serde_json::from_str(include_str!("fixtures/generation-decision-cache.json")).unwrap();
    let original = fixture["original_decision_id"].as_str().unwrap();
    let h = Harness::with_policy(
        with_tags_backstop,
        |c| {
            let fields = if c.attempt_id.contains("repair:1") {
                BTreeMap::from([("why".into(), TextValue::Text("Repaired".into()))])
            } else {
                BTreeMap::from([
                    ("headline".into(), TextValue::Text("Generated".into())),
                    ("why".into(), TextValue::Text("BAD\tTEXT".into())),
                ])
            };
            Answer::Output(RawOutput::TextRecord(fields), Charge::Observed { units: 1 })
        },
        &decision_cached(),
    );
    let first = h.decide(original).await;
    let dispatched = h.backend.dispatched().len();
    let served = h.decide("generation-served").await;
    assert_eq!(h.backend.dispatched().len(), dispatched, "a hit dispatched");
    let dc = served.record.decision_cache.as_ref().unwrap();
    assert_eq!(
        dc.outcome,
        rustev_contract::optimization::DecisionCacheOutcome::Hit
    );
    assert_eq!(served.record.cost.observed, 0);
    let (CoreEvidence::Recorded(a), CoreEvidence::Recorded(b)) =
        (&first.record.core, &served.record.core)
    else {
        panic!()
    };
    assert_eq!(
        a.judgment.record_canonical().unwrap(),
        b.judgment.record_canonical().unwrap()
    );
    let before = &first.text_result.unwrap().steps[0].items[0].generated;
    let after = &served.text_result.unwrap().steps[0].items[0].generated;
    let expected = fixture["fields"].as_object().unwrap();
    assert_eq!(after.len(), expected.len());
    for (name, want) in expected {
        let got = &after[name];
        assert_eq!(
            serde_json::to_value(&got.value).unwrap(),
            want["value"],
            "{name}"
        );
        assert_eq!(
            serde_json::to_value(&got.origin).unwrap(),
            want["origin"],
            "{name}"
        );
        assert_eq!(
            serde_json::to_value(&got.source).unwrap(),
            want["source"],
            "{name}"
        );
        assert_eq!(got.lineage, before[name].lineage, "{name}");
    }

    // A decision with a failed generation request is never admitted
    // (spec 044, 3.6.4), so its backstop is never served from an entry.
    let h = Harness::with_policy(
        with_tags_backstop,
        |_| {
            Answer::Fail(
                AdapterFailure::Permanent,
                "synthetic".into(),
                Charge::Observed { units: 1 },
            )
        },
        &decision_cached(),
    );
    let failed = h.decide("generation-failed").await;
    assert!(matches!(
        failed.text_result.unwrap().steps[0].items[0].generated["headline"].origin,
        FieldOrigin::Backstop { .. }
    ));
    let dispatched = h.backend.dispatched().len();
    let again = h.decide("generation-failed-again").await;
    assert!(h.backend.dispatched().len() > dispatched);
    assert_eq!(
        again.record.decision_cache.as_ref().unwrap().outcome,
        rustev_contract::optimization::DecisionCacheOutcome::Miss
    );
}

#[tokio::test]
async fn mixed_generated_repaired_backstop_slots_replay_cold_and_cached() {
    let h = Harness::new(
        |d| {
            let StepBody::Generate(g) = &mut d.steps[0].body else {
                panic!()
            };
            g.backstop
                .fields
                .insert("tags".into(), BackstopField::List(vec!["quiet".into()]));
        },
        |c| {
            let fields = if c.attempt_id.contains("repair:1") {
                BTreeMap::from([("why".into(), TextValue::Text("Repaired".into()))])
            } else {
                BTreeMap::from([("headline".into(), TextValue::Text("Generated".into()))])
            };
            Answer::Output(RawOutput::TextRecord(fields), Charge::Observed { units: 1 })
        },
    );
    for id in ["mixed", "mixed-cached"] {
        let (retained, text) = h.capture(id).await;
        assert_eq!(
            (
                text.counts.generated,
                text.counts.repaired,
                text.counts.backstop
            ),
            (1, 1, 1)
        );
        assert_eq!(text.text_origin, TextOrigin::Partial);
        if id == "mixed-cached" {
            assert_eq!(
                text.steps[0].items[0].generated["why"].source,
                TextSource::ServedFromCache {
                    original_decision_id: "mixed".into()
                }
            );
        }
        h.replay(&retained, &text);
    }
    assert_eq!(h.backend.dispatched().len(), 2);
}

#[path = "../../rustev-core/tests/common/output_screening.rs"]
mod output_screening;
#[tokio::test]
async fn output_screening_replays_captured_requests_without_dispatch() {
    for verdict in [0, 1, 2] {
        let h = Harness::new(
            |d| {
                let StepBody::Generate(g) = &mut d.steps[0].body else {
                    panic!()
                };
                g.screen.output = ScreenOutput::Screener {
                    backend: g.backend.clone(),
                };
            },
            move |call| {
                if call.task() == "rustev.screen/1" {
                    if verdict == 2 {
                        return Answer::Fail(
                            AdapterFailure::Permanent,
                            "screen outage".into(),
                            Charge::Observed { units: 1 },
                        );
                    }
                    Answer::Output(
                        RawOutput::Screen {
                            blocked: verdict == 1,
                            categories: vec![],
                            units: rustev_contract::output::ScreenUnits::NotReported,
                        },
                        Charge::Observed { units: 1 },
                    )
                } else {
                    answer()
                }
            },
        );
        let (retained, text) = h.capture("screened-output").await;
        assert_eq!(h.backend.dispatched().len(), 3);
        h.replay(&retained, &text);
    }
}

// Spec 078, 3.9 and section 5: a generate step whose output screener is a
// `rustev.screen-rules/1` program from `rustev-backend-rules`, run through
// `rustev-runtime` and replayed offline. SYNTHETIC lists and text (R-04).

use rustev_backend_rules::{LoadedBackend, load};
use rustev_contract::screening::{ScreenVerdict, ScreeningEvidence, screen_text_digest};
use std::sync::atomic::{AtomicUsize, Ordering};

/// A screen program; `scoped` limits `budget.claim` to `headline`.
fn screen_program(scoped: bool, phrase: &str) -> Value {
    let budget = if scoped {
        json!({ "only": ["headline"] })
    } else {
        json!("all")
    };
    json!({
        "schema": "rustev.screen-rules/1", "backend_id": "copy-screen",
        "policy_version": "2026-12-16.1", "limits": { "max_text_bytes": 4096 },
        "cost": { "units_per_call": 0 }, "case": "ascii_insensitive", "rules": [
            { "id": "price.currency-amount", "fields": "all", "any": [
                { "anchor": "none", "boundary": "none",
                  "atoms": [{ "text": "$" }, "opt_ws", "digits"] } ] },
            { "id": "budget.claim", "fields": budget, "any": [
                { "anchor": "none", "boundary": "word", "atoms": [{ "text": phrase }] } ] } ] })
}

fn screen_backend(program: &Value) -> LoadedBackend {
    load(&rustev_contract::canonical::canonical_value_bytes(program).unwrap()).unwrap()
}

/// The screen backend, counting its dispatches and keeping each request's
/// `instance`, so a test sees which field each request named.
struct Counted {
    inner: LoadedBackend,
    calls: AtomicUsize,
    instances: std::sync::Mutex<Vec<Value>>,
}
impl DecisionBackend for Counted {
    fn descriptor(&self) -> &BackendDescriptor {
        self.inner.descriptor()
    }
    fn cost_model(&self) -> rustev_contract::run::CostModel {
        self.inner.cost_model()
    }
    fn cost_bound(&self, projection: &[u8]) -> rustev_contract::run::CostBound {
        self.inner.cost_bound(projection)
    }
    fn infer<'a>(&'a self, call: AttemptCall<'a>) -> BoxFuture<'a, AttemptReport> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let p: Value = serde_json::from_slice(call.projection).unwrap();
        self.instances.lock().unwrap().push(p["instance"].clone());
        self.inner.infer(call)
    }
}

/// The generate fixture with `screen` bound as its output screener.
fn screened_plan(
    screen: &BackendDescriptor,
    edit: impl FnOnce(&mut Definition),
) -> Result<(rustev_core::Compiled, BackendDescriptor), rustev_core::Refusal> {
    let (mut d, p, mut b) = fixture();
    // Room for an 8 192-byte field, so only the screener can refuse it.
    if let OutputKind::TextRecord {
        max_output_bytes, ..
    } = &mut b.operations[0].output
    {
        *max_output_bytes = 16_384;
    }
    let StepBody::Generate(g) = &mut d.steps[0].body else {
        panic!()
    };
    let mut backend = g.backend.clone();
    backend.binding = BindingChoice::Backend(screen.backend_id.clone());
    g.screen.output = ScreenOutput::Screener { backend };
    d.limits.max_semantic_requests = 4;
    edit(&mut d);
    compile_with_templates(
        &d,
        &[b.clone(), screen.clone()],
        &[],
        &[],
        Some(&common::unlimited()),
        &[p],
    )
    .map(|c| (c, b))
}

struct ScreenHarness {
    rt: Runtime,
    fixture: common::Fixture,
    generator: Arc<Scripted>,
    screen: Arc<Counted>,
}
impl ScreenHarness {
    fn new(program: &Value, headline: &str, why: &str) -> Self {
        let screen = Arc::new(Counted {
            inner: screen_backend(program),
            calls: AtomicUsize::new(0),
            instances: Default::default(),
        });
        let (compiled, b) = screened_plan(screen.descriptor(), |_| {}).unwrap();
        let fields = BTreeMap::from([
            ("headline".into(), TextValue::Text(headline.into())),
            ("why".into(), TextValue::Text(why.into())),
            ("tags".into(), TextValue::List(vec!["quiet".into()])),
        ]);
        let generator = Scripted::new(b.clone(), move |_| {
            Answer::Output(
                RawOutput::TextRecord(fields.clone()),
                Charge::Observed { units: 1 },
            )
        });
        let rt = Runtime::builder(
            Arc::new(ManualClock::new()),
            Arc::new(Sink),
            rustev_runtime::RuntimeConfig {
                max_in_flight: 4,
                max_queued: 4,
                max_parallel_requests: 4,
                sink: rustev_runtime::SinkPolicy::FailDecision { timeout_ms: 1_000 },
            },
        )
        .backend(Arc::new(Handle(generator.clone())), 1)
        .backend(screen.clone(), 1)
        .build()
        .unwrap();
        let descriptors = vec![b, screen.descriptor().clone()];
        Self {
            rt,
            fixture: common::Fixture {
                compiled,
                descriptors,
                calibrations: vec![],
            },
            generator,
            screen,
        }
    }

    /// Capture one decision, replay it offline and check the replay
    /// reproduced the text result and judgment with no dispatch.
    async fn capture_and_replay(&self, id: &str) -> (common::Retained, TextResult) {
        let plan = self.rt.prepare(self.fixture.compiled.clone()).unwrap();
        let snapshot = snapshot(vec![]);
        let c = self
            .rt
            .decide_with_capture(
                &plan,
                common::decision(id, snapshot.clone()),
                &CancelSignal::new(),
                &CaptureConfig {
                    scope: common::scope(),
                    max_bytes: MAX_CAPTURE_BYTES,
                },
            )
            .await
            .unwrap();
        let text = c.result.as_ref().unwrap().text_result.clone().unwrap();
        let fixture = common::Fixture {
            compiled: self.fixture.compiled.clone(),
            descriptors: self.fixture.descriptors.clone(),
            calibrations: vec![],
        };
        let r = common::retained(fixture, snapshot, c);
        let (generated, screened) = (
            self.generator.dispatched().len(),
            self.screen.calls.load(Ordering::SeqCst),
        );
        let bundle = rustev_contract::replay::ReplayBundle::parse(
            &common::embedded(&r).record_canonical().unwrap(),
        )
        .unwrap();
        let got = common::reproduced(common::replay(&bundle));
        assert_eq!(
            got.text_result().unwrap().record_canonical().unwrap(),
            text.record_canonical().unwrap()
        );
        let CoreEvidence::Recorded(e) = &r.run.core else {
            panic!()
        };
        assert_eq!(
            got.judgment().record_canonical().unwrap(),
            e.judgment.record_canonical().unwrap()
        );
        // A second replay is byte-identical to the first.
        let again = common::reproduced(common::replay(&bundle));
        assert_eq!(
            again.text_result().unwrap().record_canonical().unwrap(),
            got.text_result().unwrap().record_canonical().unwrap()
        );
        assert_eq!(
            self.generator.dispatched().len(),
            generated,
            "replay dispatched"
        );
        assert_eq!(
            self.screen.calls.load(Ordering::SeqCst),
            screened,
            "replay screened"
        );
        (r, text)
    }
}

fn screening(r: &common::Retained) -> &[ScreeningEvidence] {
    let CoreEvidence::Recorded(e) = &r.run.core else {
        panic!()
    };
    e.screening.as_deref().unwrap()
}

#[tokio::test]
async fn a_field_scoped_screen_program_blocks_in_reach_fields_without_repair_and_replays() {
    let headline = "Cheapest stay in town";
    let why = "The cheapest of the quiet rooms";
    let h = ScreenHarness::new(&screen_program(true, "cheapest"), headline, why);
    let (r, text) = h.capture_and_replay("screen-rules-scoped").await;
    // One generate request: the blocked field is never repaired, though a
    // repair round is left (`max_attempts` 1).
    assert_eq!(h.generator.dispatched().len(), 1);
    // One request per text field, each naming its field; `tags` is a list
    // field and is not screened (3.9.4).
    assert_eq!(h.screen.calls.load(Ordering::SeqCst), 2);
    let mut instances = h.screen.instances.lock().unwrap().clone();
    instances.sort_by_key(|v| v.to_string());
    assert_eq!(
        instances,
        vec![json!({ "field": "headline" }), json!({ "field": "why" })]
    );
    let fields = &text.steps[0].items[0].generated;
    assert_eq!(
        fields["headline"].origin,
        FieldOrigin::Backstop {
            reason: TextReason::ScreenBlocked
        }
    );
    // `budget.claim` reaches only `headline`, so `why` passes.
    assert_eq!(fields["why"].origin, FieldOrigin::Generated);
    assert_eq!(fields["tags"].origin, FieldOrigin::Generated);

    let screen = h.screen.descriptor();
    let evidence = screening(&r);
    assert_eq!(evidence.len(), 2);
    for (e, (name, value, verdict, categories)) in evidence.iter().zip([
        (
            "headline",
            headline,
            ScreenVerdict::Blocked,
            vec!["budget.claim"],
        ),
        ("why", why, ScreenVerdict::Pass, vec![]),
    ]) {
        assert_eq!(e.field, format!("output:item_text/{name}"));
        assert_eq!(e.step, format!("screen-output:item_text:{name}"));
        assert_eq!(e.text_digest, screen_text_digest(value));
        assert_eq!(e.verdict, verdict);
        assert_eq!(e.categories, categories);
        assert_eq!(e.backend_id, "copy-screen");
        let LoadedBackend::Screen(program) = &h.screen.inner else {
            panic!()
        };
        assert_eq!(&e.artifact, program.artifact());
        assert_eq!(e.descriptor, screen.id().unwrap());
    }
    // The run record names rule ids, never the screened text.
    let bytes = String::from_utf8(r.run.record_canonical().unwrap()).unwrap();
    assert!(bytes.contains("budget.claim"));
    // The screened phrase in both cases it appears in, as well as each field.
    for secret in [headline, why, "cheapest", "Cheapest"] {
        assert!(!bytes.contains(secret), "{secret}");
    }
}

#[tokio::test]
async fn a_value_scoped_screen_program_names_every_matching_rule_and_replays() {
    // Every rule applies to every field and each request's instance is `{}`.
    let h = ScreenHarness::new(
        &screen_program(false, "cheapest"),
        "Cheapest at $ 1,299",
        "A quiet room near the park",
    );
    assert!(
        h.screen.descriptor().operations[0]
            .screen
            .as_ref()
            .unwrap()
            .scope
            == rustev_contract::descriptor::ScreenScope::Value
    );
    let (r, text) = h.capture_and_replay("screen-rules-value").await;
    assert!(
        h.screen
            .instances
            .lock()
            .unwrap()
            .iter()
            .all(|i| *i == json!({}))
    );
    let fields = &text.steps[0].items[0].generated;
    assert_eq!(
        fields["headline"].origin,
        FieldOrigin::Backstop {
            reason: TextReason::ScreenBlocked
        }
    );
    assert_eq!(fields["why"].origin, FieldOrigin::Generated);
    let evidence = screening(&r);
    assert_eq!(
        evidence[0].categories,
        vec!["budget.claim", "price.currency-amount"]
    );
    assert_eq!(evidence[1].verdict, ScreenVerdict::Pass);
    assert_eq!(h.generator.dispatched().len(), 1);
}

#[test]
fn a_changed_screen_program_changes_the_plan_and_prepare_refuses_the_old_plan() {
    let old = screen_backend(&screen_program(true, "cheapest"));
    let new = screen_backend(&screen_program(true, "cheaper"));
    let (old_plan, b) = screened_plan(old.descriptor(), |_| {}).unwrap();
    let (new_plan, _) = screened_plan(new.descriptor(), |_| {}).unwrap();
    // The same program reproduces every identity.
    let (again, _) = screened_plan(
        screen_backend(&screen_program(true, "cheapest")).descriptor(),
        |_| {},
    )
    .unwrap();
    assert_eq!(again.plan.id().unwrap(), old_plan.plan.id().unwrap());
    let (LoadedBackend::Screen(o), LoadedBackend::Screen(n)) = (&old, &new) else {
        panic!()
    };
    assert_ne!(o.artifact(), n.artifact());
    assert_ne!(
        old.descriptor().id().unwrap(),
        new.descriptor().id().unwrap()
    );
    assert_ne!(old_plan.plan.id().unwrap(), new_plan.plan.id().unwrap());

    let generator = Scripted::new(b, |_| unreachable!());
    let rt = Runtime::builder(
        Arc::new(ManualClock::new()),
        Arc::new(Sink),
        rustev_runtime::RuntimeConfig {
            max_in_flight: 4,
            max_queued: 4,
            max_parallel_requests: 4,
            sink: rustev_runtime::SinkPolicy::FailDecision { timeout_ms: 1_000 },
        },
    )
    .backend(Arc::new(Handle(generator)), 1)
    .backend(Arc::new(new), 1)
    .build()
    .unwrap();
    assert!(matches!(
        rt.prepare(old_plan),
        Err(rustev_runtime::PrepareError::DescriptorMismatch { backend_id }) if backend_id == "copy-screen"
    ));
    assert!(rt.prepare(new_plan).is_ok());
}

#[test]
fn a_text_field_longer_than_the_program_limit_is_refused_at_compile() {
    let mut program = screen_program(true, "cheapest");
    let screen = screen_backend(&program);
    let widen = |d: &mut Definition| {
        let StepBody::Generate(g) = &mut d.steps[0].body else {
            panic!()
        };
        let why = g
            .output
            .fields
            .iter_mut()
            .find(|f| f.name == "why")
            .unwrap();
        let GeneratedType::Text { max_bytes, .. } = &mut why.ty else {
            panic!()
        };
        *max_bytes = 8192;
    };
    let refusal = screened_plan(screen.descriptor(), widen).unwrap_err();
    assert_eq!(refusal.category, rustev_core::Category::NoCapableBackend);
    assert_eq!(refusal.detail, "no backend satisfies output screening");
    // At the limit the field binds.
    program["limits"]["max_text_bytes"] = json!(8192);
    screened_plan(screen_backend(&program).descriptor(), widen).unwrap();
}
