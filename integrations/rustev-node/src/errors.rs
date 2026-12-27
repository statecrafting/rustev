//! The error mapping of spec 027, 3.4.1: every refusal and failure crosses
//! as a JavaScript `Error` whose message is `{ class, code, detail }` JSON;
//! the JavaScript layer throws the exported `RustevError` subclass. A panic
//! never crosses (3.4.3).

use std::sync::atomic::{AtomicBool, Ordering};

use napi::{Error, Result, Status};
use rustev_core::Refusal;
use rustev_runtime::{ConfigError, PrepareError};

/// A typed failure for the JavaScript layer.
pub fn fail(class: &str, code: &str, detail: impl Into<serde_json::Value>) -> Error {
    let msg = serde_json::json!({ "class": class, "code": code, "detail": detail.into() });
    Error::new(Status::GenericFailure, msg.to_string())
}

/// Run `f`, turning a panic into `InternalError` (3.4.3).
pub fn guard<T>(f: impl FnOnce() -> Result<T>) -> Result<T> {
    caught(f).unwrap_or_else(Err)
}

/// What `f` returned, or the `InternalError` of its panic.
fn caught<T>(f: impl FnOnce() -> Result<T>) -> std::result::Result<Result<T>, Error> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).map_err(|p| {
        let msg = p
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| p.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "panic".into());
        fail("InternalError", "internal", msg)
    })
}

/// Whether an engine refuses new calls: it was shut down, or a call of it
/// panicked (3.4.3). Work already counted runs on, and shutdown drains it
/// (3.9.2).
#[derive(Default)]
pub struct Stopped(AtomicBool);

impl Stopped {
    pub fn stop(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    /// `EngineShutDown` once the engine is stopped.
    pub fn check(&self) -> Result<()> {
        if self.0.load(Ordering::SeqCst) {
            return Err(fail(
                "EngineShutDown",
                "engine_shut_down",
                serde_json::Value::Null,
            ));
        }
        Ok(())
    }

    /// [`guard`] for a call of an engine: a panic also stops the engine.
    pub fn guard<T>(&self, f: impl FnOnce() -> Result<T>) -> Result<T> {
        caught(f).unwrap_or_else(|e| {
            self.stop();
            Err(e)
        })
    }

    /// Stop the engine if its task `e` ended in a panic.
    pub fn observe(&self, e: &tokio::task::JoinError) {
        if e.is_panic() {
            self.stop();
        }
    }

    /// The failure of an engine's task that did not return, [`observe`]d.
    ///
    /// [`observe`]: Stopped::observe
    pub fn joined(&self, e: tokio::task::JoinError) -> Error {
        self.observe(&e);
        fail("InternalError", "internal", e.to_string())
    }
}

/// A compile refusal: its category name as the code (3.4.1).
pub fn refusal(r: Refusal) -> Error {
    fail(
        "CompileRefusal",
        rustev_surface::plan::category_name(r.category),
        serde_json::json!({
            "category": r.category as u8,
            "subject": r.subject,
            "detail": r.detail,
        }),
    )
}

pub fn config_error(e: ConfigError) -> Error {
    match e {
        ConfigError::InvalidSource(source) => fail(
            "ConfigRefused",
            "invalid_source",
            serde_json::json!({ "source": source }),
        ),
        ConfigError::Zero(field) => fail(
            "ConfigRefused",
            "zero_bound",
            serde_json::json!({ "field": field }),
        ),
        ConfigError::DuplicateBackend(id) => fail(
            "ConfigRefused",
            "duplicate_backend",
            serde_json::json!({ "backendId": id }),
        ),
    }
}

pub fn prepare_error(e: PrepareError) -> Error {
    match e {
        PrepareError::SourceBinding(source) => fail(
            "PlanPrepareRefused",
            "source_binding",
            serde_json::json!({ "source": source }),
        ),
        PrepareError::MissingBackend(id) => fail(
            "PlanPrepareRefused",
            "missing_backend",
            serde_json::json!({ "backendId": id }),
        ),
        PrepareError::DescriptorMismatch { backend_id } => fail(
            "PlanPrepareRefused",
            "descriptor_mismatch",
            serde_json::json!({ "backendId": backend_id }),
        ),
        PrepareError::HardBudgetUnenforceable { backend_id, model } => fail(
            "PlanPrepareRefused",
            "hard_budget_unenforceable",
            serde_json::json!({ "backendId": backend_id, "model": model }),
        ),
        PrepareError::SinkVersionUnsupported { schema } => fail(
            "PlanPrepareRefused",
            "sink_version_unsupported",
            serde_json::json!({ "schema": schema }),
        ),
        // Spec 044, 3.4.1: the binding installs no store (its exposure is
        // out of that spec's scope).
        PrepareError::StoreMissing => {
            fail("PlanPrepareRefused", "store_missing", serde_json::json!({}))
        }
        PrepareError::StoreContractMismatch => fail(
            "PlanPrepareRefused",
            "store_contract_mismatch",
            serde_json::json!({}),
        ),
    }
}
