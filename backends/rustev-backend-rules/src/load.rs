//! The loader that dispatches on a program's `schema` (spec 078, 3.6.2), so
//! a screen program registers wherever a rules program does (3.6.3).

use std::fmt;

use rustev_contract::DocumentError;
use rustev_contract::bounded::parse_bounded;
use rustev_contract::descriptor::BackendDescriptor;
use rustev_contract::limits::DESCRIPTOR_V1;
use rustev_contract::run::{CostBound, CostModel};
use rustev_core::seams::{AttemptCall, AttemptReport, BoxFuture, DecisionBackend};
use serde_json::Value as Json;

use crate::{ProgramError, RulesBackend, ScreenProgramError, ScreenRulesBackend, program, screen};

/// The program schemas [`load`] accepts.
pub const ACCEPTED_SCHEMAS: [&str; 2] = [program::SCHEMA, screen::SCHEMA];

/// A backend built from a program of either kind.
#[derive(Debug, Clone)]
pub enum LoadedBackend {
    /// A `rustev.rules/1` program (spec 005).
    Rules(RulesBackend),
    /// A `rustev.screen-rules/1` program (spec 078).
    Screen(ScreenRulesBackend),
}

/// Why [`load`] refused program bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoadError {
    /// The bytes are not a bounded JSON document.
    Document(DocumentError),
    /// The document's `schema` is neither accepted schema; `None` when it
    /// has no string `schema` member.
    Schema {
        found: Option<String>,
    },
    Rules(ProgramError),
    Screen(ScreenProgramError),
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LoadError::Document(e) => write!(f, "{e}"),
            LoadError::Schema { found } => {
                let [a, b] = ACCEPTED_SCHEMAS;
                match found {
                    // The name is the document's own text.
                    Some(_) => write!(f, "the schema is neither {a:?} nor {b:?}"),
                    None => write!(f, "no schema; expected {a:?} or {b:?}"),
                }
            }
            LoadError::Rules(e) => write!(f, "{e}"),
            LoadError::Screen(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for LoadError {}

/// Read a program's `schema` and build the backend it names: a rules
/// backend for `rustev.rules/1`, a screen backend for
/// `rustev.screen-rules/1` (spec 078, 3.6.2). Any other schema is refused,
/// naming both.
pub fn load(bytes: &[u8]) -> Result<LoadedBackend, LoadError> {
    let doc: Json = parse_bounded(bytes, &DESCRIPTOR_V1)
        .map_err(|e| LoadError::Document(DocumentError::Parse(e)))?;
    match doc.get("schema").and_then(Json::as_str) {
        Some(program::SCHEMA) => RulesBackend::from_bytes(bytes)
            .map(LoadedBackend::Rules)
            .map_err(LoadError::Rules),
        Some(screen::SCHEMA) => ScreenRulesBackend::from_bytes(bytes)
            .map(LoadedBackend::Screen)
            .map_err(LoadError::Screen),
        other => Err(LoadError::Schema {
            found: other.map(str::to_owned),
        }),
    }
}

impl LoadedBackend {
    fn inner(&self) -> &dyn DecisionBackend {
        match self {
            LoadedBackend::Rules(b) => b,
            LoadedBackend::Screen(b) => b,
        }
    }
}

impl DecisionBackend for LoadedBackend {
    fn descriptor(&self) -> &BackendDescriptor {
        self.inner().descriptor()
    }

    fn cost_model(&self) -> CostModel {
        self.inner().cost_model()
    }

    fn cost_bound(&self, projection: &[u8]) -> CostBound {
        self.inner().cost_bound(projection)
    }

    fn infer<'a>(&'a self, call: AttemptCall<'a>) -> BoxFuture<'a, AttemptReport> {
        self.inner().infer(call)
    }
}
