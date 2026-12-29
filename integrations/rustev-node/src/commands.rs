//! The pure commands through `rustev-surface` (spec 027, 3.1.1): the same
//! code the CLI and the WebAssembly package call, on an in-memory host.
//! Arguments come as the command's JSON object; inputs by name. Unlike the
//! WebAssembly package, the native binding reads rules programs (it links
//! the rules backend, 3.3.2).

use std::collections::{BTreeMap, HashMap};

use napi::Result;
use napi::bindgen_prelude::{FnArgs, Uint8Array};
use rustev_contract::scope::Scope;
use rustev_contract::time::Timestamp;
use rustev_core::seams::DecisionBackend;
use rustev_eval::replay::ReplayConfig;
use rustev_eval::resolve::{Resolution, Resolver};
use rustev_surface::calibrate::{FitArgs, QualifyArgs};
use rustev_surface::deps::DepArgs;
use rustev_surface::eval::{EvalArgs, split_named};
use rustev_surface::host::Memory;
use rustev_surface::plan::CompileArgs;
use serde_json::Value as Json;

use crate::CommandResult;
use crate::errors::fail;

pub(crate) fn usage(detail: impl Into<String>) -> napi::Error {
    fail("InvalidDocument", "invalid_document", detail.into())
}

pub(crate) fn s<'a>(a: &'a Json, k: &str) -> Result<&'a str> {
    a[k].as_str()
        .ok_or_else(|| usage(format!("{k} must be a string")))
}

fn opt(a: &Json, k: &str) -> Option<String> {
    a[k].as_str().map(str::to_string)
}

fn list(a: &Json, k: &str) -> Result<Vec<String>> {
    match &a[k] {
        Json::Null => Ok(vec![]),
        Json::Array(v) => v
            .iter()
            .map(|x| {
                x.as_str()
                    .map(str::to_string)
                    .ok_or_else(|| usage(format!("{k} must list strings")))
            })
            .collect(),
        _ => Err(usage(format!("{k} must be a list"))),
    }
}

/// A JavaScript number arrives as a float: an integral, non-negative one up
/// to 2^53 is the integer it names.
pub(crate) fn ms(a: &Json, k: &str) -> Result<Option<u64>> {
    match &a[k] {
        Json::Null => Ok(None),
        v => v
            .as_u64()
            .or_else(|| {
                v.as_f64()
                    .filter(|f| f.fract() == 0.0 && (0.0..=9_007_199_254_740_991.0).contains(f))
                    .map(|f| f as u64)
            })
            .map(Some)
            .ok_or_else(|| usage(format!("{k} must be a non-negative integer"))),
    }
}

/// External items from inputs named `<store>/<reference>`.
struct Store<'a> {
    files: &'a BTreeMap<String, Vec<u8>>,
    store: Option<String>,
}

impl Resolver for Store<'_> {
    fn resolve(&self, reference: &str, max_bytes: usize) -> Resolution {
        let Some(dir) = &self.store else {
            return Resolution::Inaccessible;
        };
        match self.files.get(&format!("{dir}/{reference}")) {
            Some(b) => Resolution::Bytes(b[..b.len().min(max_bytes.saturating_add(1))].to_vec()),
            None => Resolution::Missing,
        }
    }
}

pub(crate) fn replay_config(a: &Json) -> Result<ReplayConfig> {
    let scope: Scope = serde_json::from_value(a["scope"].clone()).map_err(|e| {
        usage(format!(
            "scope: {}",
            rustev_contract::bounded::refusal_text(&e)
        ))
    })?;
    let now = ms(a, "nowMs")?.ok_or_else(|| usage("nowMs is required"))?;
    let now = i64::try_from(now)
        .ok()
        .and_then(|n| Timestamp::from_ms(n).ok())
        .ok_or_else(|| usage("nowMs is out of range"))?;
    Ok(ReplayConfig {
        scope,
        now_ms: now,
        host_cap_ms: ms(a, "hostCapMs")?,
    })
}

pub(crate) fn rules_hook(
    _: &str,
    bytes: &[u8],
) -> std::result::Result<rustev_contract::descriptor::BackendDescriptor, String> {
    // Spec 078 3.6.3: a rules or a screen program.
    rustev_backend_rules::load(bytes)
        .map(|b| b.descriptor().clone())
        .map_err(|e| e.to_string())
}

pub fn run(name: &str, inputs: BTreeMap<String, Vec<u8>>, a: &Json) -> Result<CommandResult> {
    if matches!(name, "check" | "compile" | "profileCheck" | "planDiff") {
        return crate::profile::command(name, inputs, a);
    }
    let host = Memory::new(inputs);
    let descriptors = list(a, "descriptors")?;
    let rules = list(a, "rules")?;
    let calibrations = list(a, "calibrations")?;
    let deps = DepArgs {
        descriptors: &descriptors,
        rules: &rules,
        calibrations: &calibrations,
        ..Default::default()
    };
    let store = Store {
        files: host.inputs(),
        store: opt(a, "store"),
    };
    let mut hook = rules_hook;
    let r = match name {
        "check" | "compile" => {
            let args = CompileArgs {
                definition: s(a, "definition")?,
                deps,
                execution: a["execution"].as_str(),
            };
            if name == "check" {
                rustev_surface::plan::check("plan check", &host, args, &mut hook)
            } else {
                rustev_surface::plan::compile_cmd(
                    "plan compile",
                    &host,
                    args,
                    &mut hook,
                    s(a, "out")?,
                )
            }
        }
        "show" => rustev_surface::plan::show("plan show", &host, s(a, "plan")?, deps, &mut hook),
        "replay" => {
            let config = replay_config(a)?;
            rustev_surface::replay::replay("replay", &host, s(a, "bundle")?, &store, &config)
        }
        // Spec 063, 3.9: `eval` with `repeatConfig` and the repeatability
        // commands, through the renderings the CLI calls.
        "eval" if repeat::requested(a)? => repeat::run(name, &host, a, deps, &store, &mut hook)?,
        "evalCandidates"
        | "baselineRecord"
        | "evalReproducibility"
        | "evalDiff"
        | "gateSelect"
        | "evalRepeatImport" => repeat::run(name, &host, a, deps, &store, &mut hook)?,
        "eval" | "evalViews" => {
            let split = split_named(s(a, "split")?).ok_or_else(|| usage("split"))?;
            let config = replay_config(a)?;
            let args = EvalArgs {
                split,
                replay: &config,
                out: s(a, "out")?,
                dataset: s(a, "dataset")?,
                config: s(a, "config")?,
                adapter: s(a, "adapter")?,
                bundles: s(a, "bundles")?,
                candidate_plan: a["candidatePlan"].as_str(),
                deps,
            };
            // Spec 041, 3.9.2 and 3.10: `scores` names the inputs holding a
            // version 3 configuration's scores documents; the surface
            // checks them as the CLI's `--scores`.
            let scores = list(a, "scores")?;
            if name == "evalViews" {
                if !scores.is_empty() {
                    return Err(usage("evalViews takes no scores"));
                }
                rustev_surface::eval::views("eval views", &host, args, &store, &mut hook)
            } else {
                rustev_surface::eval::eval_scored("eval", &host, args, &scores, &store, &mut hook)
            }
        }
        "gate" => rustev_surface::eval::gate(
            "gate",
            &host,
            s(a, "baseline")?,
            s(a, "candidate")?,
            s(a, "gate")?,
        ),
        "calibrateFit" => {
            let config = replay_config(a)?;
            rustev_surface::calibrate::fit(
                "calibrate fit",
                &host,
                FitArgs {
                    replay: &config,
                    out: s(a, "out")?,
                    dataset: s(a, "dataset")?,
                    config: s(a, "config")?,
                    bundles: s(a, "bundles")?,
                    step: s(a, "step")?,
                },
                &store,
            )
        }
        "calibrateQualify" => rustev_surface::calibrate::qualify_cmd(
            "calibrate qualify",
            &host,
            QualifyArgs {
                split: split_named(s(a, "split")?).ok_or_else(|| usage("split"))?,
                calibration: s(a, "calibration")?,
                fit: a["fit"].as_str(),
                dataset: s(a, "dataset")?,
            },
        ),
        other => return Err(usage(format!("no command {other:?}"))),
    };
    let done = r.unwrap_or_else(|d| d);
    let artifacts: HashMap<String, Uint8Array> = host
        .into_outputs()
        .into_iter()
        .map(|(k, v)| (k, Uint8Array::new(v)))
        .collect();
    Ok(CommandResult {
        code: u32::from(done.code),
        out: Uint8Array::new(done.out.bytes()),
        artifacts,
    })
}

// napi registration is absent in lib tests; these private-module exports have
// no Rust caller there. Keep the allowances limited to that configuration.
/// A synchronous host resolver, called only while explaining retained bundles.
#[cfg_attr(test, allow(dead_code))]
type ResolveCallback<'a> =
    napi::bindgen_prelude::Function<'a, FnArgs<(String, u32)>, Option<Uint8Array>>;
#[cfg_attr(test, allow(dead_code))]
struct ExplainResolver<'a>(ResolveCallback<'a>);
impl Resolver for ExplainResolver<'_> {
    fn resolve(&self, reference: &str, max_bytes: usize) -> Resolution {
        // `maxBytes` is a hint to the host and saturates rather than wraps;
        // the guard below compares the returned length with `max_bytes` as a
        // `usize`, so the bound itself is never truncated.
        let hint = u32::try_from(max_bytes).unwrap_or(u32::MAX);
        match self.0.call((reference.into(), hint).into()) {
            // Up to `max_bytes` plus one byte is passed on on purpose: the
            // library classes an item past its budget as `oversized`, exactly
            // as for the CLI's store, which reads one byte past the maximum
            // (the WebAssembly resolver does the same); anything longer is
            // inaccessible.
            Ok(Some(bytes)) if bytes.len() <= max_bytes.saturating_add(1) => {
                Resolution::Bytes(bytes.to_vec())
            }
            Ok(None) => Resolution::Missing,
            _ => Resolution::Inaccessible,
        }
    }
}

#[cfg_attr(test, allow(dead_code))]
#[napi_derive::napi(object)]
pub struct ExplainResult {
    pub explanation: Uint8Array,
    pub markdown: String,
}

#[cfg_attr(test, allow(dead_code))]
#[napi_derive::napi]
pub fn explain(
    inputs: HashMap<String, Uint8Array>,
    args: Json,
    resolve: Option<ResolveCallback<'_>>,
) -> Result<ExplainResult> {
    crate::errors::guard(|| {
        let files = inputs.into_iter().map(|(k, v)| (k, v.to_vec())).collect();
        let resolver = resolve.map(ExplainResolver);
        let result = rustev_surface::explain::explain(
            &files,
            &args,
            resolver.as_ref().map(|r| r as &dyn Resolver),
        )
        .map_err(|e| {
            fail(
                "InvalidInput",
                e.code.as_str(),
                serde_json::json!({"subject": e.subject, "detail": e.detail}),
            )
        })?;
        Ok(ExplainResult {
            explanation: Uint8Array::new(result.explanation),
            markdown: result.markdown,
        })
    })
}

// Additive visibility bridge for the profile command renderer.
pub(crate) fn profile_rules_hook(
    name: &str,
    bytes: &[u8],
) -> std::result::Result<rustev_contract::descriptor::BackendDescriptor, String> {
    rules_hook(name, bytes)
}

// Spec 063, 3.9: the repeatability commands, a child of this module (for
// its argument helpers) kept in `src/` with the binding's other files.
#[path = "repeat.rs"]
mod repeat;

#[cfg(test)]
mod tests {
    use rustev_contract::descriptor::OutputKind;

    /// Spec 078 3.6.3: `command`'s rules input loads a screen program and
    /// refuses any other schema naming both.
    #[test]
    fn rules_input_loads_a_screen_program() {
        let mut p = serde_json::json!({
            "schema": "rustev.screen-rules/1", "backend_id": "copy-screen",
            "policy_version": "synthetic/1", "limits": { "max_text_bytes": 64 },
            "cost": { "units_per_call": 0 }, "case": "exact",
            "rules": [{ "id": "budget.claim", "fields": "all", "any": [
                { "anchor": "none", "boundary": "word", "atoms": [{ "text": "cheapest" }] }] }]
        });
        let d = super::rules_hook("screen", p.to_string().as_bytes()).unwrap();
        assert_eq!(d.operations[0].output, OutputKind::Screen);
        p["schema"] = "rustev.extract-rules/1".into();
        let e = super::rules_hook("screen", p.to_string().as_bytes()).unwrap_err();
        assert!(e.contains("rustev.rules/1") && e.contains("rustev.screen-rules/1"));
    }
}
