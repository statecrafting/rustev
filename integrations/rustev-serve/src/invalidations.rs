//! Pushed context invalidations (spec 042, 3.10.6): `POST
//! /v1/context/invalidations` takes `rustev.serve-invalidations/1` and
//! answers `rustev.serve-invalidations-ack/1` with the highest sequence
//! number applied.
//!
//! Each item is applied before it is acknowledged, as spec 017
//! invalidation: `invalidate_scope` for a named principal, `invalidate_plan`
//! for `all_scopes`, for every registered plan reading a named field. The
//! three kinds are applied alike. A batch that is not contiguous with the
//! last applied item (and the first batch after startup, which has nothing
//! to be contiguous with) invalidates every plan reading any of the
//! source's fields first; a gap, also one inside a batch, marks the source
//! `invalidation_degraded` and is counted, and the next contiguous batch
//! clears it. Items at or
//! below the last applied sequence were applied already and are skipped. An
//! erasure applied while a response for its scope is retained is counted.
//!
//! A `poll` source is polled by [`crate::contexts`]: the first poll sets the
//! baseline; a poll failure, or lag beyond `max_lag_ms`, invalidates every
//! plan reading the source, marks it degraded and needs a fresh baseline.
use crate::{
    Reply, Service,
    health::ComponentKind,
    service::{lock, scope_key},
};
use rustev_contract::{
    Document,
    remote_context::InvalidationSupport,
    serve::{
        InvalidationItem, InvalidationKind, InvalidationScope, InvalidationsAckSchema, RefusalCode,
        ServeInvalidations, ServeInvalidationsAck,
    },
};
use std::sync::atomic::Ordering;

/// What the service knows about one configured source's invalidation.
#[derive(Debug, Clone)]
pub struct Source {
    fields: Vec<String>,
    push: bool,
    last: Option<u64>,
    degraded: bool,
    gaps: u64,
    lag_ms: u64,
}

/// One item, whichever way it arrived.
pub(crate) struct Item {
    pub sequence: u64,
    pub erasure: bool,
    pub fields: Vec<String>,
    /// The principal handle, or `None` for every scope.
    pub principal: Option<Vec<u8>>,
}

impl Service {
    /// Record a described source's fields and invalidation terms; the
    /// remote context client calls this after describe. Unknown names are
    /// refused. A `poll` source is `invalidation_degraded` until its
    /// baseline poll succeeds.
    pub fn describe_context_invalidation(
        &self,
        name: &str,
        fields: Vec<String>,
        invalidation: &InvalidationSupport,
    ) -> Result<(), &'static str> {
        if !self
            .config
            .context_sources
            .keys()
            .any(|k| k.as_str() == name)
        {
            return Err("unknown configured context source");
        }
        let source = Source {
            fields,
            push: matches!(invalidation, InvalidationSupport::Push),
            last: None,
            degraded: matches!(invalidation, InvalidationSupport::Poll { .. }),
            gaps: 0,
            lag_ms: 0,
        };
        let health = (source.degraded, 0, 0);
        lock(&self.invalidation).insert(name.into(), source);
        self.report_invalidation(name, health);
        Ok(())
    }

    /// The handler of `POST /v1/context/invalidations` (admin group).
    pub fn invalidations(&self, bytes: &[u8]) -> Reply {
        let Ok(batch) = ServeInvalidations::parse(bytes) else {
            return self.refuse(RefusalCode::InvalidDocument);
        };
        let name = batch.source_id.as_str();
        match lock(&self.invalidation).get(name) {
            None => return self.refuse(RefusalCode::ContextUnavailable),
            Some(s) if !s.push => return self.refuse(RefusalCode::InvalidRequest),
            Some(_) => {}
        }
        let items = batch
            .items
            .as_slice()
            .iter()
            .map(|i: &InvalidationItem| Item {
                sequence: i.sequence,
                erasure: i.kind == InvalidationKind::Erasure,
                fields: i
                    .fields
                    .as_slice()
                    .iter()
                    .map(|f| f.as_str().into())
                    .collect(),
                principal: match &i.scope {
                    InvalidationScope::AllScopes => None,
                    InvalidationScope::Principal(p) => Some(p.as_slice().to_vec()),
                },
            })
            .collect();
        let highest = self.apply_invalidations(name, items, None);
        Reply::document(
            200,
            &ServeInvalidationsAck {
                schema: InvalidationsAckSchema::V1,
                highest_sequence: highest,
            },
        )
    }

    /// Apply items in sequence order and return the highest sequence
    /// applied. `current`, from a poll answer, is the source's sequence
    /// after these items: beyond the last item it means items were dropped.
    pub(crate) fn apply_invalidations(
        &self,
        name: &str,
        items: Vec<Item>,
        current: Option<u64>,
    ) -> u64 {
        let mut sources = lock(&self.invalidation);
        let Some(source) = sources.get_mut(name) else {
            return 0;
        };
        let items: Vec<Item> = items
            .into_iter()
            .filter(|i| source.last.is_none_or(|l| i.sequence > l))
            .collect();
        let expected_last = items.last().map(|i| i.sequence).or(source.last);
        let dropped = current.is_some_and(|c| expected_last.is_some_and(|l| c > l));
        if let Some(first) = items.first() {
            let contiguous = source.last.is_some_and(|l| first.sequence == l + 1)
                && items.windows(2).all(|w| w[1].sequence == w[0].sequence + 1);
            if !contiguous {
                // Nothing to be contiguous with, or a gap: every cached value
                // from this source may be stale.
                self.invalidate_fields(&source.fields, None);
                if source.last.is_some() {
                    source.gaps += 1;
                    source.degraded = true;
                }
            } else if !dropped {
                source.degraded = false;
            }
            for item in &items {
                self.invalidate_fields(&item.fields, item.principal.as_deref());
                if item.erasure && self.retains(item.principal.as_deref()) {
                    self.erasures_while_retained.fetch_add(1, Ordering::Relaxed);
                }
                source.last = Some(item.sequence);
            }
        }
        if dropped {
            self.invalidate_fields(&source.fields, None);
            source.gaps += 1;
            source.degraded = true;
            source.last = current;
        }
        let highest = source.last.unwrap_or(0);
        if source.degraded && !source.push {
            // Only a fresh baseline poll clears a polled source (3.10.6).
            source.last = None;
        }
        let health = (source.degraded, source.gaps, source.lag_ms);
        drop(sources);
        self.report_invalidation(name, health);
        highest
    }

    /// The last applied sequence of a polled source, `None` before its
    /// baseline.
    pub(crate) fn invalidation_sequence(&self, name: &str) -> Option<u64> {
        lock(&self.invalidation).get(name).and_then(|s| s.last)
    }

    /// A baseline poll succeeded: drop what was cached before it, which may
    /// miss an item no answer carried, so the source is current at
    /// `sequence`. Never a gap.
    pub(crate) fn invalidation_baseline(&self, name: &str, sequence: u64) {
        let mut sources = lock(&self.invalidation);
        let Some(source) = sources.get_mut(name) else {
            return;
        };
        self.invalidate_fields(&source.fields, None);
        source.last = Some(sequence);
        source.degraded = false;
        let health = (source.degraded, source.gaps, source.lag_ms);
        drop(sources);
        self.report_invalidation(name, health);
    }

    /// A poll failed or lag passed `max_lag_ms`: invalidate everything from
    /// the source, mark it degraded and require a fresh baseline.
    pub(crate) fn invalidation_lost(&self, name: &str, lag_ms: u64, count: bool) {
        let mut sources = lock(&self.invalidation);
        let Some(source) = sources.get_mut(name) else {
            return;
        };
        self.invalidate_fields(&source.fields, None);
        if count {
            source.gaps += 1;
        }
        source.degraded = true;
        source.last = None;
        source.lag_ms = lag_ms;
        let health = (source.degraded, source.gaps, source.lag_ms);
        drop(sources);
        self.report_invalidation(name, health);
    }

    /// Record the time since the last successful poll.
    pub(crate) fn invalidation_lag(&self, name: &str, lag_ms: u64) {
        let mut sources = lock(&self.invalidation);
        let Some(source) = sources.get_mut(name) else {
            return;
        };
        source.lag_ms = lag_ms;
        let health = (source.degraded, source.gaps, source.lag_ms);
        drop(sources);
        self.report_invalidation(name, health);
    }

    fn report_invalidation(&self, name: &str, (degraded, gaps, lag): (bool, u64, u64)) {
        if let Ok(handle) = rustev_contract::scope::Handle::new(name) {
            let _ = self.update_component_health(ComponentKind::Context, &handle, |h| {
                h.invalidation_degraded = degraded;
                h.invalidation_gaps = gaps;
                h.invalidation_lag_ms = lag;
            });
        }
    }

    /// Invalidate, for every registered plan reading one of `fields`, the
    /// named scope or (with `None`) the plan's whole namespace.
    fn invalidate_fields(&self, fields: &[String], principal: Option<&[u8]>) {
        let plans: Vec<_> = lock(&self.state)
            .plans
            .values()
            .filter(|r| {
                r.plan
                    .compiled()
                    .plan
                    .definition
                    .inputs
                    .iter()
                    .any(|i| fields.contains(&i.name))
            })
            .cloned()
            .collect();
        for registration in plans {
            match principal {
                Some(p) => {
                    self.runtime.invalidate_scope(&registration.plan, p);
                }
                None => {
                    self.runtime.invalidate_plan(&registration.plan);
                }
            }
        }
    }

    /// Whether a response is retained for the scope (any scope for `None`).
    fn retains(&self, principal: Option<&[u8]>) -> bool {
        let scope = principal.map(|p| scope_key(p, "").0);
        self.retained_scopes()
            .any(|digest| scope.as_ref().is_none_or(|s| *s == digest))
    }
}

#[cfg(test)]
#[path = "../../../crates/rustev-runtime/tests/common/mod.rs"]
mod runtime_fixtures;

#[cfg(test)]
mod tests {
    // The handler is exercised through the HTTP surface in
    // tests/handlers.rs; this checks the parse-level refusal only.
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
            serde_json::from_slice(include_bytes!("../tests/fixtures/config.json")).unwrap();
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
}
