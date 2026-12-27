//! The unit tests of `src/invalidations.rs`, which include the runtime's
//! fixtures. They sit here because no source file under `src/` links a path
//! outside this crate (spec 059, I-2). SYNTHETIC only.

#[path = "../../../../crates/rustev-runtime/tests/common/mod.rs"]
mod runtime_fixtures;

use super::*;
use runtime_fixtures as f;
use rustev_contract::{Identified, serve::ServeConfig};
use rustev_core::seams::{AcquisitionSource, ContextSource, DecisionBackend};
use std::{collections::BTreeMap, sync::Arc};

struct Unused;
impl ContextSource for Unused {
    fn fetch<'a>(
        &'a self,
        _: &'a [String],
        _: &'a rustev_core::seams::CallContext,
    ) -> rustev_core::seams::BoxFuture<'a, Result<rustev_contract::snapshot::Snapshot, String>>
    {
        Box::pin(async { Err("unused".into()) })
    }
}

/// A service with the source `support`, described with `terms`, and a
/// registered plan that reads its field and caches backend results.
fn service(terms: &InvalidationSupport) -> (Arc<Service>, String, Arc<f::Scripted>) {
    let descriptor = f::linear_head();
    let backend = f::answering(descriptor.clone());
    let mut config: serde_json::Value =
        serde_json::from_slice(include_bytes!("../fixtures/config.json")).unwrap();
    config["context_sources"] = serde_json::json!({ "support": {
        "address": "https://localhost:9443", "credentials_file": "none",
        "max_in_flight": 1, "queue_capacity": 1, "readiness_affecting": true
    }});
    config["backend_bindings"] = serde_json::json!({ "head": {
        "expected_descriptor_id": descriptor.id().unwrap(),
        "backend": {"compiled": {"feature": "synthetic"}}
    }});
    let service = Service::new(
        ServeConfig::parse(&serde_json::to_vec(&config).unwrap()).unwrap(),
        crate::Host {
            backends: BTreeMap::from([(
                "head".into(),
                Arc::new(f::Handle(backend.clone())) as Arc<dyn DecisionBackend>,
            )]),
            contexts: BTreeMap::from([(
                "support".into(),
                Arc::new(Unused) as Arc<dyn ContextSource>,
            )]),
            acquisitions: BTreeMap::<String, (Arc<dyn AcquisitionSource>, usize)>::new(),
            sink: Arc::new(f::SinkHandle(f::ScriptedSink::new(f::SinkAnswer::Ack))),
            replay_scopes: BTreeMap::new(),
        },
    )
    .unwrap();
    service
        .describe_context_invalidation("support", vec!["ticket.message".into()], terms)
        .unwrap();
    let policy = rustev_contract::execution::ExecutionPolicy {
        optimization: serde_json::from_value(serde_json::json!({
            "key_schema_version": 1, "cache_namespace_version": 1,
            "admission": "refuse", "expiry": "injected_runtime_time",
            "memory_cache": {"max_bytes": 1_000_000, "max_entries": 64,
                "max_entry_bytes": 65_536, "max_scope_bytes": 1_000_000,
                "ttl_ms": 60_000, "eviction": "fifo"}
        }))
        .unwrap(),
        ..f::execution(
            rustev_contract::execution::CostPolicy::Hard { max_units: 100 },
            vec![],
        )
    };
    let definition = f::support_routing();
    let id = rustev_core::compile_with(
        &definition,
        std::slice::from_ref(&descriptor),
        &f::cal(),
        &policy,
    )
    .unwrap()
    .id
    .as_str()
    .to_owned();
    let request = serde_json::json!({"schema":"rustev.serve-register/1","bundle":{
        "schema":"rustev.plan-bundle/1","definition":definition,
        "execution_policy":{"some":policy},"calibrations":f::cal(),
        "bindings":{descriptor.backend_id:"head"},
        "compile_report":{"command":"plan compile","status":"compiled","plan_id":id,"out":"plan.json"}
    },"signature":"none"});
    let reply = service.register(&id, &serde_json::to_vec(&request).unwrap());
    assert_eq!(
        reply.status,
        200,
        "{}",
        String::from_utf8_lossy(&reply.body)
    );
    (service, id, backend)
}
async fn dispatches(s: &Arc<Service>, plan: &str, backend: &f::Scripted, id: &str) -> usize {
    let before = backend.dispatched().len();
    let r = f::request(id);
    let body = serde_json::json!({"schema":"rustev.serve-decide/1","decision_id":id,
        "evaluation_time":r.evaluation_time,"snapshot":r.snapshot});
    let reply = s
        .decide(
            plan,
            b"a".to_vec(),
            &serde_json::to_vec(&body).unwrap(),
            None,
        )
        .await;
    assert_eq!(
        reply.status,
        200,
        "{}",
        String::from_utf8_lossy(&reply.body)
    );
    backend.dispatched().len() - before
}
fn item(sequence: u64) -> Item {
    Item {
        sequence,
        erasure: false,
        fields: vec!["other".into()],
        principal: None,
    }
}
fn health(s: &Service) -> (Option<u64>, bool, u64) {
    let sources = lock(&s.invalidation);
    let source = &sources["support"];
    (source.last, source.degraded, source.gaps)
}
const POLL: InvalidationSupport = InvalidationSupport::Poll {
    interval_ms: 1_000,
    max_lag_ms: 5_000,
};

/// Spec 042, 3.10.6: after a gap a polled source stays degraded until a
/// fresh baseline poll; a pushed one until a contiguous batch.
#[tokio::test]
async fn a_polled_gap_needs_a_fresh_baseline_and_a_pushed_one_a_contiguous_batch() {
    // Items 3 and 4 never arrived; item 7 is announced but not sent; item
    // 4 is missing inside the batch.
    for (items, current) in [(vec![5], 5), (vec![3], 7), (vec![3, 5], 5)] {
        let (s, _, _) = service(&POLL);
        assert_eq!(health(&s), (None, true, 0));
        s.invalidation_baseline("support", 2);
        assert_eq!(health(&s), (Some(2), false, 0));
        s.apply_invalidations(
            "support",
            items.into_iter().map(item).collect(),
            Some(current),
        );
        // No sequence: the next poll is a baseline poll.
        assert_eq!(health(&s), (None, true, 1));
        assert_eq!(s.invalidation_sequence("support"), None);
        s.invalidation_baseline("support", 9);
        assert_eq!(health(&s), (Some(9), false, 1));
        s.apply_invalidations("support", vec![item(10), item(11)], Some(11));
        assert_eq!(health(&s), (Some(11), false, 1));
    }
    let (s, _, _) = service(&InvalidationSupport::Push);
    for (items, expected) in [
        (vec![2], (Some(2), false, 0)),
        (vec![3, 5], (Some(5), true, 1)),
        (vec![8], (Some(8), true, 2)),
        (vec![9, 10], (Some(10), false, 2)),
    ] {
        s.apply_invalidations("support", items.into_iter().map(item).collect(), None);
        assert_eq!(health(&s), expected);
    }
}

/// A value cached between a lost sequence and the fresh baseline may
/// miss an item of that time, so the baseline drops it.
#[tokio::test]
async fn a_fresh_baseline_drops_what_was_cached_since_the_loss() {
    let (s, plan, backend) = service(&POLL);
    s.invalidation_baseline("support", 2);
    assert!(dispatches(&s, &plan, &backend, "d-1").await > 0);
    assert_eq!(dispatches(&s, &plan, &backend, "d-2").await, 0);
    s.invalidation_lost("support", 1_000, true);
    assert!(dispatches(&s, &plan, &backend, "d-3").await > 0);
    assert_eq!(dispatches(&s, &plan, &backend, "d-4").await, 0);
    s.invalidation_baseline("support", 6);
    assert!(dispatches(&s, &plan, &backend, "d-5").await > 0);
    // A contiguous item naming no field of the plan keeps its entries.
    s.apply_invalidations("support", vec![item(7)], Some(7));
    assert_eq!(dispatches(&s, &plan, &backend, "d-6").await, 0);
}

#[test]
fn a_decreasing_batch_does_not_parse() {
    let body = br#"{"schema":"rustev.serve-invalidations/1","source_id":"s","items":[
        {"schema":"rustev.remote-context-invalidation/1","source_id":"s","sequence":2,"kind":"correction","fields":["f"],"scope":"all_scopes"},
        {"schema":"rustev.remote-context-invalidation/1","source_id":"s","sequence":1,"kind":"correction","fields":["f"],"scope":"all_scopes"}]}"#;
    assert!(ServeInvalidations::parse(body).is_err());
}
