//! Spec 022 stage 1. All facts and peers here are synthetic.
mod common;
use common::*;
use rustev_contract::Decimal;
use rustev_contract::Document;
use rustev_contract::output::RawOutput;
use rustev_contract::run::Charge;
use rustev_core::seams::CancelSignal;
use rustev_eval::batch_qualification::{
    Agreement, AgreementBound, Answer, BatchQualification, BatchingConfig, Bindings, PairedAnswer,
    Ratio, Spend, Stage1Case, Stage1Result, Stage2, Verdict,
};
use rustev_jev::adapter::JevBackend;
use rustev_jev::binding::Batching;
use rustev_jev::binding::{JevBinding, Transport};
use rustev_jev::http::Secret;
use rustev_jev::production::*;
use rustev_jev::spend::{BudgetKind, SetClock, SpendJournal, SpendSummary};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

const TODAY: &str = "2026-10-22";
fn fact() -> Fact {
    Fact {
        reference: "SYNTHETIC fixture, not provider evidence".into(),
        recorded_on: TODAY.into(),
        valid_through: "2026-10-23".into(),
    }
}
fn binding() -> ProductionBinding {
    ProductionBinding {
        schema: SCHEMA.into(),
        usage: BindingUse::Production,
        decision: JevBinding::direct("jev-1.13.0"),
        mapping: SYNTHETIC_MECHANICS_MAPPING.into(),
        facts: TransportFacts {
            endpoint: "https://synthetic.invalid/v1/evaluate".into(),
            api_version: "synthetic/1".into(),
            tls_minimum: "TLS1.2".into(),
            root_store: "webpki".into(),
            host_certificate_pinning: false,
            phases: PhaseCeilings {
                resolution_ms: 1000,
                connect_ms: 1000,
                secure_handshake_ms: 1000,
                request_write_ms: 1000,
                first_response_byte_ms: 1000,
                response_body_ms: 1000,
                cancellation_ack_ms: 1000,
            },
            connections_reused: false,
            isolation_key: "one-connection-per-attempt".into(),
            retries: 0,
            follow_redirects: false,
            privacy_terms: fact(),
            retention_terms: "SYNTHETIC no retention".into(),
            training_terms: "SYNTHETIC no training".into(),
            zero_retention_options: Some(BTreeMap::from([(
                "zero_retention".into(),
                "true".into(),
            )])),
            price_source: fact(),
            input_usd_per_million: Decimal::from_units(42_000_000),
            output_usd_per_million: Decimal::ZERO,
            units_per_usd: 1_000_000_000,
            per_response_charge_reported: true,
            credential_custody_class: "host-callback".into(),
        },
        accepted_versions: vec![],
        gateway_pinning: None,
    }
}
struct Journal {
    journal: SpendJournal,
    path: std::path::PathBuf,
}
impl Journal {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "rustev-022-{}-{}.jsonl",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ));
        let journal =
            SpendJournal::open(&path, BudgetKind::Testing, Arc::new(SetClock::new(0))).unwrap();
        Self { journal, path }
    }
}
impl Drop for Journal {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}
fn mechanics(
    b: ProductionBinding,
    endpoint: &str,
    journal: &Journal,
    count: Arc<AtomicUsize>,
) -> (JevBackend, Arc<KeepExchanges>) {
    let sink = Arc::new(KeepExchanges::default());
    let callback = Arc::new(move || {
        count.fetch_add(1, Ordering::SeqCst);
        Ok(Secret::new(KEY))
    });
    let backend = JevBackend::new_mechanics(
        "production-fixture",
        b,
        endpoint,
        callback,
        sink.clone(),
        journal.journal.clone(),
        TODAY,
    )
    .unwrap();
    (backend, sink)
}

#[test]
fn missing_stale_conflicting_and_invalid_facts_refuse_construction() {
    let base = binding();
    base.check_facts(TODAY, 5000).unwrap();
    let changes: Vec<fn(&mut ProductionBinding)> = vec![
        |b| b.decision.transport = Transport::Gateway,
        |b| b.decision.transport = Transport::GatewayTypesafeBase,
        |b| b.decision.version_pin = None,
        |b| b.facts.privacy_terms.reference.clear(),
        |b| b.facts.privacy_terms.valid_through = "2026-10-21".into(),
        |b| b.facts.privacy_terms.recorded_on = "2026-02-30".into(),
        |b| b.facts.retention_terms.clear(),
        |b| b.facts.training_terms.clear(),
        |b| b.facts.endpoint = "http://127.0.0.1/v1/evaluate".into(),
        |b| b.facts.api_version.clear(),
        |b| b.facts.root_store.clear(),
        |b| b.facts.tls_minimum = "TLS1.0".into(),
        |b| b.facts.tls_minimum = "TLS1.3".into(),
        |b| b.facts.root_store = "host".into(),
        |b| b.facts.host_certificate_pinning = true,
        |b| b.facts.phases.connect_ms = 0,
        |b| b.facts.phases.response_body_ms = 0,
        |b| b.facts.connections_reused = true,
        |b| b.facts.retries = 1,
        |b| b.facts.follow_redirects = true,
        |b| b.facts.credential_custody_class.clear(),
        |b| b.facts.price_source.reference.clear(),
        |b| b.facts.input_usd_per_million = Decimal::from_i64(-1),
        |b| b.accepted_versions = vec!["".into()],
        |b| b.accepted_versions = vec!["jev-other".into(); 2],
        |b| {
            b.gateway_pinning = Some(GatewayPinning {
                observation: fact(),
                owner_authorization: "SYNTHETIC".into(),
                request_version_field: "model".into(),
                response_version_field: "model".into(),
                exact_version_honored: true,
                unavailable_version_refused: true,
                typesafe_only_observed: true,
            })
        },
        |b| b.facts.endpoint = "https://synthetic.invalid".into(),
        |b| b.mapping.clear(),
        |b| b.facts.isolation_key = "shared".into(),
        |b| b.facts.units_per_usd = 1,
        |b| b.facts.output_usd_per_million = Decimal::from_i64(-1),
        |b| b.facts.zero_retention_options = Some(BTreeMap::new()),
        |b| b.facts.zero_retention_options = Some(BTreeMap::from([(" ".into(), "true".into())])),
        |b| {
            b.facts.zero_retention_options =
                Some(BTreeMap::from([("zero_retention".into(), " ".into())]))
        },
    ];
    for change in changes {
        let mut b = base.clone();
        change(&mut b);
        assert!(b.check_facts(TODAY, 5000).is_err(), "{b:?}");
        let called = Arc::new(AtomicUsize::new(0));
        let copy = called.clone();
        assert!(
            JevBackend::new_production(
                "production-refusal",
                b,
                Arc::new(move || {
                    copy.fetch_add(1, Ordering::SeqCst);
                    Ok(Secret::new(KEY))
                }),
                None,
                None,
                Arc::new(KeepExchanges::default()),
                Journal::new().journal.clone(),
                TODAY,
            )
            .is_err()
        );
        assert_eq!(called.load(Ordering::SeqCst), 0);
    }
    assert!(
        qualification_binding("https://127.0.0.1:1/v1/systemone")
            .production_eligible(None, TODAY, 5000)
            .unwrap_err()
            .0
            .contains("accepted qualification is missing")
    );
}

#[test]
fn gateway_documentation_or_claimed_observations_cannot_enable_unverified_mapping() {
    let mut b = binding();
    b.decision.transport = Transport::Gateway;
    b.gateway_pinning = Some(GatewayPinning {
        observation: fact(),
        owner_authorization: "SYNTHETIC".into(),
        request_version_field: "model".into(),
        response_version_field: "model".into(),
        exact_version_honored: true,
        unavailable_version_refused: true,
        typesafe_only_observed: true,
    });
    assert!(b.production_eligible(None, TODAY, 5000).is_err());
    b.gateway_pinning
        .as_mut()
        .unwrap()
        .unavailable_version_refused = false;
    assert!(b.check_facts(TODAY, 5000).is_err());
}

#[tokio::test]
async fn pinned_mismatched_missing_malformed_and_tolerated_versions() {
    for (version, tolerance, succeeds) in [
        (serde_json::json!("jev-1.13.0"), false, true),
        (serde_json::json!("jev-other"), false, false),
        (serde_json::Value::Null, false, false),
        (serde_json::json!({"version":"jev-1.13.0"}), false, false),
        (serde_json::json!("jev-other"), true, true),
    ] {
        let mut response =
            fixture("synthetic-direct-pinned-version-200.json")["response_body"].clone();
        response["model"] = version.clone();
        let g = gateway(move |_| ok_json(&response)).await;
        let mut b = binding();
        if tolerance {
            b.accepted_versions.push("jev-other".into());
        }
        let count = Arc::new(AtomicUsize::new(0));
        let j = Journal::new();
        let (backend, sink) = mechanics(b, &g.url(), &j, count.clone());
        assert_eq!(count.load(Ordering::SeqCst), 0);
        let report = call(
            &backend,
            "pin/1",
            &boolean_projection(),
            5000,
            &CancelSignal::new(),
        )
        .await;
        assert_eq!(report.result.is_ok(), succeeds);
        if !succeeds {
            assert_eq!(code(&report), "identity_mismatch");
        }
        assert_eq!(count.load(Ordering::SeqCst), 1);
        assert_eq!(g.hits(), 1);
        let records = sink.records();
        // Acceptance 4: the served identity is recorded on a refusal too.
        assert_eq!(records[0].served.identity.as_deref(), version.as_str());
        // 3.2.1: the call goes to the path the binding names.
        assert_eq!(g.seen()[0].path, "/v1/evaluate");
        assert_eq!(records[0].privacy_requested["zero_retention"], "true");
        assert_eq!(g.seen()[0].json()["privacy"]["zero_retention"], "true");
        assert!(!serde_json::to_string(&records).unwrap().contains(KEY));
        assert_eq!(report.charge, Charge::Observed { units: 105 });
    }
    assert_loopback_only();
}

#[tokio::test]
async fn http_failures_and_no_cost_are_local_fixtures() {
    for (fixture_name, expected) in [
        (
            "recorded-call1-boolean-criteria-array-400.json",
            "malformed_request",
        ),
        ("synthetic-unauthorized-401.json", "unauthorized"),
        ("recorded-call2-zdr-hobby-403.json", "unauthorized"),
        ("synthetic-rate-limited-429.json", "rate_limited"),
        ("synthetic-overloaded-503.json", "overloaded"),
        ("synthetic-remote-error-500.json", "remote_error"),
    ] {
        let g = fixture_gateway(fixture_name).await;
        let j = Journal::new();
        let (backend, _) = mechanics(binding(), &g.url(), &j, Arc::new(AtomicUsize::new(0)));
        let r = call(
            &backend,
            "error/1",
            &boolean_projection(),
            5000,
            &CancelSignal::new(),
        )
        .await;
        assert_eq!(code(&r), expected, "{fixture_name}");
        assert_eq!(g.hits(), 1);
    }
    // 3.7.4.3: the prices are the binding's own: twice the default for
    // 2500 input tokens, and one dollar per million for 20 output tokens.
    let mut priced = binding();
    priced.facts.input_usd_per_million = Decimal::from_units(84_000_000);
    priced.facts.output_usd_per_million = Decimal::from_i64(1);
    for (usage, b, expected, estimate) in [
        (false, binding(), Charge::Unknown, 1),
        (true, binding(), Charge::Estimated { units: 105000 }, 1),
        (true, priced, Charge::Estimated { units: 230000 }, 2),
    ] {
        let mut response =
            fixture("synthetic-direct-pinned-version-200.json")["response_body"].clone();
        response.as_object_mut().unwrap().remove("providerMetadata");
        if !usage {
            response.as_object_mut().unwrap().remove("usage");
        }
        let g = gateway(move |_| ok_json(&response)).await;
        let j = Journal::new();
        let (backend, _) = mechanics(b, &g.url(), &j, Arc::new(AtomicUsize::new(0)));
        let (base, _) = mechanics(binding(), &g.url(), &j, Arc::new(AtomicUsize::new(0)));
        let projection = boolean_projection();
        assert_eq!(
            backend.estimate(&projection),
            estimate * base.estimate(&projection)
        );
        let r = call(
            &backend,
            "cost/1",
            &boolean_projection(),
            5000,
            &CancelSignal::new(),
        )
        .await;
        assert!(r.result.is_ok());
        assert_eq!(r.charge, expected);
    }
}

#[test]
fn development_evidence_and_changed_bindings_require_requalification() {
    let base = binding();
    let original = base.artifact().unwrap();
    assert!(check_evidence(&base, &JevBinding::gateway().artifact().unwrap()).is_err());
    let changes: Vec<fn(&mut ProductionBinding)> = vec![
        |b| b.usage = BindingUse::Development,
        |b| b.decision.transport = Transport::Gateway,
        |b| b.decision.version_pin = Some("new-version".into()),
        |b| b.mapping = "another-mapping".into(),
        |b| {
            b.decision.option_descriptions.insert(
                "task".into(),
                BTreeMap::from([("a".into(), "description".into())]),
            );
        },
        |b| b.accepted_versions.push("another-version".into()),
        |b| b.facts.zero_retention_options = None,
        |b| b.facts.price_source.reference = "new price".into(),
    ];
    for change in changes {
        let mut b = base.clone();
        change(&mut b);
        assert!(check_evidence(&b, &original).is_err());
    }
}

#[test]
fn billing_differences_are_signed_and_do_not_rewrite_the_journal() {
    let s = SpendSummary {
        budget: BudgetKind::Production,
        period: "2026-10".into(),
        cap: 1000,
        observed: 100,
        estimated: 20,
        liability: 30,
        outstanding: 10,
        headroom: 840,
    };
    let before = s.clone();
    let r = Reconciliation::compare(
        &s,
        "credential-ref",
        "credential-ref",
        "2026-10",
        "invoice/1",
        170,
    )
    .unwrap();
    assert_eq!(
        r,
        Reconciliation {
            period: "2026-10".into(),
            credential_reference: "credential-ref".into(),
            provider_record: "invoice/1".into(),
            observed: 100,
            estimated: 20,
            liability: 30,
            outstanding: 10,
            billed: 170,
            billed_minus_observed: 70,
            billed_minus_committed: 10,
        }
    );
    let r = Reconciliation::compare(
        &s,
        "credential-ref",
        "credential-ref",
        "2026-10",
        "invoice/2",
        90,
    )
    .unwrap();
    assert_eq!(r.billed_minus_observed, -10);
    assert_eq!(r.billed_minus_committed, -70);
    assert_eq!(s, before);
    assert!(Reconciliation::compare(&s, "a", "b", "2026-10", "invoice", 170).is_err());
    assert!(Reconciliation::compare(&s, "a", "a", "2026-11", "invoice", 170).is_err());
    assert!(Reconciliation::compare(&s, "", "", "2026-10", "invoice", 170).is_err());
    assert!(Reconciliation::compare(&s, "a", "a", "2026-10", " ", 170).is_err());
    let mut testing = s.clone();
    testing.budget = BudgetKind::Testing;
    assert!(Reconciliation::compare(&testing, "a", "a", "2026-10", "invoice", 170).is_err());
}

#[test]
#[ignore = "stage 3 needs stage 2 mapping, owner authority, admitted dataset or explicitly limited synthetic provenance, metrics and spend record"]
fn live_production_qualification() {
    panic!("No production qualification evidence");
}

#[test]
fn schema_one_bytes_and_identity_are_unchanged() {
    let b = JevBinding::gateway();
    assert_eq!(
        b.canonical().unwrap(),
        include_bytes!("fixtures/development-binding-v1.golden.json")
    );
    assert_eq!(
        b.artifact().unwrap().to_string(),
        "sha256:af4afc636a552b9397ca37e02d25c5c5271f99347684c1dfd9e73fb6d864d71f"
    );
}

#[test]
fn production_preparation_refuses_a_development_gateway_fallback() {
    use rustev_contract::Identified;
    use rustev_contract::descriptor::OutputKind;
    use rustev_contract::plan::{DeclaredExecution, FallbackBinding, PlanExecution};
    let mut plan = support_compiled(None).plan;
    let policy = execution(rustev_contract::execution::CostPolicy::Unlimited, vec![]);
    plan.execution = PlanExecution::Declared(Box::new(DeclaredExecution {
        id: policy.id().unwrap(),
        policy,
        fallbacks: vec![FallbackBinding {
            step: "topic".into(),
            target: 1,
            backend_id: "development-gateway".into(),
            artifact: JevBinding::gateway().artifact().unwrap(),
            descriptor: descriptors()[0].id().unwrap(),
            output: OutputKind::Distribution,
        }],
        decision_cache: None,
    }));
    // Keep only the fallback to prove that it is independently examined.
    plan.steps.clear();
    assert!(
        check_production_plan(&plan, &[binding()], &[], TODAY, 5000)
            .unwrap_err()
            .0
            .contains("development")
    );
}

#[tokio::test]
async fn callback_failure_is_unsent_and_journal_cap_precedes_callback() {
    let j = Journal::new();
    let sink = Arc::new(KeepExchanges::default());
    let count = Arc::new(AtomicUsize::new(0));
    let c = count.clone();
    let backend = JevBackend::new_mechanics(
        "test",
        binding(),
        "http://127.0.0.1:1",
        Arc::new(move || {
            c.fetch_add(1, Ordering::SeqCst);
            Err(Unresolved("no credential"))
        }),
        sink.clone(),
        j.journal.clone(),
        TODAY,
    )
    .unwrap();
    let r = call(
        &backend,
        "credential/1",
        &boolean_projection(),
        5000,
        &CancelSignal::new(),
    )
    .await;
    assert_eq!(code(&r), "transport_unsent");
    assert_eq!(r.charge, Charge::Observed { units: 0 });
    assert!(!sink.records()[0].bytes_sent);
    assert_eq!(count.load(Ordering::SeqCst), 1);
    j.journal
        .reserve("exhaust", rustev_jev::spend::TESTING_CAP_UNITS)
        .unwrap();
    let r = call(
        &backend,
        "credential/2",
        &boolean_projection(),
        5000,
        &CancelSignal::new(),
    )
    .await;
    assert!(r.result.is_err());
    assert_eq!(count.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn direct_fixture_matrix_records_each_served_identity() {
    let matrix = fixture("synthetic-022-direct.json");
    for case in matrix["cases"].as_array().unwrap() {
        let body = serde_json::to_vec(&case["response_body"]).unwrap();
        let status = case["status"].as_u64().unwrap() as u16;
        let g = gateway(move |_| Canned::Reply(status, vec![], body.clone())).await;
        let mut b = binding();
        let name = case["name"].as_str().unwrap();
        if name == "tolerance" {
            b.accepted_versions.push("jev-other".into());
        }
        let j = Journal::new();
        let (backend, sink) = mechanics(b, &g.url(), &j, Arc::new(AtomicUsize::new(0)));
        let r = call(
            &backend,
            "fixture/1",
            &boolean_projection(),
            5000,
            &CancelSignal::new(),
        )
        .await;
        let rec = &sink.records()[0];
        assert_eq!(rec.members.len(), 1);
        if name == "pin-match" || name == "tolerance" || name == "no-cost" {
            assert!(r.result.is_ok());
            assert!(rec.served.identity.is_some());
        } else if status == 200 {
            assert_eq!(code(&r), "identity_mismatch");
        } else {
            assert!(r.result.is_err());
        }
        if name == "no-cost" {
            assert_eq!(r.charge, Charge::Unknown);
        }
        assert_eq!(g.hits(), 1);
    }
}

#[test]
fn schema_two_requires_complete_facts_and_round_trips_without_defaults() {
    let b = binding();
    assert_eq!(
        ProductionBinding::parse(&b.canonical().unwrap()).unwrap(),
        b
    );
    let mut json = serde_json::to_value(&b).unwrap();
    json["facts"]
        .as_object_mut()
        .unwrap()
        .remove("privacy_terms");
    assert!(ProductionBinding::parse(&serde_json::to_vec(&json).unwrap()).is_err());
    let mut json = serde_json::to_value(&b).unwrap();
    json["facts"]
        .as_object_mut()
        .unwrap()
        .remove("zero_retention_options");
    assert!(ProductionBinding::parse(&serde_json::to_vec(&json).unwrap()).is_err());
}

#[test]
fn provider_billing_is_required_to_settle_production_liability() {
    let path =
        std::env::temp_dir().join(format!("rustev-022-billing-{}.jsonl", std::process::id()));
    let clock = Arc::new(SetClock::new(0));
    let journal = SpendJournal::open(&path, BudgetKind::Production, clock).unwrap();
    let reservation = journal.reserve("possibly-continuing", 100).unwrap();
    journal.settle(reservation, Charge::Unknown);
    assert!(!journal.reconcile(reservation.seq, 0));
    let mut line = BillingSettlement {
        credential_reference: "host-account".into(),
        provider_record: "provider-invoice/1".into(),
        period: "1970-02".into(),
        reservation: reservation.seq,
        observed_units: 45,
    };
    assert!(journal.reconcile_billing("host-account", &line).is_err());
    assert_eq!(journal.summary().liability, 100);
    line.period = "1970-01".into();
    assert!(journal.reconcile_billing("other-account", &line).is_err());
    let mut blank = line.clone();
    blank.credential_reference.clear();
    assert!(journal.reconcile_billing("", &blank).is_err());
    let mut blank = line.clone();
    blank.provider_record = " ".into();
    assert!(journal.reconcile_billing("host-account", &blank).is_err());
    assert_eq!(journal.summary().liability, 100);
    journal.reconcile_billing("host-account", &line).unwrap();
    assert_eq!(journal.summary().liability, 0);
    assert_eq!(journal.summary().observed, 45);
    // One settlement per reservation.
    line.observed_units = 60;
    assert!(journal.reconcile_billing("host-account", &line).is_err());
    assert_eq!(journal.summary().observed, 45);
    drop(journal);
    std::fs::remove_file(path).unwrap();
    // A testing journal is never settled from a billing line.
    let j = Journal::new();
    let reservation = j.journal.reserve("testing", 100).unwrap();
    j.journal.settle(reservation, Charge::Unknown);
    line.period = BudgetKind::Testing.period(0);
    line.reservation = reservation.seq;
    assert!(j.journal.reconcile_billing("host-account", &line).is_err());
    assert_eq!(j.journal.summary().liability, 100);
}

#[test]
fn every_phase_is_required_positive_and_part_of_identity() {
    let base = binding();
    let json = serde_json::to_value(&base).unwrap();
    for key in [
        "resolution_ms",
        "connect_ms",
        "secure_handshake_ms",
        "request_write_ms",
        "first_response_byte_ms",
        "response_body_ms",
        "cancellation_ack_ms",
    ] {
        let mut changed = json.clone();
        changed["facts"]["phases"][key] = serde_json::json!(101);
        let changed: ProductionBinding = serde_json::from_value(changed).unwrap();
        assert_ne!(base.artifact().unwrap(), changed.artifact().unwrap());
        let mut zero = json.clone();
        zero["facts"]["phases"][key] = serde_json::json!(0);
        let zero: ProductionBinding = serde_json::from_value(zero).unwrap();
        assert!(zero.check_facts(TODAY, 5000).is_err());
        let mut missing = json.clone();
        missing["facts"]["phases"]
            .as_object_mut()
            .unwrap()
            .remove(key);
        assert!(ProductionBinding::parse(&serde_json::to_vec(&missing).unwrap()).is_err());
    }
    // Ceilings greater than the budget are clipped at phase entry, not rejected.
    assert!(base.check_facts(TODAY, 1).is_ok());
    assert!(base.check_facts(TODAY, 0).is_err());
}

#[tokio::test(start_paused = true)]
async fn phases_share_one_budget_without_replenishing_it() {
    use rustev_contract::remote::{PhaseLimit, TransportPhase};
    use rustev_jev::budget::Budget;
    use rustev_jev::http::TransportError;
    use rustev_jev::phases::{PhaseClock, phased};
    use rustev_jev::wire::SentTracker;
    use std::time::Duration;
    let budget = Budget::from_ms(100);
    let policy = binding().facts.phases.policy();
    let clock = PhaseClock::start(policy, budget, TransportPhase::Resolution);
    tokio::time::advance(Duration::from_millis(30)).await;
    clock.enter(TransportPhase::Connect);
    tokio::time::advance(Duration::from_millis(40)).await;
    clock.enter(TransportPhase::SecureHandshake);
    let error = phased::<(), _>(&clock, &SentTracker::default(), std::future::pending())
        .await
        .unwrap_err();
    let TransportError::PhaseExpired(expiry) = error else {
        panic!("expected phase expiry")
    };
    assert_eq!(expiry.phase, TransportPhase::SecureHandshake);
    assert_eq!(expiry.ceiling_ms, 1000);
    assert_eq!(expiry.allowance_ms, 30);
    assert_eq!(expiry.limit, PhaseLimit::Budget);
    assert!(budget.expired());
}

#[tokio::test]
async fn declared_first_byte_ceiling_is_used_directly() {
    use rustev_contract::remote::{PhaseLimit, TransportPhase};
    let held = Arc::new(tokio::sync::Semaphore::new(0));
    let g = gateway(move |_| Canned::Held(held.clone(), Box::new(ok_json(&serde_json::json!({})))))
        .await;
    let mut b = binding();
    b.facts.phases.first_response_byte_ms = 40;
    let journal = Journal::new();
    let (backend, sink) = mechanics(b, &g.url(), &journal, Arc::new(AtomicUsize::new(0)));
    let report = call(
        &backend,
        "phase/1",
        &boolean_projection(),
        5000,
        &CancelSignal::new(),
    )
    .await;
    assert_eq!(code(&report), "transport_interrupted");
    let records = sink.until_records(1).await;
    let expiry = records[0].phase_expiry.as_ref().unwrap();
    assert_eq!(expiry.phase, TransportPhase::FirstResponseByte);
    assert_eq!(expiry.ceiling_ms, 40);
    assert_eq!(expiry.allowance_ms, 40);
    assert_eq!(expiry.limit, PhaseLimit::Ceiling);
}

#[tokio::test]
async fn reuse_off_is_explicit_and_each_exchange_opens_a_connection() {
    let b = binding();
    assert!(!b.facts.connections_reused);
    let json = serde_json::to_value(&b).unwrap();
    for field in ["connections_reused", "isolation_key"] {
        let mut missing = json.clone();
        missing["facts"].as_object_mut().unwrap().remove(field);
        assert!(ProductionBinding::parse(&serde_json::to_vec(&missing).unwrap()).is_err());
    }
    for change in [
        (true, "one-connection-per-attempt"),
        (true, "claimed-isolation-key"),
        (false, ""),
    ] {
        let mut invalid = b.clone();
        invalid.facts.connections_reused = change.0;
        invalid.facts.isolation_key = change.1.into();
        assert_ne!(b.artifact().unwrap(), invalid.artifact().unwrap());
        assert!(invalid.check_facts(TODAY, 5000).is_err());
    }
    let response = fixture("synthetic-direct-pinned-version-200.json")["response_body"].clone();
    let g = gateway(move |_| ok_json(&response)).await;
    let journal = Journal::new();
    let (backend, _) = mechanics(b, &g.url(), &journal, Arc::new(AtomicUsize::new(0)));
    for id in ["connections/1", "connections/2"] {
        assert!(
            call(
                &backend,
                id,
                &boolean_projection(),
                5000,
                &CancelSignal::new()
            )
            .await
            .result
            .is_ok()
        );
    }
    assert_eq!(g.hits(), 2);
    assert_eq!(g.connections.load(Ordering::SeqCst), 2);
}

/// 3.7.1: the mechanics constructor takes only a loopback address, a testing
/// journal and the synthetic mapping. Construction opens no connection.
#[test]
fn mechanics_is_loopback_testing_and_synthetic_only() {
    let local = "http://127.0.0.1:1";
    let mut direct = binding();
    direct.mapping = rustev_jev::binding::DIRECT_MAPPING_VERSION.into();
    let (testing, production) = (Journal::new(), production_journal());
    let count = Arc::new(AtomicUsize::new(0));
    for (what, b, endpoint, journal, built) in [
        ("accepted", binding(), local, &testing, true),
        ("a name", binding(), "https://api.invalid", &testing, false),
        (
            "an address",
            binding(),
            "https://192.0.2.1",
            &testing,
            false,
        ),
        ("production journal", binding(), local, &production, false),
        ("direct mapping", direct, local, &testing, false),
    ] {
        let c = count.clone();
        let backend = JevBackend::new_mechanics(
            "mechanics",
            b,
            endpoint,
            Arc::new(move || {
                c.fetch_add(1, Ordering::SeqCst);
                Ok(Secret::new(KEY))
            }),
            Arc::new(KeepExchanges::default()),
            journal.journal.clone(),
            TODAY,
        );
        assert_eq!(backend.is_ok(), built, "{what}");
    }
    assert_eq!(count.load(Ordering::SeqCst), 0, "no credential lookup");
}

/// A stage 3 binding (3.7.4): the direct mapping, at `endpoint`.
fn qualification_binding(endpoint: &str) -> ProductionBinding {
    let mut b = binding();
    b.mapping = rustev_jev::binding::DIRECT_MAPPING_VERSION.into();
    b.facts.endpoint = endpoint.into();
    b
}

fn qualification(
    b: ProductionBinding,
    journal: SpendJournal,
    count: Arc<AtomicUsize>,
) -> Result<(JevBackend, Arc<KeepExchanges>), rustev_jev::adapter::SetupError> {
    let sink = Arc::new(KeepExchanges::default());
    let callback = Arc::new(move || {
        count.fetch_add(1, Ordering::SeqCst);
        Ok(Secret::new(KEY))
    });
    JevBackend::new_qualification("qualification", b, callback, sink.clone(), journal, TODAY)
        .map(|backend| (backend, sink))
}

#[test]
fn qualification_refuses_everything_3_7_4_forbids_before_any_credential() {
    let endpoint = "https://api.typesafe.invalid/v1/systemone";
    let count = Arc::new(AtomicUsize::new(0));
    let refused = |b: ProductionBinding, journal: SpendJournal| {
        qualification(b, journal, count.clone()).is_err()
    };
    let testing = || Journal::new();
    // The direct mapping and a testing journal: built, no credential read.
    let j = testing();
    assert!(
        qualification(
            qualification_binding(endpoint),
            j.journal.clone(),
            count.clone()
        )
        .is_ok()
    );
    // A production journal.
    let path = std::env::temp_dir().join(format!("rustev-022-q-{}.jsonl", std::process::id()));
    let production =
        SpendJournal::open(&path, BudgetKind::Production, Arc::new(SetClock::new(0))).unwrap();
    assert!(refused(qualification_binding(endpoint), production));
    let _ = std::fs::remove_file(&path);
    // The synthetic mechanics mapping, or a decision binding on mapping/1.
    let j = testing();
    assert!(refused(binding(), j.journal.clone()));
    let mut b = qualification_binding(endpoint);
    b.decision.mapping_version = rustev_jev::binding::MAPPING_VERSION.into();
    assert!(refused(b, j.journal.clone()));
    // A Gateway decision binding.
    let mut b = qualification_binding(endpoint);
    b.decision.transport = Transport::Gateway;
    assert!(refused(b, j.journal.clone()));
    // A plaintext endpoint, or facts that fail 3.4.
    assert!(refused(
        qualification_binding("http://api.typesafe.invalid/v1/systemone"),
        j.journal.clone()
    ));
    let mut b = qualification_binding(endpoint);
    b.facts.retention_terms = String::new();
    assert!(refused(b, j.journal.clone()));
    assert_eq!(count.load(Ordering::SeqCst), 0, "no credential lookup");
}

#[test]
fn only_the_synthetic_mapping_adds_a_privacy_member() {
    use rustev_jev::adapter::production_body;
    let body = br#"{"model":"jev-1.14.0","questions":{},"state":{}}"#.to_vec();
    // The direct mapping sends spec 012's body unchanged: a `privacy`
    // member made every request of the second stage 3 run HTTP 400.
    let direct = qualification_binding("https://api.typesafe.invalid/v1/systemone");
    assert_eq!(production_body(&direct, body.clone()), body);
    let synthetic: serde_json::Value =
        serde_json::from_slice(&production_body(&binding(), body)).unwrap();
    assert_eq!(synthetic["privacy"]["zero_retention"], "true");
}

#[test]
fn a_qualification_adapter_takes_the_endpoint_origin() {
    use rustev_jev::adapter::origin;
    // The client prefixes an endpoint's own path, so the binding's full
    // endpoint must not be the base: that sent `/v1/systemone/v1/systemone`
    // (HTTP 404) in the first stage 3 run.
    assert_eq!(
        origin("https://api.typesafe.ai/v1/systemone").unwrap(),
        "https://api.typesafe.ai"
    );
    assert_eq!(
        origin("https://127.0.0.1:8443/v1/systemone/").unwrap(),
        "https://127.0.0.1:8443"
    );
    assert_eq!(
        origin("https://api.typesafe.ai").unwrap(),
        "https://api.typesafe.ai"
    );
}

#[tokio::test]
async fn a_qualification_record_names_the_production_binding_and_stage_3() {
    // A loopback port nothing listens on: the attempt fails at connect, so
    // no request leaves the machine, and the record is still delivered.
    let dead = dead_url().await;
    let endpoint = format!("{}/v1/systemone", dead.replacen("http://", "https://", 1));
    let b = qualification_binding(&endpoint);
    let artifact = b.artifact().unwrap();
    let j = Journal::new();
    let count = Arc::new(AtomicUsize::new(0));
    let (backend, sink) = qualification(b.clone(), j.journal.clone(), count.clone()).unwrap();
    assert_eq!(backend.artifact(), &artifact);
    let r = call(
        &backend,
        "qualification/1",
        &boolean_projection(),
        5_000,
        &CancelSignal::new(),
    )
    .await;
    assert!(r.result.is_err());
    let rec = &sink.until_records(1).await[0];
    assert_eq!(rec.binding, artifact);
    assert_eq!(rec.protocol, rustev_jev::binding::DIRECT_MAPPING_VERSION);
    assert_eq!(rec.privacy_requested["qualification"], "stage 3");
    assert_eq!(rec.privacy_requested["zero_retention"], "true");
    // Stage 3 keeps its request and response bytes.
    assert!(!sink.retained().is_empty());
    // 3.8.5: a binding that cannot ask for zero retention records that.
    let mut without = b.clone();
    without.facts.zero_retention_options = None;
    let (backend, sink) = qualification(without, j.journal.clone(), count.clone()).unwrap();
    let r = call(
        &backend,
        "qualification/2",
        &boolean_projection(),
        5_000,
        &CancelSignal::new(),
    )
    .await;
    assert!(r.result.is_err());
    assert_eq!(
        sink.until_records(1).await[0].privacy_requested["zero_retention"],
        "unsupported by provider"
    );
    // Still never a production construction.
    assert!(b.production_eligible(None, TODAY, 5_000).is_err());
    assert_loopback_only();
}

fn accepted_record(b: &ProductionBinding) -> Qualification {
    Qualification {
        binding: b.artifact().unwrap(),
        calls: fact(),
        owner_authorization: "synthetic-decisions/accept-stage-3".into(),
        dataset: QualificationDataset::SyntheticProvenance {
            dataset: "synthetic-set/1".into(),
            limitation: "Synthetic provenance only, no real-data quality claim".into(),
        },
        report_reference: "synthetic-reports/1".into(),
        spend_journal_reference: "synthetic-journals/1".into(),
        observed_units: 10,
        estimated_units: 20,
        unresolved_liability_units: 30,
    }
}

fn production_journal() -> Journal {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let path = std::env::temp_dir().join(format!(
        "rustev-022-production-{}-{}.jsonl",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::SeqCst)
    ));
    let journal =
        SpendJournal::open(&path, BudgetKind::Production, Arc::new(SetClock::new(0))).unwrap();
    Journal { journal, path }
}

fn production(
    b: ProductionBinding,
    record: Option<&Qualification>,
    journal: SpendJournal,
    count: Arc<AtomicUsize>,
) -> Result<(JevBackend, Arc<KeepExchanges>), rustev_jev::adapter::SetupError> {
    batched_production(b, record, None, journal, count)
}

fn batched_production(
    b: ProductionBinding,
    record: Option<&Qualification>,
    batch: Option<&BatchQualification>,
    journal: SpendJournal,
    count: Arc<AtomicUsize>,
) -> Result<(JevBackend, Arc<KeepExchanges>), rustev_jev::adapter::SetupError> {
    let sink = Arc::new(KeepExchanges::default());
    let callback = Arc::new(move || {
        count.fetch_add(1, Ordering::SeqCst);
        Ok(Secret::new(KEY))
    });
    JevBackend::new_production(
        "production",
        b,
        callback,
        record,
        batch,
        sink.clone(),
        journal,
        TODAY,
    )
    .map(|backend| (backend, sink))
}

#[test]
fn production_refuses_each_invalid_acceptance_before_credentials() {
    let base = qualification_binding("https://127.0.0.1:1/v1/systemone");
    let j = production_journal();
    let count = Arc::new(AtomicUsize::new(0));
    type Change = (&'static str, fn(&mut Qualification));
    let changes: Vec<Change> = vec![
        ("wrong identity", |q| {
            q.binding = JevBinding::gateway().artifact().unwrap()
        }),
        ("stale calls", |q| {
            q.calls.valid_through = "2026-10-21".into()
        }),
        ("future calls", |q| {
            q.calls.recorded_on = "2026-10-23".into()
        }),
        ("missing calls", |q| q.calls.reference.clear()),
        ("no owner decision", |q| q.owner_authorization.clear()),
        ("no report", |q| q.report_reference.clear()),
        ("no journal reference", |q| {
            q.spend_journal_reference.clear()
        }),
        ("no dataset", |q| {
            q.dataset = QualificationDataset::SyntheticProvenance {
                dataset: String::new(),
                limitation: "synthetic".into(),
            }
        }),
        ("no limitation", |q| {
            q.dataset = QualificationDataset::SyntheticProvenance {
                dataset: "set".into(),
                limitation: String::new(),
            }
        }),
        ("stale admission", |q| {
            q.dataset = QualificationDataset::Admitted {
                dataset: "set".into(),
                admission: Fact {
                    valid_through: "2026-10-21".into(),
                    ..fact()
                },
            }
        }),
    ];
    for (name, change) in changes {
        let mut q = accepted_record(&base);
        change(&mut q);
        assert!(
            production(base.clone(), Some(&q), j.journal.clone(), count.clone()).is_err(),
            "{name}"
        );
        assert_eq!(count.load(Ordering::SeqCst), 0, "{name}");
    }
    assert!(production(base, None, j.journal.clone(), count.clone()).is_err());
    assert_eq!(count.load(Ordering::SeqCst), 0);
    assert_loopback_only();
}

#[test]
fn production_refuses_each_ineligible_binding_before_credentials() {
    let base = qualification_binding("https://127.0.0.1:1/v1/systemone");
    let j = production_journal();
    let count = Arc::new(AtomicUsize::new(0));
    type Change = (&'static str, fn(&mut ProductionBinding));
    let changes: Vec<Change> = vec![
        ("gateway", |b| b.decision = JevBinding::gateway()),
        ("gateway base", |b| {
            b.decision.transport = Transport::GatewayTypesafeBase
        }),
        ("no pin", |b| b.decision.version_pin = None),
        ("outer mapping", |b| {
            b.mapping = SYNTHETIC_MECHANICS_MAPPING.into()
        }),
        ("decision mapping", |b| {
            b.decision.mapping_version = rustev_jev::binding::MAPPING_VERSION.into()
        }),
        ("development", |b| b.usage = BindingUse::Development),
        ("batching", |b| {
            b.decision.batching = rustev_jev::binding::Batching::SharedState {
                max_items: 2,
                window_ms: 1,
            }
        }),
        ("no privacy", |b| b.facts.privacy_terms.reference.clear()),
        ("stale privacy", |b| {
            b.facts.privacy_terms.valid_through = "2026-10-21".into()
        }),
        ("stale prices", |b| {
            b.facts.price_source.valid_through = "2026-10-21".into()
        }),
        ("plaintext", |b| {
            b.facts.endpoint = "http://127.0.0.1:1/v1/systemone".into()
        }),
    ];
    for (name, change) in changes {
        let mut b = base.clone();
        change(&mut b);
        let q = accepted_record(&b);
        assert!(
            production(b, Some(&q), j.journal.clone(), count.clone()).is_err(),
            "{name}"
        );
        assert_eq!(count.load(Ordering::SeqCst), 0, "{name}");
    }
    let testing = Journal::new();
    let q = accepted_record(&base);
    assert!(production(base, Some(&q), testing.journal.clone(), count.clone()).is_err());
    assert_eq!(count.load(Ordering::SeqCst), 0);
    assert_loopback_only();
}

#[test]
fn qualification_checks_admission_identity_dates_and_complete_digest() {
    let b = qualification_binding("https://127.0.0.1:1/v1/systemone");
    let q = accepted_record(&b);
    q.check(&b, false, TODAY).unwrap();
    assert!(q.check(&b, true, TODAY).is_err());
    q.check(&b, false, "2026-10-23").unwrap();
    assert!(q.check(&b, false, "2026-10-24").is_err());
    let mut admitted = q.clone();
    admitted.dataset = QualificationDataset::Admitted {
        dataset: "set".into(),
        admission: fact(),
    };
    admitted.check(&b, true, TODAY).unwrap();
    let bytes = serde_json::to_vec(&q).unwrap();
    let roundtrip: Qualification = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(roundtrip, q);
    assert_eq!(roundtrip.digest().unwrap(), q.digest().unwrap());
    for change in [
        |q: &mut Qualification| q.observed_units += 1,
        |q: &mut Qualification| q.estimated_units += 1,
        |q: &mut Qualification| q.unresolved_liability_units += 1,
        |q: &mut Qualification| q.owner_authorization.push('2'),
        |q: &mut Qualification| q.report_reference.push('2'),
        |q: &mut Qualification| q.spend_journal_reference.push('2'),
    ] {
        let mut changed = q.clone();
        change(&mut changed);
        assert_ne!(q.digest().unwrap(), changed.digest().unwrap());
    }
}

#[tokio::test]
async fn production_records_acceptance_digest_without_retaining_bytes() {
    let dead = dead_url().await;
    let endpoint = format!("{}/v1/systemone", dead.replacen("http://", "https://", 1));
    let b = qualification_binding(&endpoint);
    let q = accepted_record(&b);
    let j = production_journal();
    let count = Arc::new(AtomicUsize::new(0));
    let (backend, sink) =
        production(b.clone(), Some(&q), j.journal.clone(), count.clone()).unwrap();
    assert_eq!(count.load(Ordering::SeqCst), 0);
    assert_eq!(backend.artifact(), &b.artifact().unwrap());
    assert_eq!(
        backend.journal().unwrap().summary().cap,
        rustev_jev::spend::PRODUCTION_CAP_UNITS
    );
    let report = call(
        &backend,
        "production/1",
        &boolean_projection(),
        5000,
        &CancelSignal::new(),
    )
    .await;
    assert!(report.result.is_err());
    let records = sink.until_records(1).await;
    assert_eq!(records[0].binding, b.artifact().unwrap());
    assert_eq!(
        records[0].protocol,
        rustev_jev::binding::DIRECT_MAPPING_VERSION
    );
    assert_eq!(
        records[0].privacy_requested["qualification"],
        q.digest().unwrap()
    );
    assert_eq!(records[0].privacy_requested["zero_retention"], "true");
    assert!(sink.retained().is_empty());
    assert!(!serde_json::to_string(&records).unwrap().contains(KEY));
    assert_eq!(count.load(Ordering::SeqCst), 1);
    assert_loopback_only();
}

#[test]
fn production_plan_checks_every_primary_and_fallback_qualification() {
    use rustev_contract::Identified;
    use rustev_contract::descriptor::OutputKind;
    use rustev_contract::plan::{
        DeclaredExecution, FallbackBinding, PlanExecution, PlanStepDetail,
    };
    let primary = qualification_binding("https://127.0.0.1:1/v1/systemone");
    let mut fallback = primary.clone();
    fallback.decision.version_pin = Some("jev-other".into());
    let mut plan = support_compiled(None).plan;
    for step in &mut plan.steps {
        if let PlanStepDetail::Semantic(b) = &mut step.detail {
            b.artifact = primary.artifact().unwrap();
        }
    }
    let policy = execution(rustev_contract::execution::CostPolicy::Unlimited, vec![]);
    plan.execution = PlanExecution::Declared(Box::new(DeclaredExecution {
        id: policy.id().unwrap(),
        policy,
        fallbacks: vec![FallbackBinding {
            step: "topic".into(),
            target: 1,
            backend_id: "fallback".into(),
            artifact: fallback.artifact().unwrap(),
            descriptor: descriptors()[0].id().unwrap(),
            output: OutputKind::Distribution,
        }],
        decision_cache: None,
    }));
    let records = [accepted_record(&primary), accepted_record(&fallback)];
    let bindings = [primary, fallback];
    check_production_plan(&plan, &bindings, &records, TODAY, 5000).unwrap();
    for missing in 0..2 {
        assert!(
            check_production_plan(
                &plan,
                &bindings,
                &records[missing..missing + 1],
                TODAY,
                5000
            )
            .is_err()
        );
        let mut stale = records.clone();
        stale[missing].calls.valid_through = "2026-10-21".into();
        assert!(check_production_plan(&plan, &bindings, &stale, TODAY, 5000).is_err());
    }
    assert!(check_production_plan(&plan, &bindings, &[], TODAY, 5000).is_err());
    let duplicates = [records[0].clone(), records[0].clone(), records[1].clone()];
    assert!(check_production_plan(&plan, &bindings, &duplicates, TODAY, 5000).is_err());
}

#[test]
fn production_construction_checks_acceptance_without_reading_credentials() {
    let b = qualification_binding("https://127.0.0.1:1/v1/systemone");
    let q = accepted_record(&b);
    let j = production_journal();
    let count = Arc::new(AtomicUsize::new(0));
    let (backend, sink) =
        production(b.clone(), Some(&q), j.journal.clone(), count.clone()).unwrap();
    assert_eq!(backend.artifact(), &b.artifact().unwrap());
    assert_eq!(backend.journal().unwrap().budget(), BudgetKind::Production);
    assert_eq!(
        backend.journal().unwrap().summary().cap,
        rustev_jev::spend::PRODUCTION_CAP_UNITS
    );
    assert_eq!(count.load(Ordering::SeqCst), 0);
    assert!(sink.records().is_empty());
    assert!(sink.retained().is_empty());
    assert_loopback_only();
}

/// A production binding with spec 009's shared-state batching on.
fn batched_binding(endpoint: &str) -> ProductionBinding {
    let mut b = qualification_binding(endpoint);
    b.decision.batching = Batching::SharedState {
        max_items: 3,
        window_ms: 2000,
    };
    b
}

/// A report for `b` with batching on and off, at `b`'s configuration, that
/// derives `qualified` when `agree` and `not_qualified` otherwise.
fn batch_report(b: &ProductionBinding, agree: bool) -> BatchQualification {
    let mut off = b.clone();
    off.decision.batching = Batching::Off;
    let label = |l: &str| Answer::Output(RawOutput::Label(l.into()));
    BatchQualification::new(
        "rustev-jev",
        Bindings {
            batched: b.artifact().unwrap(),
            unbatched: off.artifact().unwrap(),
        },
        BatchingConfig {
            max_items: 3,
            window_ms: 2000,
        },
        AgreementBound {
            criterion: Agreement::Exact,
            min_agreeing: Ratio {
                numerator: 1,
                denominator: 1,
            },
        },
        1,
        Stage1Case::ALL
            .iter()
            .map(|c| Stage1Result::passed(*c))
            .collect(),
        Some(Stage2 {
            pairs: vec![PairedAnswer {
                case: "synthetic-1".into(),
                batched: label(if agree { "yes" } else { "no" }),
                unbatched: label("yes"),
            }],
            spend: Spend {
                observed_units: 0,
                estimated_units: 0,
                unknown_settlements: 0,
            },
        }),
    )
    .unwrap()
}

#[test]
fn production_batching_requires_a_cited_qualified_report_before_credentials() {
    let base = batched_binding("https://127.0.0.1:1/v1/systemone");
    let q = accepted_record(&base);
    let j = production_journal();
    let count = Arc::new(AtomicUsize::new(0));
    let qualified = batch_report(&base, true);
    assert_eq!(qualified.verdict, Verdict::Qualified);
    let mut unknown = qualified.clone();
    unknown.stage2 = None;
    unknown.verdict = Verdict::Unknown;
    let mut forged = batch_report(&base, false);
    assert_eq!(forged.verdict, Verdict::NotQualified);
    forged.verdict = Verdict::Qualified;
    let mut other = base.clone();
    other.decision.version_pin = Some("jev-1.14.0".into());
    let other_binding = batch_report(&other, true);
    let mut swapped = qualified.clone();
    swapped.bindings.unbatched = swapped.bindings.batched.clone();
    let mut items = qualified.clone();
    items.batching.max_items = 2;
    let mut window = qualified.clone();
    window.batching.window_ms = 1;
    let not_qualified = batch_report(&base, false);
    let cases: Vec<(&str, Option<&BatchQualification>, &str)> = vec![
        ("no report", None, "no batch qualification report is cited"),
        ("unknown", Some(&unknown), "verdict is not qualified"),
        (
            "not qualified",
            Some(&not_qualified),
            "verdict is not qualified",
        ),
        ("forged verdict", Some(&forged), "does not check"),
        ("another binding", Some(&other_binding), "another binding"),
        (
            "another unbatched identity",
            Some(&swapped),
            "another binding",
        ),
        (
            "another item cap",
            Some(&items),
            "another batching configuration",
        ),
        (
            "another window",
            Some(&window),
            "another batching configuration",
        ),
    ];
    for (name, report, detail) in cases {
        let error = batched_production(
            base.clone(),
            Some(&q),
            report,
            j.journal.clone(),
            count.clone(),
        )
        .err()
        .unwrap_or_else(|| panic!("{name}"))
        .to_string();
        assert!(error.contains("batch_unqualified"), "{name}: {error}");
        assert!(error.contains(detail), "{name}: {error}");
        assert_eq!(count.load(Ordering::SeqCst), 0, "{name}");
    }
    // A cited report never stands in for the acceptance record (spec 022).
    assert!(
        batched_production(
            base,
            None,
            Some(&qualified),
            j.journal.clone(),
            count.clone()
        )
        .is_err()
    );
    assert_eq!(count.load(Ordering::SeqCst), 0);
    assert_loopback_only();
}

#[tokio::test]
async fn production_batching_records_the_cited_report_digest() {
    let dead = dead_url().await;
    let endpoint = format!("{}/v1/systemone", dead.replacen("http://", "https://", 1));
    let b = batched_binding(&endpoint);
    let q = accepted_record(&b);
    let report = batch_report(&b, true);
    let j = production_journal();
    let count = Arc::new(AtomicUsize::new(0));
    let (backend, sink) = batched_production(
        b.clone(),
        Some(&q),
        Some(&report),
        j.journal.clone(),
        count.clone(),
    )
    .unwrap();
    assert_eq!(count.load(Ordering::SeqCst), 0);
    assert_eq!(backend.binding().batch(), Some((3, 2000)));
    let answer = call(
        &backend,
        "production/1",
        &boolean_projection(),
        5000,
        &CancelSignal::new(),
    )
    .await;
    assert!(answer.result.is_err());
    let records = sink.until_records(1).await;
    assert_eq!(records[0].binding, b.artifact().unwrap());
    assert_eq!(
        records[0].privacy_requested["batch_qualification"],
        report.record_digest().unwrap().as_str()
    );
    assert_eq!(
        records[0].privacy_requested["qualification"],
        q.digest().unwrap()
    );
    assert_loopback_only();
}

#[tokio::test]
async fn production_without_batching_ignores_a_report_and_records_none() {
    let dead = dead_url().await;
    let endpoint = format!("{}/v1/systemone", dead.replacen("http://", "https://", 1));
    let b = qualification_binding(&endpoint);
    let q = accepted_record(&b);
    let report = batch_report(&batched_binding(&endpoint), true);
    assert_eq!(check_batch_qualification(&b, Some(&report)), Ok(None));
    let j = production_journal();
    let (backend, sink) = batched_production(
        b,
        Some(&q),
        Some(&report),
        j.journal.clone(),
        Arc::new(AtomicUsize::new(0)),
    )
    .unwrap();
    let _ = call(
        &backend,
        "production/1",
        &boolean_projection(),
        5000,
        &CancelSignal::new(),
    )
    .await;
    let records = sink.until_records(1).await;
    assert!(
        !records[0]
            .privacy_requested
            .contains_key("batch_qualification")
    );
    assert_loopback_only();
}

#[tokio::test]
async fn the_key_a_callback_supplies_is_in_no_evidence() {
    let g = gateway(|_| {
        Canned::Reply(
            401,
            vec![],
            serde_json::to_vec(
                &serde_json::json!({"error": {"type": KEY, "message": format!("no {KEY}")}}),
            )
            .unwrap(),
        )
    })
    .await;
    let j = Journal::new();
    let (backend, sink) = mechanics(binding(), &g.url(), &j, Arc::new(AtomicUsize::new(0)));
    let r = call(
        &backend,
        "d/s//1",
        &boolean_projection(),
        5_000,
        &CancelSignal::new(),
    )
    .await;
    assert_eq!(g.hits(), 1);
    let record = serde_json::to_string(&sink.until_records(1).await[0]).unwrap();
    let journal = std::fs::read_to_string(&j.path).unwrap();
    let found = [
        ("detail", format!("{:?}", r.result).contains(KEY)),
        ("record", record.contains(KEY)),
        ("journal", journal.contains(KEY)),
    ];
    assert!(found.iter().all(|(_, f)| !f), "{found:?}");
    assert!(record.contains("no <redacted>"), "{record}");
}

/// Spec 022, 3.4: the TLS facts a binding may record are the ones the client
/// applies. The client offers TLS 1.2 and TLS 1.3, so its minimum is 1.2.
#[tokio::test]
async fn the_recorded_tls_minimum_is_the_lowest_version_the_client_offers() {
    use tokio::io::AsyncReadExt;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let hello = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut head = [0u8; 5];
        stream.read_exact(&mut head).await.unwrap();
        let mut body = vec![0u8; usize::from(u16::from_be_bytes([head[3], head[4]]))];
        stream.read_exact(&mut body).await.unwrap();
        body
    });
    let b = qualification_binding(&format!("https://127.0.0.1:{port}/v1/systemone"));
    assert_eq!(b.facts.tls_minimum, "TLS1.2");
    let j = Journal::new();
    let (backend, _) = qualification(b, j.journal.clone(), Arc::default()).unwrap();
    let _ = call(
        &backend,
        "q/1",
        &boolean_projection(),
        5_000,
        &CancelSignal::new(),
    )
    .await;
    assert_eq!(
        offered_versions(&hello.await.unwrap()),
        [0x0303, 0x0304],
        "TLS 1.2 and TLS 1.3"
    );
}

/// The supported_versions list of a ClientHello, sorted (RFC 8446, 4.1.2 and
/// 4.2.1).
fn offered_versions(hello: &[u8]) -> Vec<u16> {
    let short = |at: usize| u16::from_be_bytes([hello[at], hello[at + 1]]);
    // Handshake header, legacy version, random.
    let mut at = 4 + 2 + 32;
    at += 1 + usize::from(hello[at]);
    at += 2 + usize::from(short(at));
    at += 1 + usize::from(hello[at]);
    at += 2;
    while at < hello.len() {
        let (kind, size) = (short(at), usize::from(short(at + 2)));
        at += 4;
        if kind == 43 {
            let mut versions: Vec<u16> = (at + 1..at + size).step_by(2).map(short).collect();
            versions.sort_unstable();
            return versions;
        }
        at += size;
    }
    panic!("the client offered no supported_versions")
}
