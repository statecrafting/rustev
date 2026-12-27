//! Rustev's Node-API binding (spec 027, 3.3 to 3.9). The native layer is
//! deliberately small: an [`Engine`] owning one Tokio runtime, plans,
//! decisions, the pure commands through `rustev-surface`, and host seams
//! called through threadsafe functions so Rust never waits synchronously on
//! JavaScript. The package's JavaScript layer (`index.js`) gives it the
//! TypeScript API of 3.3: typed errors, `AbortSignal`, seam objects.
//!
//! Every failure crosses as a JavaScript `Error` whose message is a JSON
//! object `{ "class", "code", "detail" }`, which the JavaScript layer turns
//! into the exported `RustevError` subclass (3.4.1). No panic crosses: every
//! export runs inside `catch_unwind` and a panic becomes `InternalError`.

mod callback;
mod capture;
mod errors;
mod live;
mod live_fs;
mod live_run;
pub mod local_embed;
mod profile;
mod seams;
mod source;
mod store;
mod telemetry;

use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use napi::bindgen_prelude::*;
use napi_derive::napi;
use rustev_contract::Document;
use rustev_contract::calibration::CalibrationArtifact;
use rustev_contract::definition::Definition;
use rustev_contract::descriptor::BackendDescriptor;
use rustev_contract::snapshot::Snapshot;
use rustev_contract::time::Timestamp;
use rustev_core::seams::{BoxFuture, CancelSignal, DecisionBackend, EvidenceSink};
use rustev_eval::scores::{ScoreEntry, ScoreOutcome, ScoreViews, Scores, reserved};
use rustev_runtime::{
    Clock, Completion, DecideError, DecisionRequest, Delivery, ManualClock, PreparedPlan,
    Rejection, Runtime, RuntimeConfig, SinkPolicy, TokioClock,
};

use crate::errors::{fail, guard};

/// The family version this addon was built from.
#[napi]
pub fn version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

/// The runtime bounds of spec 003 and the binding's worker sizing (3.3.5).
#[napi(object)]
pub struct EngineConfig {
    pub max_in_flight: u32,
    pub max_queued: u32,
    pub max_parallel_requests: u32,
    /// The sink policy: `fail_decision` with `sinkTimeoutMs`.
    pub sink_timeout_ms: u32,
    /// Tokio worker threads, 1 to 64.
    pub worker_threads: u32,
    /// Tokio blocking threads, 1 to 512.
    pub blocking_threads: u32,
    /// `"system"` or `"manual"` (3.3.4).
    pub clock: String,
}

/// A rules program to register as a backend (spec 005), as bytes.
#[napi(object)]
pub struct RulesRegistration {
    pub program: Uint8Array,
    pub max_concurrency: u32,
}

fn range(field: &str, v: u32, lo: u32, hi: u32) -> Result<usize> {
    if v < lo || v > hi {
        return Err(fail(
            "ConfigRefused",
            "out_of_range",
            serde_json::json!({ "field": field, "min": lo, "max": hi, "value": v }),
        ));
    }
    Ok(v as usize)
}

struct EngineInner {
    rt: tokio::runtime::Runtime,
    runtime: Arc<Runtime>,
    manual: Option<ManualClock>,
    /// Set by `shutdown` and by a panic in a call (3.4.3): new calls are
    /// refused and the counted ones run on.
    stopped: errors::Stopped,
    in_flight: AtomicU64,
    /// Compiles and commands running on the blocking pool; shutdown waits
    /// for them as for decisions.
    blocking: AtomicU64,
    seams: Vec<Arc<seams::SeamStats>>,
    /// The scorer seams' statistics (spec 041, 3.9), held weakly: a scorer
    /// the host drops leaves the gauges with it.
    scorers: std::sync::Mutex<Vec<std::sync::Weak<seams::SeamStats>>>,
    /// The engine's clock, which bounds scorer calls.
    clock: Arc<dyn Clock>,
    traces: seams::Traces,
    context: Option<Arc<seams::HostContext>>,
    telemetry: Option<Arc<rustev_otel::OtelSink>>,
    telemetry_metrics: bool,
}

/// One engine: its runtime, its registered backends and its sink.
#[napi]
pub struct Engine {
    inner: Arc<EngineInner>,
}

#[napi]
impl Engine {
    /// `Engine.create` (3.3): every refusal happens before any thread starts.
    #[napi(factory)]
    // Positional, as the JavaScript layer passes them; each later seam is a
    // trailing optional argument (063 3.5, 3.6).
    #[allow(clippy::too_many_arguments)]
    pub fn create(
        config: EngineConfig,
        sink: seams::SinkSeam,
        rules: Vec<RulesRegistration>,
        backends: Vec<seams::BackendSeam>,
        context_source: Option<seams::ContextSeam>,
        telemetry: Option<telemetry::Options>,
        // Last and optional, so a native caller that predates spec 011's
        // local backends keeps its argument positions (049 3.4.2's test).
        local_embed: Option<&local_embed::LocalEmbedSet>,
        // 063 3.5: last and optional, as `local_embed`.
        acquisition_sources: Option<Vec<source::SourceSeam>>,
        // 063 3.6: last and optional, as `acquisition_sources`.
        store: Option<store::StoreSeam>,
    ) -> Result<Engine> {
        guard(|| {
            let workers = range("workerThreads", config.worker_threads, 1, 64)?;
            let blocking = range("blockingThreads", config.blocking_threads, 1, 512)?;
            let telemetry = telemetry
                .map(|t| telemetry::Prepared::parse(t, config.sink_timeout_ms))
                .transpose()?;
            let traces: seams::Traces = Default::default();
            let sink = seams::HostSink::new(sink, config.sink_timeout_ms, traces.clone())?;
            let mut stats = vec![sink.stats.clone()];
            let host_backends = backends
                .into_iter()
                .map(|b| seams::HostBackend::new(b, traces.clone()))
                .collect::<Result<Vec<_>>>()?;
            let context = context_source.map(seams::HostContext::new).transpose()?;
            // 063 3.5.1: every source parsed and bounded before any thread.
            let mut host_sources: Vec<(Arc<dyn rustev_core::seams::AcquisitionSource>, usize)> =
                vec![];
            for s in acquisition_sources.unwrap_or_default() {
                let s = source::HostSource::new(s, traces.clone())?;
                stats.push(s.stats.clone());
                let max = s.max_concurrency;
                host_sources.push((Arc::new(s), max));
            }
            if let Some(c) = &context {
                stats.push(c.stats.clone());
            }
            let (clock, manual): (Arc<dyn Clock>, Option<ManualClock>) = match config.clock.as_str()
            {
                "system" => (Arc::new(TokioClock::new()), None),
                "manual" => {
                    let c = ManualClock::new();
                    (Arc::new(c.clone()), Some(c))
                }
                other => {
                    return Err(fail(
                        "ConfigRefused",
                        "out_of_range",
                        serde_json::json!({ "field": "clock", "value": other }),
                    ));
                }
            };
            // 063 3.6.1: the contract checked before any thread; a call with
            // no decision deadline is bounded on the engine's clock.
            let host_store: Option<Arc<dyn rustev_runtime::RuntimeStore>> = match store {
                Some(s) => {
                    let s = store::HostStore::new(s, clock.clone())?;
                    stats.push(s.stats.clone());
                    Some(Arc::new(s))
                }
                None => None,
            };
            let mut registrations: Vec<(Arc<dyn DecisionBackend>, usize)> = vec![];
            for r in rules {
                // Spec 078 3.6.3: a rules or a screen program.
                let backend = rustev_backend_rules::load(&r.program)
                    .map_err(|e| fail("InvalidDocument", "invalid_document", e.to_string()))?;
                registrations.push((Arc::new(backend), r.max_concurrency as usize));
            }
            // Spec 011, 3.17.1: opened local backends register like the rules
            // backend; the set is empty in a build without `local-embed`.
            if let Some(set) = local_embed {
                registrations.extend(set.entries.iter().cloned());
            }
            // 033 3.9.1: a backend the host implements has origin `host`.
            let mut host_registrations: Vec<(Arc<dyn DecisionBackend>, usize)> = vec![];
            for h in host_backends {
                stats.push(h.stats.clone());
                let max = h.max_concurrency;
                host_registrations.push((Arc::new(h), max));
            }
            let build_runtime = |sink: Arc<dyn EvidenceSink>| {
                let mut b = Runtime::builder(
                    clock.clone(),
                    sink,
                    RuntimeConfig {
                        max_in_flight: config.max_in_flight as usize,
                        max_queued: config.max_queued as usize,
                        max_parallel_requests: config.max_parallel_requests as usize,
                        sink: SinkPolicy::FailDecision {
                            timeout_ms: u64::from(config.sink_timeout_ms),
                        },
                    },
                );
                for (backend, max) in &registrations {
                    b = b.backend(backend.clone(), *max);
                }
                for (backend, max) in &host_registrations {
                    b = b.host_backend(backend.clone(), *max);
                }
                for (s, max) in &host_sources {
                    b = b.acquisition_source(s.clone(), *max);
                }
                if let Some(s) = &host_store {
                    b = b.store(s.clone());
                }
                b.build().map_err(errors::config_error)
            };
            let sink: Arc<dyn EvidenceSink> = Arc::new(sink);
            // 049 3.2.5: validate runtime registration before threads or files.
            // FailDecision starts no worker; reuse this runtime without telemetry.
            let mut runtime = Arc::new(build_runtime(sink.clone())?);
            let telemetry = telemetry
                .map(|t| {
                    let exporter = t.open_file()?;
                    Ok::<_, napi::Error>((t, exporter))
                })
                .transpose()?;
            let rt = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(workers)
                .max_blocking_threads(blocking)
                .enable_all()
                .build()
                .map_err(|e| fail("InternalError", "internal", e.to_string()))?;
            let telemetry_metrics = telemetry.as_ref().is_some_and(|(t, _)| t.takes_metrics());
            let telemetry = if let Some((t, exporter)) = telemetry {
                let require_telemetry = t.require;
                let telemetry_timeout_ms = t.timeout_ms;
                let telemetry = t.build(&rt, manual.clone(), exporter)?;
                runtime = Arc::new(build_runtime(Arc::new(rustev_otel::TeeSink {
                    primary: sink,
                    telemetry: telemetry.clone(),
                    require_telemetry,
                    telemetry_timeout_ms,
                }))?);
                // 049 3.3.4: weak observation avoids a runtime/sink cycle.
                let observed = Arc::downgrade(&runtime);
                telemetry.observe_runtime(move || {
                    observed.upgrade().map(|r| r.gauges()).unwrap_or_default()
                });
                Some(telemetry)
            } else {
                None
            };
            Ok(Engine {
                inner: Arc::new(EngineInner {
                    rt,
                    runtime,
                    telemetry,
                    telemetry_metrics,
                    manual,
                    stopped: Default::default(),
                    in_flight: AtomicU64::new(0),
                    blocking: AtomicU64::new(0),
                    seams: stats,
                    scorers: Default::default(),
                    clock,
                    traces,
                    context: context.map(Arc::new),
                }),
            })
        })
    }

    fn live(&self) -> Result<()> {
        self.inner.stopped.check()
    }

    /// Compile a definition against descriptors and calibrations, and
    /// prepare it on this engine's runtime (3.3.1).
    #[napi]
    pub fn compile(
        &self,
        definition: Uint8Array,
        descriptors: Vec<Uint8Array>,
        calibrations: Vec<Uint8Array>,
        sources: Option<Vec<Uint8Array>>,
    ) -> Result<PlanHandle> {
        // Counted, then checked, as on the blocking pool: a synchronous call
        // (from a worker thread too) is one shutdown waits for.
        let _counted = Blocking::enter(self.inner.clone());
        self.compile_uncounted(definition, descriptors, calibrations, sources)
    }

    /// The work of `compile`, uncounted: for a caller that already counts
    /// itself (`prepare_async`), so nothing is counted twice.
    fn compile_uncounted(
        &self,
        definition: Uint8Array,
        descriptors: Vec<Uint8Array>,
        calibrations: Vec<Uint8Array>,
        sources: Option<Vec<Uint8Array>>,
    ) -> Result<PlanHandle> {
        self.inner.stopped.guard(|| {
            self.live()?;
            let def = Definition::parse(&definition)
                .map_err(|e| fail("InvalidDocument", "invalid_document", e.to_string()))?;
            let ds = descriptors
                .iter()
                .map(|d| BackendDescriptor::parse(d))
                .collect::<std::result::Result<Vec<_>, _>>()
                .map_err(|e| fail("InvalidDocument", "invalid_document", e.to_string()))?;
            let cs = calibrations
                .iter()
                .map(|c| CalibrationArtifact::parse(c))
                .collect::<std::result::Result<Vec<_>, _>>()
                .map_err(|e| fail("InvalidDocument", "invalid_document", e.to_string()))?;
            // 063 3.5.2: compiled against the sources named, never the installed set.
            let ss = source::parse_sources(sources.as_deref())?;
            let compiled = rustev_core::compile_with_sources(&def, &ds, &cs, &ss, None)
                .map_err(errors::refusal)?;
            // 049 3.5.1: register every compiled or loaded plan.
            if let Some(t) = &self.inner.telemetry {
                t.register_plan(&compiled.plan);
            }
            let raw = compiled.canonical();
            let plan_id = compiled.id.to_string();
            let prepared = self
                .inner
                .runtime
                .prepare(compiled)
                .map_err(errors::prepare_error)?;
            Ok(PlanHandle {
                engine: self.inner.clone(),
                plan: Arc::new(prepared),
                plan_id,
                raw,
                descriptors: Arc::new(ds),
                calibrations: Arc::new(cs),
                sources: Arc::new(ss),
            })
        })
    }

    /// Load an already compiled plan (`rustev.plan`) against descriptors and
    /// calibrations, as the CLI's `run` does, and prepare it (3.3.1).
    #[napi]
    pub fn load(
        &self,
        plan: Uint8Array,
        descriptors: Vec<Uint8Array>,
        calibrations: Vec<Uint8Array>,
        sources: Option<Vec<Uint8Array>>,
    ) -> Result<PlanHandle> {
        // Counted, then checked, as on the blocking pool: a synchronous call
        // (from a worker thread too) is one shutdown waits for.
        let _counted = Blocking::enter(self.inner.clone());
        self.load_uncounted(plan, descriptors, calibrations, sources)
    }

    /// The work of `load`, uncounted: for a caller that already counts
    /// itself (`prepare_async`), so nothing is counted twice.
    fn load_uncounted(
        &self,
        plan: Uint8Array,
        descriptors: Vec<Uint8Array>,
        calibrations: Vec<Uint8Array>,
        sources: Option<Vec<Uint8Array>>,
    ) -> Result<PlanHandle> {
        self.inner.stopped.guard(|| {
            self.live()?;
            let invalid = |e: String| fail("InvalidDocument", "invalid_document", e);
            let plan =
                rustev_contract::plan::Plan::parse(&plan).map_err(|e| invalid(e.to_string()))?;
            let ds = descriptors
                .iter()
                .map(|d| BackendDescriptor::parse(d))
                .collect::<std::result::Result<Vec<_>, _>>()
                .map_err(|e| invalid(e.to_string()))?;
            let cs = calibrations
                .iter()
                .map(|c| CalibrationArtifact::parse(c))
                .collect::<std::result::Result<Vec<_>, _>>()
                .map_err(|e| invalid(e.to_string()))?;
            // 063 3.5.2: loaded against the sources named, never the installed set.
            let ss = source::parse_sources(sources.as_deref())?;
            let compiled = rustev_core::Compiled::load_checked_with_sources(&plan, &ds, &cs, &ss)
                .map_err(|e| {
                fail(
                    "CompileRefusal",
                    "load",
                    serde_json::json!({ "detail": e.to_string() }),
                )
            })?;
            // 049 3.5.1: register every compiled or loaded plan.
            if let Some(t) = &self.inner.telemetry {
                t.register_plan(&compiled.plan);
            }
            let raw = compiled.canonical();
            let plan_id = compiled.id.to_string();
            let prepared = self
                .inner
                .runtime
                .prepare(compiled)
                .map_err(errors::prepare_error)?;
            Ok(PlanHandle {
                engine: self.inner.clone(),
                plan: Arc::new(prepared),
                plan_id,
                raw,
                descriptors: Arc::new(ds),
                calibrations: Arc::new(cs),
                sources: Arc::new(ss),
            })
        })
    }

    /// `compile` and `load` off the JavaScript thread (3.5.2): on the
    /// engine's blocking pool. `definition` or `plan`, as the JavaScript
    /// layer chooses.
    #[napi]
    pub async fn prepare_async(
        &self,
        definition: Option<Uint8Array>,
        plan: Option<Uint8Array>,
        descriptors: Vec<Uint8Array>,
        calibrations: Vec<Uint8Array>,
        sources: Option<Vec<Uint8Array>>,
    ) -> Result<PlanHandle> {
        let engine = Engine {
            inner: self.inner.clone(),
        };
        let (definition, plan) = (definition.map(|d| d.to_vec()), plan.map(|p| p.to_vec()));
        let ds: Vec<Vec<u8>> = descriptors.iter().map(|d| d.to_vec()).collect();
        let cs: Vec<Vec<u8>> = calibrations.iter().map(|c| c.to_vec()).collect();
        let ss: Option<Vec<Vec<u8>>> = sources.map(|v| v.iter().map(|s| s.to_vec()).collect());
        // As for a command: counted, then checked, so shutdown either waits
        // for this compile or it refuses before reaching the pool.
        let counted = Blocking::enter(self.inner.clone());
        self.live()?;
        self.inner
            .rt
            .spawn_blocking(move || {
                let _counted = counted;
                // A panic in compile or load crosses as `InternalError` with its
                // message, as in a command.
                engine.inner.stopped.guard(|| {
                    let ds = ds.into_iter().map(Uint8Array::new).collect();
                    let cs = cs.into_iter().map(Uint8Array::new).collect();
                    let ss = ss.map(|v| v.into_iter().map(Uint8Array::new).collect());
                    match (definition, plan) {
                        (None, Some(p)) => engine.load_uncounted(Uint8Array::new(p), ds, cs, ss),
                        (Some(d), None) => engine.compile_uncounted(Uint8Array::new(d), ds, cs, ss),
                        (None, None) => Err(fail(
                            "InvalidDocument",
                            "invalid_document",
                            "compile takes a definition or a plan; neither was given",
                        )),
                        (Some(_), Some(_)) => Err(fail(
                            "InvalidDocument",
                            "invalid_document",
                            "compile takes a definition or a plan, not both",
                        )),
                    }
                })
            })
            .await
            .map_err(|e| self.inner.stopped.joined(e))?
    }

    /// A pure command off the JavaScript thread (3.5.2).
    #[napi]
    pub async fn command_async(
        &self,
        name: String,
        inputs: HashMap<String, Uint8Array>,
        args: serde_json::Value,
    ) -> Result<CommandResult> {
        // Counted before the shutdown check (both sequentially consistent):
        // either shutdown sees this command and waits for it, or this
        // command sees shutdown and refuses; it never runs unseen.
        let counted = Blocking::enter(self.inner.clone());
        self.live()?;
        let inputs: BTreeMap<String, Vec<u8>> =
            inputs.into_iter().map(|(k, v)| (k, v.to_vec())).collect();
        self.inner
            .rt
            .spawn_blocking(move || {
                let counted = counted;
                counted
                    .0
                    .stopped
                    .guard(|| commands::run(&name, inputs, &args))
            })
            .await
            .map_err(|e| self.inner.stopped.joined(e))?
    }

    /// A cancellation handle for one decision (3.5.3): the JavaScript layer
    /// raises it when the caller's `AbortSignal` aborts.
    #[napi]
    pub fn cancel_handle(&self) -> CancelHandle {
        CancelHandle {
            signal: CancelSignal::new(),
        }
    }

    /// Advance a manual clock (3.3.4); refused on a system clock.
    #[napi]
    pub fn advance_clock(&self, ms: f64) -> Result<()> {
        // A JavaScript number: an integral, non-negative one up to 2^53 - 1
        // is the milliseconds it names; anything else is refused, never
        // truncated.
        if !(ms.fract() == 0.0 && (0.0..=9_007_199_254_740_991.0).contains(&ms)) {
            return Err(fail(
                "ConfigRefused",
                "out_of_range",
                serde_json::json!({ "field": "ms", "min": 0, "max": 9_007_199_254_740_991u64 }),
            ));
        }
        match &self.inner.manual {
            Some(c) => {
                c.advance(ms as u64);
                Ok(())
            }
            // Only a manual clock can be advanced: a distinct refusal, not a
            // range violation.
            None => Err(fail(
                "ConfigRefused",
                "not_a_manual_clock",
                serde_json::json!({ "clock": "system" }),
            )),
        }
    }

    /// How far ahead each pending timer of a manual clock is due, sorted.
    #[napi]
    pub fn clock_delays(&self) -> Vec<f64> {
        // As JavaScript numbers, exact to 2^53 - 1 ms, the range
        // `advanceClock` accepts; a later one is reported as that bound.
        self.inner.manual.as_ref().map_or(vec![], |c| {
            c.pending_delays()
                .into_iter()
                .map(|d| d.min(9_007_199_254_740_991) as f64)
                .collect()
        })
    }

    /// Sleepers waiting on a manual clock (tests drive it with this).
    #[napi]
    pub fn clock_sleepers(&self) -> u32 {
        self.inner
            .manual
            .as_ref()
            .map_or(0, |c| u32::try_from(c.sleepers()).unwrap_or(u32::MAX))
    }

    /// An operator view of the runtime and every host seam (3.9.3); not
    /// evidence.
    #[napi]
    pub fn gauges(&self) -> serde_json::Value {
        let g = self.inner.runtime.gauges();
        let mut view = serde_json::json!({
            "inFlight": g.in_flight,
            "queued": g.queued,
            "rejected": g.rejected,
            "abandoned": g.abandoned,
            "backendInFlight": g.backend_in_flight,
            "sink": { "acknowledged": g.sink.acknowledged, "failed": g.sink.failed,
                      "timedOut": g.sink.timed_out, "dropped": g.sink.dropped,
                      "queued": g.sink.queued, "inDelivery": g.sink.in_delivery },
            "seams": self.inner.seams.iter().map(|s| s.json()).chain(self.scorer_stats()).collect::<Vec<_>>(),
        });
        if let Some(t) = &self.inner.telemetry {
            view["telemetry"] = telemetry::stats(t.stats());
        }
        view
    }

    /// The live scorer seams' statistics, pruning those the host dropped.
    fn scorer_stats(&self) -> Vec<serde_json::Value> {
        let mut scorers = self.inner.scorers.lock().unwrap_or_else(|e| e.into_inner());
        scorers.retain(|w| w.strong_count() > 0);
        scorers
            .iter()
            .filter_map(|w| w.upgrade().map(|s| s.json()))
            .collect()
    }

    /// A host scorer seam (spec 041, 3.9.1), with its own bounded queue;
    /// the JavaScript layer makes one per scorer object, so every
    /// `scoreViews` with that scorer shares it.
    #[napi]
    pub fn scorer(&self, seam: seams::ScorerSeam) -> Result<ScorerHandle> {
        self.inner.stopped.guard(|| {
            let scorer = Arc::new(seams::HostScorer::new(seam)?);
            self.inner
                .scorers
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(Arc::downgrade(&scorer.stats));
            Ok(ScorerHandle { scorer })
        })
    }

    /// Score every entry of a `rustev.score-views/1` document with a host
    /// scorer (spec 041, 3.9): in entry order, at most the scorer's
    /// `maxConcurrency` outstanding, each bounded by `deadlineMs` from now
    /// on the engine's clock and by `cancel`. Returns the
    /// `rustev.scores/1` record canonical bytes `score_views` would write
    /// for the same answers (3.9.2). Runs on the engine's runtime.
    #[napi]
    pub async fn score_views(
        &self,
        views: Uint8Array,
        scorer: &ScorerHandle,
        deadline_ms: Option<f64>,
        cancel: &CancelHandle,
    ) -> Result<Uint8Array> {
        let counted = InFlight::enter(self.inner.clone());
        self.live()?;
        let views = ScoreViews::parse(&views)
            .map_err(|e| fail("InvalidDocument", "invalid_document", e.to_string()))?;
        let deadline_ms = deadline_ms
            .map(|d| {
                // As `advanceClock`: an integral, non-negative number of
                // milliseconds up to 2^53 - 1, never truncated.
                if d.fract() == 0.0 && (0.0..=9_007_199_254_740_991.0).contains(&d) {
                    Ok(d as u64)
                } else {
                    Err(fail(
                        "ConfigRefused",
                        "out_of_range",
                        serde_json::json!({ "field": "deadlineMs", "min": 0, "max": 9_007_199_254_740_991u64 }),
                    ))
                }
            })
            .transpose()?;
        let clock = self.inner.clock.clone();
        let deadline = deadline_ms.map(|d| clock.now().saturating_add(d));
        let scorer = scorer.scorer.clone();
        let signal = cancel.signal.clone();
        let engine = self.inner.clone();
        let task = self.inner.rt.spawn(async move {
            let _counted = counted;
            let gate = Arc::new(tokio::sync::Semaphore::new(scorer.max_concurrency));
            let mut running = Vec::with_capacity(views.cases.len());
            for e in &views.cases {
                let permit = gate
                    .clone()
                    .acquire_owned()
                    .await
                    .map_err(|e| fail("InternalError", "internal", e.to_string()))?;
                // Past the deadline or cancelled before its call: the host
                // is not called (3.9.1).
                let call: BoxFuture<'static, ScoreOutcome> =
                    if signal.is_raised() || deadline.is_some_and(|d| clock.now() >= d) {
                        Box::pin(async { ScoreOutcome::Unscored(reserved::SCORER_DEADLINE.into()) })
                    } else {
                        scorer.begin(e, clock.clone(), deadline, signal.clone())
                    };
                running.push(tokio::spawn(async move {
                    let _permit = permit;
                    call.await
                }));
            }
            let mut entries = Vec::with_capacity(running.len());
            for (e, call) in views.cases.iter().zip(running) {
                let outcome = call.await.map_err(|e| engine.stopped.joined(e))?;
                entries.push(ScoreEntry::of(e, outcome));
            }
            Scores::over(&scorer.descriptor, &views, entries)
                .and_then(|s| s.record_canonical())
                .map(Uint8Array::new)
                .map_err(|e| fail("InternalError", "internal", e.to_string()))
        });
        task.await.map_err(|e| self.inner.stopped.joined(e))?
    }

    /// Forward a bounded exchange document (049 3.5.2).
    #[napi]
    pub fn record_exchange(&self, record: Uint8Array) -> Result<()> {
        self.inner.stopped.guard(|| {
            self.live()?;
            let t = self.telemetry_sink()?;
            let record =
                rustev_contract::remote::ExchangeRecord::parse_checked(&record).map_err(|_| {
                    fail(
                        "InvalidDocument",
                        "invalid_document",
                        serde_json::json!({"field": "record"}),
                    )
                })?;
            t.record_exchange(&record);
            Ok(())
        })
    }

    fn telemetry_sink(&self) -> Result<Arc<rustev_otel::OtelSink>> {
        self.inner.telemetry.clone().ok_or_else(|| {
            fail(
                "ConfigRefused",
                "telemetry_not_configured",
                serde_json::json!({"field": "telemetry"}),
            )
        })
    }

    /// 049 3.5.3: JSONL takes no metrics; failures are outcomes.
    #[napi]
    pub async fn flush_telemetry_metrics(&self) -> Result<serde_json::Value> {
        let t = self.inner.stopped.guard(|| {
            self.live()?;
            self.telemetry_sink()
        })?;
        let takes_metrics = self.inner.telemetry_metrics;
        self.inner
            .rt
            .spawn(async move {
                match t.flush_metrics().await {
                    Ok(()) => serde_json::json!({"outcome": if takes_metrics { "exported" } else { "not_taken" }}),
                    Err(reason) => serde_json::json!({"outcome": "lost", "reason": reason}),
                }
            })
            .await
            .map_err(|e| {
                self.inner.stopped.observe(&e);
                fail("InternalError", "internal", "telemetry task failed")
            })
    }

    /// 049 3.5.5: called after decisions drain, with the remaining budget.
    #[napi]
    pub async fn shutdown_telemetry(&self, remaining_ms: u32) -> Result<f64> {
        let Some(t) = self.inner.telemetry.clone() else {
            return Ok(0.0);
        };
        self.inner
            .rt
            .spawn(async move {
                let count = |t: &rustev_otel::OtelSink| {
                    t.stats()
                        .decisions_lost
                        .get("shutdown_unflushed")
                        .copied()
                        .unwrap_or(0)
                };
                let before = count(&t);
                t.shutdown(u64::from(remaining_ms)).await;
                count(&t).saturating_sub(before) as f64
            })
            .await
            .map_err(|e| {
                self.inner.stopped.observe(&e);
                fail("InternalError", "internal", "telemetry task failed")
            })
    }

    /// Stop admission at once; in-flight decisions run on (the JavaScript
    /// layer waits up to `drainMs` and then raises their cancellation).
    #[napi]
    pub fn shutdown(&self) -> u32 {
        self.inner.stopped.stop();
        let running = self.inner.in_flight.load(Ordering::SeqCst)
            + self.inner.blocking.load(Ordering::SeqCst);
        u32::try_from(running).unwrap_or(u32::MAX)
    }

    /// A pure command through `rustev-surface` (3.1.1): `inputs` by name,
    /// arguments as the command's JSON, the CLI's exit code, output bytes
    /// and published artifacts back.
    #[napi]
    pub fn command(
        &self,
        name: String,
        inputs: HashMap<String, Uint8Array>,
        args: serde_json::Value,
    ) -> Result<CommandResult> {
        // Counted, then checked, as on the blocking pool: a synchronous call
        // (from a worker thread too) is one shutdown waits for.
        let _counted = Blocking::enter(self.inner.clone());
        self.inner.stopped.guard(|| {
            self.live()?;
            let inputs: BTreeMap<String, Vec<u8>> =
                inputs.into_iter().map(|(k, v)| (k, v.to_vec())).collect();
            commands::run(&name, inputs, &args)
        })
    }
}

/// What a pure command produced.
#[napi(object)]
pub struct CommandResult {
    pub code: u32,
    pub out: Uint8Array,
    pub artifacts: HashMap<String, Uint8Array>,
}

mod commands;

/// A host scorer seam made by [`Engine::scorer`].
#[napi]
pub struct ScorerHandle {
    scorer: Arc<seams::HostScorer>,
}

/// A raisable cancellation signal.
#[napi]
pub struct CancelHandle {
    signal: CancelSignal,
}

#[napi]
impl CancelHandle {
    #[napi]
    pub fn raise(&self) {
        self.signal.raise();
    }
}

/// A decision request (3.3).
#[napi(object)]
pub struct Request {
    pub capture: Option<serde_json::Value>,
    pub decision_id: String,
    /// Absent only when the engine has a context source (3.3.6).
    pub snapshot: Option<Uint8Array>,
    /// A W3C Trace Context version 00 header (3.8).
    pub traceparent: Option<String>,
    /// Printable ASCII, at most 512 bytes, with a parent (049 3.4.2).
    pub tracestate: Option<String>,
    pub evaluation_time_ms: f64,
    pub deadline_ms: Option<f64>,
    pub principal_handle: Option<Uint8Array>,
}

/// A compiled plan prepared on its engine.
#[napi]
pub struct PlanHandle {
    engine: Arc<EngineInner>,
    plan: Arc<PreparedPlan>,
    plan_id: String,
    raw: Vec<u8>,
    descriptors: Arc<Vec<BackendDescriptor>>,
    calibrations: Arc<Vec<CalibrationArtifact>>,
    /// The source descriptors it was compiled or loaded against (063
    /// 3.5.2), for capture assembly (3.8).
    sources: Arc<Vec<rustev_contract::source::SourceDescriptor>>,
}

fn integer(v: f64, what: &str) -> Result<u64> {
    if v.fract() == 0.0 && (0.0..=9_007_199_254_740_991.0).contains(&v) {
        Ok(v as u64)
    } else {
        Err(fail(
            "AdmissionRejected",
            "invalid_request",
            format!("{what} is a non-negative integer"),
        ))
    }
}

#[napi]
impl PlanHandle {
    #[napi(getter)]
    pub fn plan_id(&self) -> String {
        self.plan_id.clone()
    }

    /// The plan's canonical bytes.
    #[napi(getter)]
    pub fn raw(&self) -> Uint8Array {
        Uint8Array::new(self.raw.clone())
    }

    /// `plan.invalidate` (063 3.6.4): `Runtime::invalidate`, memory tiers
    /// then the store, whose call is bounded by `timeoutMs` on the engine's
    /// clock. `null` for a plan without an optimization namespace.
    #[napi]
    pub async fn invalidate(
        &self,
        principal_handle: Option<Uint8Array>,
        timeout_ms: u32,
    ) -> Result<Option<serde_json::Value>> {
        let counted = InFlight::enter(self.engine.clone());
        self.engine.stopped.check()?;
        let runtime = self.engine.runtime.clone();
        let plan = self.plan.clone();
        let principal = principal_handle.map(|p| p.to_vec());
        let work = store::INVALIDATE_TIMEOUT_MS.scope(u64::from(timeout_ms), async move {
            let _counted = counted;
            runtime
                .invalidate(&plan, principal.as_deref())
                .await
                .map(|r| store::invalidation_json(&r))
        });
        self.engine
            .rt
            .spawn(work)
            .await
            .map_err(|e| self.engine.stopped.joined(e))
    }

    /// Decide one request (3.3.3, 3.4.2): the judgment (or the cancelled
    /// completion), the run record and the delivery; an unresolved outcome
    /// is a value, never a rejection. The decision runs on the engine's own
    /// runtime; this promise only awaits it.
    #[napi]
    pub async fn decide(&self, request: Request, cancel: &CancelHandle) -> Result<DecideResult> {
        // Counted before the shutdown check (both sequentially consistent),
        // and until the task ends, however it ends (a panic unwinding the
        // task drops the guard too): either shutdown waits for this decision
        // or the decision refuses; it never runs unseen.
        let capture = self.engine.stopped.guard(|| {
            request
                .capture
                .clone()
                .map(capture::Options::parse)
                .transpose()
        })?;
        let counted = InFlight::enter(self.engine.clone());
        self.engine.stopped.check()?;
        // An already-raised signal aborts before admission (3.5.3).
        if cancel.signal.is_raised() {
            return Err(fail(
                "CancelledBeforeAdmission",
                "cancelled",
                serde_json::Value::Null,
            ));
        }
        if let Some(t) = &request.traceparent
            && !traceparent_valid(t)
        {
            return Err(fail(
                "InvalidTraceContext",
                "invalid_traceparent",
                serde_json::json!({ "traceparent": t }),
            ));
        }
        if let Some(t) = &request.tracestate
            && (request.traceparent.is_none()
                || t.len() > 512
                || !t.bytes().all(|b| (0x20..=0x7e).contains(&b)))
        {
            return Err(fail(
                "InvalidTraceContext",
                "invalid_tracestate",
                serde_json::json!({"field": "tracestate"}),
            ));
        }
        // No snapshot: the context source's, fetched once before admission
        // (3.7); neither: refused before admission, nothing defaulted.
        let snapshot_bytes = match (&request.snapshot, &self.engine.context) {
            (Some(b), _) => b.to_vec(),
            (None, Some(source)) => {
                // The deadline the decision will have (spec 003, 3.4.1), in
                // full: nothing has been submitted yet.
                // It bounds the fetch on the engine's clock (3.6.3).
                let limit = self.plan.compiled().plan.definition.limits.deadline_ms;
                let asked = request
                    .deadline_ms
                    .map(|d| integer(d, "deadlineMs"))
                    .transpose()?;
                let remaining = asked.map_or(limit, |d| d.min(limit));
                let clock = &self.engine.clock;
                let late = clock.sleep_until(clock.now().saturating_add(remaining));
                let fields = self
                    .plan
                    .compiled()
                    .plan
                    .definition
                    .inputs
                    .iter()
                    .map(|i| i.name.clone())
                    .collect();
                source
                    .snapshot(
                        seams::ContextCall {
                            call_id: String::new(),
                            fields,
                            decision_id: request.decision_id.clone(),
                            remaining_ms: remaining as f64,
                            traceparent: request.traceparent.clone(),
                        },
                        &cancel.signal,
                        late,
                    )
                    .await?
            }
            (None, None) => {
                return Err(fail(
                    "AdmissionRejected",
                    "invalid_request",
                    "a request without a snapshot needs a context source",
                ));
            }
        };
        let req = self.engine.stopped.guard(|| {
            let snapshot = Snapshot::parse(&snapshot_bytes).map_err(|e| {
                if request.snapshot.is_some() {
                    fail("InvalidDocument", "invalid_document", e.to_string())
                } else {
                    fail("ContextUnavailable", "invalid_snapshot", e.to_string())
                }
            })?;
            let at = i64::try_from(integer(request.evaluation_time_ms, "evaluationTimeMs")?)
                .ok()
                .and_then(|ms| Timestamp::from_ms(ms).ok())
                .ok_or_else(|| {
                    fail(
                        "AdmissionRejected",
                        "invalid_request",
                        "evaluationTimeMs is out of range",
                    )
                })?;
            let deadline_ms = request
                .deadline_ms
                .map(|d| integer(d, "deadlineMs"))
                .transpose()?;
            Ok(DecisionRequest {
                decision_id: request.decision_id.clone(),
                snapshot,
                evaluation_time: at,
                deadline_ms,
                principal_handle: request
                    .principal_handle
                    .as_ref()
                    .map(|p| p.to_vec())
                    .unwrap_or_default(),
            })
        })?;
        let trace = Trace::start(
            &self.engine.traces,
            &request.decision_id,
            request.traceparent.clone(),
        );
        let runtime = self.engine.runtime.clone();
        let plan = self.plan.clone();
        let signal = cancel.signal.clone();
        let telemetry = self.engine.telemetry.clone();
        let dependencies = capture
            .as_ref()
            .map(|_| (self.descriptors.clone(), self.calibrations.clone()));
        let sources = self.sources.clone();
        let decision = store::Decision {
            id: request.decision_id.clone(),
            traceparent: request.traceparent.clone(),
        };
        let work = async move {
            let counted = counted;
            // 049 3.4: begin immediately before admission; abandon on every exit.
            let (begun, _context) = counted.0.stopped.guard(|| {
                Ok(if let Some(t) = telemetry {
                    let context = telemetry::ContextGuard(t.clone(), req.decision_id.clone());
                    let begun = t
                        .begin(
                            &req.decision_id,
                            request.traceparent.as_deref(),
                            request.tracestate.as_deref(),
                        )
                        .ok();
                    (begun, Some(context))
                } else {
                    (None, None)
                })
            })?;
            let (r, captured) = if let Some(options) = capture {
                let snapshot = req.snapshot.clone();
                let evaluation_time = req.evaluation_time;
                let captured = runtime
                    .decide_with_capture(&plan, req, &signal, &options.config)
                    .await
                    .map_err(|_| {
                        fail(
                            "CaptureConfigRefused",
                            "out_of_range",
                            serde_json::Value::Null,
                        )
                    })?;
                let outcome = counted.0.stopped.guard(|| {
                    let run = match &captured.result {
                        Ok(d) => &d.record,
                        Err(DecideError::EvidenceNotDelivered { record, .. }) => record,
                        _ => return Ok(None),
                    };
                    let (ds, cs) = dependencies.as_ref().expect("capture dependencies");
                    Ok(Some(options.assemble(
                        &rustev_eval::assemble::AssemblyInput {
                            capture: capture::captured(&captured.capture),
                            scope: &options.config.scope,
                            plan: &plan.compiled().plan,
                            descriptors: ds,
                            calibrations: cs,
                            snapshot: &snapshot,
                            run,
                            evaluation_time,
                            created_at_ms: options.created,
                        },
                        &sources,
                    )))
                })?;
                (captured.result, outcome)
            } else {
                (runtime.decide(&plan, req, &signal).await, None)
            };
            drop(trace);
            counted.0.stopped.guard(|| {
                // A captured sink failure crosses as data, never in the native
                // error message or detail. JavaScript attaches it beside record.
                if captured.is_some() && matches!(&r, Err(DecideError::EvidenceNotDelivered { .. }))
                {
                    let error = decided(r).err().expect("sink failure");
                    return Ok(DecideResult {
                        completion: "cancelled".into(),
                        judgment: None,
                        evidence: Uint8Array::new(vec![]),
                        text: None,
                        delivery: "null".into(),
                        trace: None,
                        capture: captured,
                        failure: Some(error.reason),
                    });
                }
                let mut result = decided(r)?;
                result.capture = captured;
                result.trace = begun.map(
                    |b| serde_json::json!({"traceId": b.trace_id, "rootSpanId": b.root_span_id}),
                );
                Ok(result)
            })
        };
        self.engine
            .rt
            .spawn(store::DECISION.scope(decision, work))
            .await
            .map_err(|e| self.engine.stopped.joined(e))?
    }
}

/// One decision counted in flight for as long as it lives.
struct InFlight(Arc<EngineInner>);

impl InFlight {
    fn enter(engine: Arc<EngineInner>) -> Self {
        engine.in_flight.fetch_add(1, Ordering::SeqCst);
        InFlight(engine)
    }
}

impl Drop for InFlight {
    fn drop(&mut self) {
        self.0.in_flight.fetch_sub(1, Ordering::SeqCst);
    }
}

/// One compile or command counted on the blocking pool while it lives.
struct Blocking(Arc<EngineInner>);

impl Blocking {
    fn enter(engine: Arc<EngineInner>) -> Self {
        engine.blocking.fetch_add(1, Ordering::SeqCst);
        Blocking(engine)
    }
}

impl Drop for Blocking {
    fn drop(&mut self) {
        self.0.blocking.fetch_sub(1, Ordering::SeqCst);
    }
}

/// A valid W3C Trace Context version 00 header (3.8): 55 characters,
/// lowercase hex, non-zero trace and parent ids.
fn traceparent_valid(t: &str) -> bool {
    let p: Vec<&str> = t.split('-').collect();
    let hex = |s: &str, n: usize| {
        s.len() == n && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    };
    t.len() == 55
        && p.len() == 4
        && p[0] == "00"
        && hex(p[1], 32)
        && hex(p[2], 16)
        && hex(p[3], 2)
        && p[1].bytes().any(|b| b != b'0')
        && p[2].bytes().any(|b| b != b'0')
}

/// A decision's trace context, registered while it runs for the seam calls
/// another decision's task makes for it (a shared attempt, spec 044).
struct Trace {
    traces: seams::Traces,
    id: String,
}

impl Trace {
    /// `None` when a decision with this id has registered its own: the entry
    /// is that decision's until it ends, and the runtime admits no second.
    fn start(traces: &seams::Traces, id: &str, t: Option<String>) -> Option<Trace> {
        let t = t?;
        match traces.lock().ok()?.entry(id.to_string()) {
            Entry::Occupied(_) => return None,
            Entry::Vacant(e) => e.insert(t),
        };
        Some(Trace {
            traces: traces.clone(),
            id: id.to_string(),
        })
    }
}

impl Drop for Trace {
    fn drop(&mut self) {
        if let Ok(mut t) = self.traces.lock() {
            t.remove(&self.id);
        }
    }
}

/// A decision's result (3.3.3): bytes are the contract's canonical bytes.
#[napi(object)]
pub struct DecideResult {
    pub capture: Option<capture::Outcome>,
    pub failure: Option<String>,
    /// `judged` or `cancelled`.
    pub completion: String,
    /// The judgment's record canonical bytes; absent when cancelled.
    pub judgment: Option<Uint8Array>,
    /// The run record's record canonical bytes.
    pub evidence: Uint8Array,
    /// The `rustev.text-result/1`'s record canonical bytes (spec 079, 3.2);
    /// absent for a plan without generate steps or a cancelled decision.
    pub text: Option<Uint8Array>,
    /// The sink's outcome, as its JSON.
    pub delivery: String,
    pub trace: Option<serde_json::Value>,
}

/// The result of a decision, or its typed error (3.4.1).
fn decided(r: std::result::Result<rustev_runtime::Decided, DecideError>) -> Result<DecideResult> {
    let bytes = |b: std::result::Result<Vec<u8>, rustev_contract::canonical::CanonicalError>| {
        b.map_err(|e| fail("InternalError", "internal", e.to_string()))
    };
    match r {
        Ok(d) => {
            let (completion, judgment) = match &d.completion {
                Completion::Judged(j) => (
                    "judged",
                    Some(Uint8Array::new(bytes(j.record_canonical())?)),
                ),
                Completion::Cancelled => ("cancelled", None),
            };
            let delivery = match &d.delivery {
                Delivery::Acknowledged { receipt } => {
                    serde_json::json!({ "kind": "acknowledged", "receipt": receipt })
                }
                Delivery::Queued(_) => serde_json::json!({ "kind": "queued" }),
                Delivery::Dropped { dropped_total } => {
                    serde_json::json!({ "kind": "dropped", "droppedTotal": dropped_total })
                }
            };
            Ok(DecideResult {
                completion: completion.into(),
                judgment,
                evidence: Uint8Array::new(bytes(d.record.record_canonical())?),
                // Spec 079 3.4.1: serialized here, after the runtime's final
                // verification, with no host code in between.
                text: match &d.text_result {
                    Some(t) => Some(Uint8Array::new(bytes(t.record_canonical())?)),
                    None => None,
                },
                delivery: delivery.to_string(),
                trace: None,
                capture: None,
                failure: None,
            })
        }
        // Spec 027 3.4.1 gives the in-process host the invariant description in `detail`;
        // spec 042's service-wire `internal_error` carries none.
        Err(DecideError::GenerationFailed(detail)) => {
            Err(fail("GenerationFailed", "generation_failed", detail))
        }
        Err(DecideError::Rejected(r)) => Err(match r {
            Rejection::Overloaded => {
                fail("AdmissionRejected", "overloaded", serde_json::Value::Null)
            }
            Rejection::InvalidRequest(d) => fail("AdmissionRejected", "invalid_request", d),
            Rejection::QueueDeadline => fail(
                "DeadlineExceeded",
                "queue_deadline",
                serde_json::Value::Null,
            ),
            Rejection::Cancelled => fail(
                "CancelledBeforeAdmission",
                "cancelled",
                serde_json::Value::Null,
            ),
        }),
        // The record is evidence, not a result to act on (3.4.2); its bytes
        // travel in `detail` as hexadecimal.
        Err(DecideError::EvidenceNotDelivered { record, failure }) => Err(fail(
            "SinkFailure",
            if failure.uncertain {
                "uncertain"
            } else {
                "refused"
            },
            serde_json::json!({
                "detail": failure.detail,
                "recordHex": bytes(record.record_canonical())?
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect::<String>(),
            }),
        )),
    }
}

#[napi]
impl Engine {
    #[napi]
    pub fn prepare_profile(
        &self,
        inputs: HashMap<String, Uint8Array>,
        args: serde_json::Value,
    ) -> Result<PlanHandle> {
        let _counted = Blocking::enter(self.inner.clone());
        let inputs = inputs.into_iter().map(|(k, v)| (k, v.to_vec())).collect();
        self.profile_uncounted(inputs, args)
    }

    #[napi]
    pub async fn prepare_profile_async(
        &self,
        inputs: HashMap<String, Uint8Array>,
        args: serde_json::Value,
    ) -> Result<PlanHandle> {
        let counted = Blocking::enter(self.inner.clone());
        self.live()?;
        let inputs = inputs.into_iter().map(|(k, v)| (k, v.to_vec())).collect();
        let engine = Engine {
            inner: self.inner.clone(),
        };
        self.inner
            .rt
            .spawn_blocking(move || {
                let _counted = counted;
                engine.profile_uncounted(inputs, args)
            })
            .await
            .map_err(|e| self.inner.stopped.joined(e))?
    }
}
impl Engine {
    fn profile_uncounted(
        &self,
        inputs: BTreeMap<String, Vec<u8>>,
        args: serde_json::Value,
    ) -> Result<PlanHandle> {
        self.inner.stopped.guard(|| {
            self.live()?;
            let profile::PreparedInputs {
                compiled,
                descriptors,
                calibrations,
                sources,
            } = profile::compile(&inputs, &args)?;
            if let Some(t) = &self.inner.telemetry {
                t.register_plan(&compiled.plan);
            }
            let raw = compiled.canonical();
            let plan_id = compiled.id.to_string();
            let prepared = self
                .inner
                .runtime
                .prepare(compiled)
                .map_err(errors::prepare_error)?;
            Ok(PlanHandle {
                engine: self.inner.clone(),
                plan: Arc::new(prepared),
                plan_id,
                raw,
                descriptors: Arc::new(descriptors),
                calibrations: Arc::new(calibrations),
                sources: Arc::new(sources),
            })
        })
    }
}

#[cfg(test)]
mod decided_tests {
    use super::*;

    /// Spec 079, section 5: `GenerationFailed` stays an error and carries no
    /// text (3.4.3). The runtime raises it only for an invariant failure of
    /// the generation stage, which no host seam or loadable plan can cause,
    /// so the conversion is tested here rather than through `decide`.
    #[test]
    fn generation_failed_is_an_error_without_text() {
        let e = decided(Err(DecideError::GenerationFailed("invariant".into())))
            .err()
            .expect("an error");
        let v: serde_json::Value = serde_json::from_str(&e.reason).unwrap();
        assert_eq!(
            v,
            serde_json::json!({"class": "GenerationFailed", "code": "generation_failed", "detail": "invariant"})
        );
    }
}

#[cfg(test)]
mod stopped_tests {
    use super::*;

    struct NoSink;
    impl EvidenceSink for NoSink {
        fn deliver<'a>(
            &'a self,
            _: &'a rustev_contract::run::RunRecord,
        ) -> BoxFuture<'a, std::result::Result<String, String>> {
            Box::pin(async { Ok("ack".into()) })
        }
    }

    fn engine() -> Engine {
        let clock: Arc<dyn Clock> = Arc::new(TokioClock::new());
        let config = RuntimeConfig {
            max_in_flight: 1,
            max_queued: 0,
            max_parallel_requests: 1,
            sink: SinkPolicy::FailDecision { timeout_ms: 1 },
        };
        let runtime = Runtime::builder(clock.clone(), Arc::new(NoSink), config)
            .build()
            .unwrap();
        Engine {
            inner: Arc::new(EngineInner {
                rt: tokio::runtime::Runtime::new().unwrap(),
                runtime: Arc::new(runtime),
                manual: None,
                stopped: Default::default(),
                in_flight: AtomicU64::new(0),
                blocking: AtomicU64::new(0),
                seams: vec![],
                scorers: Default::default(),
                clock,
                traces: Default::default(),
                context: None,
                telemetry: None,
                telemetry_metrics: false,
            }),
        }
    }

    fn named(e: &napi::Error) -> (String, String) {
        let v: serde_json::Value = serde_json::from_str(&e.reason).unwrap();
        let s = |k: &str| v[k].as_str().unwrap().to_string();
        (s("class"), s("code"))
    }

    /// The class of a call without its inputs: refused for them, or before.
    fn call(e: &Engine) -> (String, String) {
        let r = e.record_exchange(Uint8Array::new(vec![]));
        named(&r.unwrap_err())
    }

    /// 3.4.3: after a panic every further call is refused, on each path a
    /// panic is observed by, and a refusal that is no panic changes nothing.
    /// No host input is known to cause a panic, so it is raised here.
    #[test]
    fn a_panic_ends_new_calls_and_leaves_running_ones_to_shutdown() {
        let shut = ("EngineShutDown".to_string(), "engine_shut_down".to_string());
        let internal = ("InternalError".to_string(), "internal".to_string());
        let in_call = |e: &Engine| {
            let r: Result<()> = e.inner.stopped.guard(|| panic!("SYNTHETIC"));
            r.unwrap_err()
        };
        let in_task = |e: &Engine| {
            let t = e.inner.rt.spawn(async { panic!("SYNTHETIC") });
            let r: std::result::Result<(), _> = e.inner.rt.block_on(t);
            e.inner.stopped.joined(r.unwrap_err())
        };
        let paths: [&dyn Fn(&Engine) -> napi::Error; 2] = [&in_call, &in_task];
        for panics in paths {
            let e = engine();
            // A typed refusal of a call leaves the engine in use.
            let refused: Result<()> = e
                .inner
                .stopped
                .guard(|| Err(fail("InvalidDocument", "invalid_document", "x")));
            assert_eq!(named(&refused.unwrap_err()).0, "InvalidDocument");
            assert_eq!(call(&e).0, "ConfigRefused");

            let (go, wait) = tokio::sync::oneshot::channel::<()>();
            let counted = InFlight::enter(e.inner.clone());
            let running = e.inner.rt.spawn(async move {
                let _counted = counted;
                wait.await.is_ok()
            });
            assert_eq!(named(&panics(&e)), internal);
            assert_eq!(call(&e), shut);
            // The running call is counted until it ends, and ends as it would.
            assert_eq!(e.shutdown(), 1);
            go.send(()).unwrap();
            assert!(e.inner.rt.block_on(running).unwrap());
            assert_eq!(e.shutdown(), 0);
        }
    }

    /// 3.8: an entry is its decision's until that decision ends.
    #[test]
    fn a_second_decision_of_an_id_neither_replaces_nor_removes_the_first() {
        let traces = seams::Traces::default();
        let first = Trace::start(&traces, "d", Some("first".into()));
        let second = Trace::start(&traces, "d", Some("second".into()));
        drop(second);
        assert_eq!(seams::trace_of(&traces, "d").as_deref(), Some("first"));
        let other = Trace::start(&traces, "e", Some("other".into()));
        drop(first);
        assert_eq!(seams::trace_of(&traces, "d"), None);
        assert_eq!(seams::trace_of(&traces, "e").as_deref(), Some("other"));
        drop(other);
    }
}
