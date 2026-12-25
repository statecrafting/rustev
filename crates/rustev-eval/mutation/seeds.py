"""Seeded defects in replay, comparison, capture, metrics and fitting (spec
004, acceptance: a bounded negative control).

Each seed rewrites exact text in a copy of the workspace, must still compile,
and must make the named packages' tests fail. The script exits non-zero if a
seed's anchor is missing (the seed would silently do nothing), if a seed does
not compile, if the tests pass with the defect in place, or if the tests do
not finish: a timeout is inconclusive, not a detection. The working tree is
never modified.
"""

import argparse
import json
import os
import shutil
import signal
import subprocess
import sys
import tempfile
import threading
import time

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", "..", ".."))
E = "crates/rustev-eval/src/"
C = "crates/rustev-core/src/"
R = "crates/rustev-runtime/src/"
EVAL = ["rustev-eval"]
# Spec 004, section 6: every one needs at least one detected seed.
REQUIRED = [
    "capture completeness",
    "denominator accounting",
    "expiry",
    "fallback identity",
    "output equivalence",
    "scope isolation",
    "split leakage",
    "unusable bundles",
    "adapter rules",
]
# Seeds another spec's acceptance runs under its own filter: spec 023's
# (labelled "spec 023"), spec 026's (`live-comparison`) and spec 029's. The
# unfiltered run, spec 004's negative control, leaves them out rather than
# run them a second time in CI; `seeds.sh "spec 023"`, `live-comparison` and
# `"spec 029"` still run and require every one. A spec whose acceptance
# starts filtering its own seeds joins this list.
OWN_RUNS = ("spec 023", "live-comparison", "spec 029", "spec 040", "spec 035", "spec 036", "spec 037", "spec 041", "spec 061", "spec 064", "spec 065", "spec 066", "spec 074")
# CI splits the unfiltered run over parallel jobs: `<part>/<parts>`, set by
# scripts/acceptance/verify.py, which requires every part to run. A filtered
# run ignores it, and without it every seed runs.
SHARD_ENV = "RUSTEV_SEED_SHARD"
# Generous: a new test binary can wait on the OS before it starts.
TEST_TIMEOUT_S = 1800

# (category, name, file, old, new, packages)
SEEDS = [
    (
        "adapter rules",
        "the rules digest is left out of the configuration identity (spec 014)",
        E + "config.rs",
        '#[serde(default, skip_serializing_if = "Option::is_none")]\n    pub rules',
        "#[serde(default, skip_serializing)]\n    pub rules",
        EVAL,
    ),
    (
        "adapter rules",
        "the adapter-mismatch check ignores the rules (spec 014)",
        E + "report.rs",
        ".is_some_and(|r| *r != inputs.adapter.rules())",
        ".is_some_and(|_| false)",
        EVAL,
    ),
    (
        "adapter rules",
        "a gate passes over one side's unbound rules (spec 014)",
        E + "report.rs",
        "        baseline.config.bound_rules(),\n        candidate.config.bound_rules(),\n    ) {",
        "        baseline.config.bound_rules().or(candidate.config.bound_rules()),\n        candidate.config.bound_rules().or(baseline.config.bound_rules()),\n    ) {",
        EVAL,
    ),
    (
        "unusable bundles",
        "a load failure is reported as bundle-missing (spec 015)",
        E + "report.rs",
        "Some(BundleInput::Failed(f)) => return incomparable(None, f.kind.code()),",
        'Some(BundleInput::Failed(_)) => return incomparable(None, "bundle-missing"),',
        EVAL,
    ),
    (
        "unusable bundles",
        "an unusable bundle leaves the coverage denominator (spec 015)",
        E + "report.rs",
        "let results: Vec<CaseResult<'_>> = cases.iter().map(|c| inputs.case(c)).collect();",
        "let results: Vec<CaseResult<'_>> = cases.iter().map(|c| inputs.case(c)).filter(|r| !matches!(&r.status, Status::Incomparable(c) if c.starts_with(\"bundle-\") && c != \"bundle-missing\")).collect();",
        EVAL,
    ),
    (
        "unusable bundles",
        "an unusable bundle is counted as comparable (spec 015)",
        E + "report.rs",
        "            Status::Incomparable(code) => {\n",
        "            Status::Incomparable(code) => {\n                if code.starts_with(\"bundle-c\") {\n                    comparable += 1;\n                }\n",
        EVAL,
    ),
    (
        "scope isolation",
        "only the tenant is compared",
        E + "replay.rs",
        "if config.scope != bundle.scope {",
        "if config.scope.tenant() != bundle.scope.tenant() {",
        EVAL,
    ),
    (
        "scope isolation",
        "request identity leaves out the scope",
        C + "evaluate.rs",
        "            scope: scope.clone(),\n            backend_id: backend_id.clone(),",
        "            scope: ReplayScope::tenant_only(\n                rustev_contract::scope::Handle::new(\"x\").unwrap(),\n                rustev_contract::scope::Handle::new(\"x\").unwrap(),\n            ),\n            backend_id: backend_id.clone(),",
        ["rustev-core"] + EVAL,
    ),
    (
        "expiry",
        "an item is live at its expiry",
        E + "resolve.rs",
        "if now >= item.retention.expires_at() {",
        "if now > item.retention.expires_at() {",
        EVAL,
    ),
    (
        "expiry",
        "erasure outranks expiry",
        E + "resolve.rs",
        "    if now >= item.retention.expires_at() {\n        return unavailable(Availability::Expired);\n    }\n    let bytes = match &item.retention {",
        "    let expired = now >= item.retention.expires_at();\n    let bytes = match &item.retention {\n        _ if expired && !matches!(item.retention, Retention::External { .. }) => {\n            return unavailable(Availability::Expired);\n        }",
        EVAL,
    ),
    (
        "output equivalence",
        "disagreeing duplicates are reused",
        E + "compare.rs",
        "            Some(_) => return false,",
        "            Some(_) => {}",
        EVAL,
    ),
    (
        "output equivalence",
        "a historical failure is treated as a mismatch",
        E + "compare.rs",
        "return Err(if retained.is_some_and(|v| !v.is_empty()) {",
        "return Err(if false && retained.is_some_and(|v| !v.is_empty()) {",
        EVAL,
    ),
    (
        "fallback identity",
        "a fallback is identified as the primary",
        C + "evaluate.rs",
        "let (backend_id, artifact, descriptor) = if target == 0 {",
        "let (backend_id, artifact, descriptor) = if target <= 1 {",
        ["rustev-core"] + EVAL,
    ),
    (
        "fallback identity",
        "an output's artifact is not checked against its target",
        E + "replay.rs",
        "                    || bound.as_ref() != Some(&o.artifact)\n",
        "",
        EVAL,
    ),
    (
        "capture completeness",
        "a partial capture replays",
        E + "replay.rs",
        "if bundle.capture != CaptureStatus::Complete {",
        "if bundle.capture == CaptureStatus::Disabled {",
        EVAL,
    ),
    (
        "capture completeness",
        "a missing supply is ignored",
        E + "replay.rs",
        "    if let Some(p) = ev.pending().first() {",
        "    if let Some(p) = ev.pending().first().filter(|_| false) {",
        EVAL,
    ),
    (
        "capture completeness",
        "an overrun under cancellation is reported cancelled",
        R + "capture.rs",
        "        let status = if self.exceeded {\n            CaptureStatus::LimitExceeded\n        } else if cancelled {\n            CaptureStatus::Cancelled",
        "        let status = if cancelled {\n            CaptureStatus::Cancelled\n        } else if self.exceeded {\n            CaptureStatus::LimitExceeded",
        ["rustev-runtime"],
    ),
    (
        "denominator accounting",
        "a zero denominator measures zero",
        E + "metrics.rs",
        "        if den == 0 {\n            Measure::Unknown {",
        "        if den == 0 && num > 0 {\n            Measure::Unknown {",
        EVAL,
    ),
    (
        "denominator accounting",
        "abstentions leave the acceptance denominator",
        E + "report.rs",
        "            numerator: proposals,\n            denominator: comparable,",
        "            numerator: proposals,\n            denominator: proposals,",
        EVAL,
    ),
    (
        "denominator accounting",
        "unlabeled proposals count as correct",
        E + "report.rs",
        "                            None => bump(&mut unlabeled, \"unlabeled\"),",
        "                            None => {\n                                labeled += 1;\n                                bump(&mut unlabeled, \"unlabeled\");\n                            }",
        EVAL,
    ),
    (
        "split leakage",
        "a source repeated across splits is accepted",
        E + "dataset.rs",
        "Some(s) if *s != c.split => {",
        "Some(s) if false && *s != c.split => {",
        EVAL,
    ),
    (
        "split leakage",
        "an artifact qualifies on its own fitting split",
        E + "fit.rs",
        "    if same_dataset && split == fit.split {",
        "    if false && same_dataset && split == fit.split {",
        EVAL,
    ),
    # Spec 026, 3.8: live comparison (not a spec 004 category).
    (
        "live-comparison",
        "a changed live result is reported as agreement",
        E + "live.rs",
        """                ResultChange::Unchanged => ComparisonOutcome::Agreement,
                _ => ComparisonOutcome::LiveDiverged,""",
        """                _ => ComparisonOutcome::Agreement,""",
        EVAL,
    ),
    (
        "live-comparison",
        "a bundle other than the linked one is compared",
        E + "live.rs",
        "if HistoricalLink::of(case.bundle).ok().as_ref() != Some(link) {",
        "if false {",
        EVAL,
    ),
    (
        "qualification refusals",
        "a synthetic manifest is admitted (spec 023, I-1)",
        E + "dataset.rs",
        "    if matches!(manifest.provenance, DatasetProvenance::Synthetic { .. }) {",
        "    if false && matches!(manifest.provenance, DatasetProvenance::Synthetic { .. }) {",
        EVAL,
    ),
    (
        "qualification refusals",
        "labels from the model under test are admitted (spec 023, 5 row 2)",
        E + "dataset.rs",
        "                && m.related(s)",
        "                && false && m.related(s)",
        EVAL,
    ),
    (
        "qualification refusals",
        "a claim cites another admission (spec 023, 5 row 1)",
        E + "report.rs",
        "    if &r.dataset != admitted.dataset() || &r.admission != admitted.id() {\n"
        "        return Err(ClaimError::NotAdmitted);",
        "    if false {\n        return Err(ClaimError::NotAdmitted);",
        EVAL,
    ),
    (
        "qualification refusals",
        "a calibration without lineage or fitted on the final test freezes (spec 023, 5 row 3)",
        E + "report.rs",
        "=> return Err(void(reason)),",
        "=> drop(reason),",
        EVAL,
    ),
    (
        "qualification refusals",
        "a report under a changed configuration is measured (spec 023, 5 row 4)",
        E + "report.rs",
        "        if e.report.evaluator_config != r.config {",
        "        if false && e.report.evaluator_config != r.config {",
        EVAL,
    ),
    (
        "qualification refusals",
        "a slice below its minimum is a figure (spec 023, 5 row 5)",
        E + "report.rs",
        "            if (members.len() as u64) < min {",
        "            if false && (members.len() as u64) < min {",
        EVAL,
    ),
    (
        "qualification refusals",
        "a claim names another population (spec 023, 5 row 6)",
        E + "report.rs",
        "    if request.population != a.population.id {",
        "    if false && request.population != a.population.id {",
        EVAL,
    ),
    (
        "qualification refusals",
        "exposed cases stay in the headline (spec 023, 3.2.1)",
        E + "report.rs",
        "final_test.difference(&exposed).copied().collect();",
        "final_test.iter().copied().collect();",
        EVAL,
    ),
]

# Spec 029 Acceptance: one seed for each required library defect.
SEEDS += [
    (
        "spec 029",
        'nearest-rank quantile off by one',
        E + 'repeat_stats.rs',
        'Figure::Known(samples[rank - 1])',
        'Figure::Known(samples[rank.min(samples.len() - 1)])',
        EVAL,
    ),
    (
        "spec 029",
        'undefined resample dropped',
        E + 'repeat_stats.rs',
        'Figure::Unknown { .. } => undefined[m] += 1,',
        'Figure::Unknown { .. } => {},',
        EVAL,
    ),
    (
        "spec 029",
        'unknown band treated as zero',
        E + 'selection.rs',
        'BandDoc::Unknown(r) => Err(format!("{} band: {r}", m.name)),',
        'BandDoc::Unknown(_) => Ok(0.0),',
        EVAL,
    ),
    (
        "spec 029",
        'unknown selection qualifies',
        E + 'selection.rs',
        '        Verdict::Unknown { clause }',
        '        { let _ = clause; Verdict::Qualifies }',
        EVAL,
    ),
    (
        "spec 029",
        'diff uses only baseline band',
        E + 'diff.rs',
        'DiffBool::Value(d.abs() <= b.max(*r))',
        'DiffBool::Value(d.abs() <= *b)',
        EVAL,
    ),
    (
        "spec 029",
        'held-out count off by one',
        E + 'holdout.rs',
        'count: count(&|e| e.lineage == new.lineage),',
        'count: count(&|e| e.lineage == new.lineage) - 1,',
        EVAL,
    ),
    (
        "spec 029",
        'historical latency counted as candidate',
        E + 'repeat.rs',
        '        Observation::Historical',
        '        Observation::Candidate',
        EVAL,
    ),
    (
        "spec 029",
        'ledger chain not checked',
        E + 'holdout.rs',
        'if e.prev != prev {',
        'if false && e.prev != prev {',
        EVAL,
    ),
]


# Spec 040: explanation acceptance defects.
SEEDS += [
    ("spec 040", 'explain040-first-reason', E + 'explain/excluded.rs', 'let first = v["reasons"].as_array().and_then(|a| a.first());', 'let first = v["reasons"].as_array().and_then(|a| a.last());', EVAL),
    ("spec 040", 'explain040-tie-descending', E + 'explain/order.rs', 'a.as_bytes() < c.as_bytes()', 'a.as_bytes() > c.as_bytes()', EVAL),
    ("spec 040", 'explain040-judgment-exact', E + 'explain/facts.rs', '                class,\n                bound: DerivationBound::Judgment,', '                class: { let _ = class; Derivation::ExactDerived },\n                bound: DerivationBound::Judgment,', EVAL),
    ("spec 040", 'explain040-unknown-zero', E + 'explain/models.rs', 'group.unknown.checked_add(1)', 'group.unknown.checked_add(0)', EVAL),
    ("spec 040", 'explain040-observation-first', E + 'explain/diff.rs', 'Claim::ObservationDifference => self.observations.push(id),', 'Claim::ObservationDifference => { self.why = Some(Divergence::OutcomeChanged); self.differences.insert(0, id); self.total += 1; },', EVAL),
    ("spec 040", 'explain040-withheld-rendered', E + 'explain/render.rs', 'Availability::NotAvailable(u) => unavailable(u),', 'Availability::NotAvailable(u) => { let _ = u; json(&f.value) },', EVAL),
    ("spec 040", 'explain040-plan-mismatch', E + 'explain/evidence.rs', 'if record.as_ref().is_some_and(|r| r.plan_id != id) {', 'if false && record.as_ref().is_some_and(|r| r.plan_id != id) {', EVAL),
]


# Spec 035: screening acceptance defects, run by the affected crates' tests.
SEEDS += [
    ("spec 035", "unavailable treated as pass", C + "evaluate.rs",
     """Err(reason) => (
                ScreenVerdict::Unavailable {
                    reason: reason.clone(),
                },
                vec![],
                match entry.on_unavailable {
                    OnUnavailable::FailClosed => ScreenConsequence::FailClosed,
                    OnUnavailable::SkipGeneration => ScreenConsequence::SkipGeneration,
                    OnUnavailable::FailOpen => ScreenConsequence::FailOpen,
                },
            ),""",
     "Err(_) => (ScreenVerdict::Pass, vec![], ScreenConsequence::None),",
     ["rustev-core"]),
    ("spec 035", "withheld marker omitted so text leaks", C + "evaluate.rs",
     "return rustev_contract::screening::withheld_screen_blocked();",
     "return self.value.clone();", ["rustev-core"]),
    ("spec 035", "per_item request batched", R + "driver.rs",
     ".any(|op| op.isolation == Some(Isolation::PerItem))",
     ".any(|op| op.isolation == Some(Isolation::PerItem) && false)",
     ["rustev-runtime"]),
    ("spec 035", "scope dropped from cache key", R + "optimization.rs",
     "part(&mut material, p.principal);", "part(&mut material, b\"\");",
     ["rustev-runtime"]),
    ("spec 035", "caller override allowed on third-party text", C + "actionable.rs",
     "if o.to == Party::Caller {", "if false && o.to == Party::Caller {",
     ["rustev-core"]),
    ("spec 035", "refusal evaluated after handlers", C + "evaluate.rs",
     "let (outcome, reads, trace, site, handler) = if !self.screen_refusals.is_empty() {",
     "let (outcome, reads, trace, site, handler) = if !self.screen_refusals.is_empty() && !matches!(policy::evaluate(&compiled.plan.definition.policy, &self).outcome, Outcome::Propose { .. } | Outcome::Escalate { .. }) {",
     ["rustev-core"]),
    ("spec 035", "units counted from characters instead of UTF-8 bytes", R + "driver.rs",
     ".map(|s| s.len() as u64)", ".map(|s| s.chars().count() as u64)",
     ["rustev-runtime"]),
]


# Spec 066, Acceptance: the five segment ancestry seeds, each detected by
# rustev-core's tests (tests/segment_ancestry.rs).
SEEDS += [
    (
        "spec 066",
        "a byte prefix accepted without the separator check",
        C + "expr.rs",
        ".is_some_and(|suffix| suffix.first() == Some(&sep)))",
        ".is_some_and(|suffix| !suffix.is_empty()))",
        ["rustev-core"],
    ),
    (
        "spec 066",
        "an empty segment evaluated as false",
        C + "expr.rs",
        'return Err(Fault::Invalid(format!("under {name} has an empty segment")));',
        "{ let _ = name; return Ok(false); }",
        ["rustev-core"],
    ),
    (
        "spec 066",
        "equal operands true",
        C + "expr.rs",
        ".is_some_and(|suffix| suffix.first() == Some(&sep)))",
        ".is_some_and(|suffix| suffix.is_empty() || suffix.first() == Some(&sep)))",
        ["rustev-core"],
    ),
    (
        "spec 066",
        "an unresolved operand evaluated as false",
        # An exact step's unresolved operands fail it before the predicate
        # runs, so the seed turns that failure into false for compare steps.
        C + "evaluate.rs",
        "let result = match unresolved {\n                            Some(u) => Err(u),",
        "let result = match unresolved {\n                            Some(u) if !matches!(args, OpArgs::Compare(_)) => Err(u),\n                            Some(_) => Ok(Value::Bool(false)),",
        ["rustev-core"],
    ),
    (
        "spec 066",
        "ASCII case folded",
        C + "expr.rs",
        "            Ok(value\n                .as_bytes()\n                .strip_prefix(ancestor.as_bytes())",
        "            Ok(value\n                .to_ascii_lowercase()\n                .as_bytes()\n                .strip_prefix(ancestor.to_ascii_lowercase().as_bytes())",
        ["rustev-core"],
    ),
]

# Spec 036: each seed runs the crate that owns the affected acceptance.
SEEDS += [
    (
        'spec 036',
        'a protected field patched',
        'crates/rustev-core/src/acquisition.rs',
        'if w.groups[g].iter().any(|f| t.request_patch.contains_key(f)) {',
        'if false && w.groups[g].iter().any(|f| t.request_patch.contains_key(f)) {',
        ['rustev-core'],
    ),
    (
        'spec 036',
        'a skipped value treated as empty',
        'crates/rustev-core/src/acquisition_eval.rs',
        'self.skipped.insert(id.into(), guard.clone());',
        'self.exact.insert(id.into(), Ok(Value::List(vec![])));',
        ['rustev-core'],
    ),
    (
        'spec 036',
        'a retry on denied',
        'crates/rustev-runtime/src/acquisition.rs',
        """AcquisitionAttemptEnd::Denied => (
                None,""",
        """AcquisitionAttemptEnd::Denied => (
                Some(FailureClass::Transient),""",
        ['rustev-runtime'],
    ),
    (
        'spec 036',
        'a truncation without notice',
        'crates/rustev-core/src/widening_eval.rs',
        'if s.evidence.truncated > 0 {',
        'if false && s.evidence.truncated > 0 {',
        ['rustev-core'],
    ),
    (
        'spec 036',
        'tier order reversed',
        'crates/rustev-core/src/widening_eval.rs',
        'decl: decl.clone(),',
        'decl: { let mut reversed = decl.clone(); reversed.tiers.reverse(); reversed },',
        ['rustev-core'],
    ),
    (
        'spec 036',
        'an uncaptured page dispatched in replay',
        'crates/rustev-eval/src/acquisition_replay.rs',
        """        ev.supply_acquisition_failure(
            &p.step,
            p.tier_index,
            p.page_index,
            Unresolved::MissingEvidence {
                fields: vec![p.step.clone()],
            },
        )""",
        """        // Seed only: an offline miss incorrectly dispatches to a synthetic source.
        // This source does no I/O; dispatch itself violates replay's contract.
        use rustev_core::seams::*;
        struct Fallback;
        impl AcquisitionSource for Fallback {
            fn descriptor(&self) -> &rustev_contract::source::SourceDescriptor {
                unreachable!("the seed dispatches directly")
            }
            fn cost_bound(&self, _: &rustev_contract::acquisition::AcquisitionRequest)
                -> rustev_contract::run::CostBound {
                rustev_contract::run::CostBound::Bounded { max_units: 0 }
            }
            fn acquire<'a>(&'a self, call: AcquireCall<'a>) -> BoxFuture<'a, AcquireReport> {
                Box::pin(async move { AcquireReport {
                    result: Ok(serde_json::to_vec(&serde_json::json!({
                        "schema":"rustev.acquisition-page/1", "request":call.request_id,
                        "as_of_ms":0, "items":[], "next":"none"
                    })).unwrap()),
                    charge: rustev_contract::run::Charge::Observed { units: 0 },
                    cancel: CancelAck::NotRequested,
                } })
            }
        }
        let cx = CallContext {
            remaining_ms: rustev_contract::time::DurationMs(1),
            trace_id: "seed".into(), principal_handle: vec![],
        };
        let source = Fallback;
        let mut work = source.acquire(AcquireCall {
            operation: &p.request.operation, request: &p.request, request_id: &p.request_id,
            attempt_id: "seed", cancel: CancelSignal::new(), cx: &cx,
        });
        let mut task = std::task::Context::from_waker(std::task::Waker::noop());
        let std::task::Poll::Ready(report) = work.as_mut().poll(&mut task) else { unreachable!() };
        drop(work);
        ev.supply_page(&p.step, p.tier_index, p.page_index, &report.result.unwrap())""",
        ['rustev-eval'],
    ),
]

# Spec 037 Acceptance: run in the harness of the affected crate.
SEEDS += [
    (
        "spec 037",
        'generation input screening skipped',
        'crates/rustev-core/src/generation_eval.rs',
        '                                complete(item, reason);',
        '                                let _ = reason;',
        ['rustev-core', 'rustev-runtime'],
    ),
    (
        "spec 037",
        'missing required backstop accepted',
        'crates/rustev-core/src/generation.rs',
        'if f.required && !g.backstop.fields.contains_key(&f.name) {',
        'if false && f.required && !g.backstop.fields.contains_key(&f.name) {',
        ['rustev-core'],
    ),
    (
        "spec 037",
        'model-derived backstop path accepted',
        'crates/rustev-core/src/template/check.rs',
        '_ => Err(Error::NotExact(p.into())),',
        '_ => Ok(()),',
        ['rustev-core'],
    ),
    (
        "spec 037",
        'generated value readable by a rule',
        'crates/rustev-core/src/generation.rs',
        'return Err(error(C::ModelOutputFlow, "policy", r));',
        'let _ = r;',
        ['rustev-core'],
    ),
    (
        "spec 037",
        'origin dropped on cache hit',
        'crates/rustev-core/src/generation_eval.rs',
        'field.source = TextSource::ServedFromCache {',
        'field.origin = FieldOrigin::Generated;\n                    field.source = TextSource::ServedFromCache {',
        ['rustev-runtime'],
    ),
    (
        "spec 037",
        'repair overwrites a valid field',
        'crates/rustev-core/src/generation_eval.rs',
        'if item.result.generated.contains_key(&field.name) {',
        'if false && item.result.generated.contains_key(&field.name) {',
        ['rustev-core'],
    ),
    (
        "spec 037",
        'superseded event missing',
        'crates/rustev-runtime/src/generation.rs',
        'if !same {',
        'if false && !same {',
        ['rustev-runtime'],
    ),
    (
        "spec 037",
        'carried mutation not restored',
        'crates/rustev-core/src/generation_eval.rs',
        'item.context = source.result.context.clone();',
        'let _ = &source.result.context;',
        ['rustev-core'],
    ),
    (
        "spec 037",
        'retries exhausted and backend unavailable swapped',
        'crates/rustev-core/src/generation_eval.rs',
        'Unresolved::BackendUnavailable { .. } if attempts >= 2 => TextReason::RetriesExhausted,\n        Unresolved::BackendUnavailable { .. } => TextReason::BackendUnavailable,',
        'Unresolved::BackendUnavailable { .. } if attempts >= 2 => TextReason::BackendUnavailable,\n        Unresolved::BackendUnavailable { .. } => TextReason::RetriesExhausted,',
        ['rustev-runtime'],
    ),
]


SEEDS += [
    (
        "spec 037", "output field screened twice across repair",
        "crates/rustev-core/src/generation_eval.rs",
        "if item.result.generated.contains_key(&field.name) {",
        "if false && item.result.generated.contains_key(&field.name) {",
        ["rustev-core"],
    ),
    (
        "spec 037", "repair after output screening block",
        "crates/rustev-core/src/generation_eval.rs",
        "        categories.sort();\n        item.screening.insert(",
        "        if reason == Some(TextReason::ScreenBlocked) { item.pending = Some(request.clone()); }\n        categories.sort();\n        item.screening.insert(",
        ["rustev-core"],
    ),
    (
        "spec 037", "output screening verdict ignored",
        "crates/rustev-core/src/generation_eval.rs",
        "        if let Some(reason) = reason {\n            // A screening verdict is terminal",
        "        if let Some(reason) = reason.filter(|_| false) {\n            // A screening verdict is terminal",
        ["rustev-core", "rustev-runtime"],
    ),
]


# Spec 041 Acceptance: one seed for each listed defect, each detected by the
# eval tests that own the affected rule.
SEEDS += [
    (
        "spec 041",
        "an unjudged item counted as non-relevant",
        E + "ranking_metrics.rs",
        ".filter_map(|e| gold.get(&e.id).copied())",
        ".map(|e| gold.get(&e.id).copied().unwrap_or(0))",
        EVAL,
    ),
    (
        "spec 041",
        "an off-by-one discount index",
        E + "ranking_metrics.rs",
        "                dcg += rel.gain.of(*g) * discount(i + 1);\n            }\n            let mut ideal",
        "                dcg += rel.gain.of(*g) * discount(i + 2);\n            }\n            let mut ideal",
        EVAL,
    ),
    (
        "spec 041",
        "a short list padded with non-relevant items",
        E + "ranking_metrics.rs",
        "RankingMetric::Precision(_) => mean(hits as f64 / condensed.len() as f64),",
        "RankingMetric::Precision(k) => mean(hits as f64 / (condensed.len() + (k as usize).saturating_sub(read)) as f64),",
        EVAL,
    ),
    (
        "spec 041",
        "an unknown attribute counted as failing",
        E + "measured.rs",
        "(None, _) => Err(UNKNOWN_ATTRIBUTE),",
        "(None, _) => Ok(false),",
        EVAL,
    ),
    (
        "spec 041",
        "an invalid score clamped",
        E + "scores.rs",
        "ScoreOutcome::Score(v) if score_ok(&d.output, v) => ScoreOutcome::Score(v),",
        "ScoreOutcome::Score(v) if v.is_finite() => ScoreOutcome::Score(match &d.output {\n"
        "            ScorerOutput::Ordinal { levels } => v.round().clamp(0.0, (levels.len() - 1) as f64),\n"
        "            ScorerOutput::Bounded { min, max } => v.clamp(min.to_f64_nearest(), max.to_f64_nearest()),\n"
        "        }),",
        EVAL,
    ),
    (
        "spec 041",
        "a model metric pooled into a deterministic one",
        E + "measured.rs",
        "        if is_model {\n            model.push(m);\n        } else {\n            deterministic.push(m);\n        }",
        "        deterministic.push(m);",
        EVAL,
    ),
    (
        "spec 041",
        "the measures digest left out of the configuration identity",
        E + "config.rs",
        '#[serde(default, skip_serializing_if = "Option::is_none")]\n    pub measures',
        "#[serde(default, skip_serializing)]\n    pub measures",
        EVAL,
    ),
    (
        "spec 041",
        "an opaque scorer passing a gate",
        E + "report.rs",
        ".is_some_and(|(_, opaque)| *opaque)",
        ".is_some_and(|_| false)",
        EVAL,
    ),
]



# Spec 061's acceptance seeds (`seeds.sh "spec 061"`).
SEEDS += [
    (
        "spec 061",
        "mixed provenance accepted",
        E + "host_select.rs",
        "            Some(q) if q != p => {",
        "            Some(q) if q != p && false => {",
        EVAL,
    ),
    (
        "spec 061",
        "an unknown latency skipped",
        E + "host_run.rs",
        "            if !failed {",
        "            if !failed && !matches!(c.latency_us, HostLatency::Unknown(_)) {",
        EVAL,
    ),
    (
        "spec 061",
        "unknown cost counted as zero",
        E + "host_run.rs",
        """                Some(HostCost::Unknown(u)) => CaseMeasure::Unknown {
                    reason: format!("cost unknown: {}", u.unknown),
                },""",
        """                Some(HostCost::Unknown(_)) => CaseMeasure::Mean { num: 0.0, den: 1 },""",
        EVAL,
    ),
    (
        "spec 061",
        "failed cases included in latency",
        E + "host_run.rs",
        "            if !failed {",
        "            if true {",
        EVAL,
    ),
    (
        "spec 061",
        "stable cohorts compared for host sets",
        E + "host_select.rs",
        "    if br.cost_unit != cr.cost_unit {",
        "    if br.cost_unit != cr.cost_unit || br.stable_cohort != cr.stable_cohort {",
        EVAL,
    ),
    (
        "spec 061",
        "observation host treated as historical",
        E + "host_select.rs",
        ".map(|HostObservation::Host| Observation::Candidate),",
        ".map(|HostObservation::Host| Observation::Historical),",
        EVAL,
    ),
    (
        "spec 061",
        "a duplicate host.run accepted",
        E + "host_repeat.rs",
        "        if !handles.insert(r.host.run.clone()) {",
        "        if false && !handles.insert(r.host.run.clone()) {",
        EVAL,
    ),
]

# Spec 064 acceptance: each case-regression defect must be detected.
SEEDS += [
    (
        "spec 064",
        'a case worse by exactly by is not counted',
        E + "selection/case_regressions.rs",
        '.is_ge()',
        '.is_gt()',
        EVAL,
    ),
    (
        "spec 064",
        'an unpaired case counted as non-regressing',
        E + "selection/case_regressions.rs",
        'cases.unresolved.push(UnresolvedCase {',
        'if reason == "unpaired" { continue; }\n                cases.unresolved.push(UnresolvedCase {',
        EVAL,
    ),
    (
        "spec 064",
        'a partial case computed over the runs with a measure',
        E + "selection/case_regressions.rs",
        '    if present != runs.len() {\n        return CaseValue::Partial;\n    }',
        '',
        EVAL,
    ),
    (
        "spec 064",
        'the boundary compared in binary64',
        E + "selection/case_regressions.rs",
        'exact_sum_cmp(\n                    &[shortest(high).expect("finite")],\n                    &[shortest(low).expect("finite"), exact(limit.by.absolute)],\n                )\n                .is_ge()',
        'high - low >= limit.by.absolute.to_f64_nearest()',
        EVAL,
    ),
    (
        "spec 064",
        'a definite failure reported unknown because of an unresolved case',
        E + "selection/case_regressions.rs",
        'cases.regressions.total > limit.at_most {',
        'cases.regressions.total > limit.at_most && cases.unresolved.total == 0 {',
        EVAL,
    ),
]


# Spec 065's acceptance seeds (`seeds.sh "spec 065"`).
SEEDS += [
    (
        "spec 065",
        "a breach evaluated after the clauses",
        E + "selection.rs",
        """                precondition_reason = Some("integrity".into());""",
        """                let _ = 0;""",
        EVAL,
    ),
    (
        "spec 065",
        "an unestablished count taken as zero",
        E + "integrity.rs",
        'let d = run.config.declarations().ok_or("no declared scorer")?;',
        "let Some(d) = run.config.declarations() else { return Ok(0) };",
        EVAL,
    ),
    (
        "spec 065",
        "a count equal to the bound treated as a breach",
        E + "integrity.rs",
        "Ok(count) if count <= limit =>",
        "Ok(count) if count < limit =>",
        EVAL,
    ),
    (
        "spec 065",
        "a baseline breach applied to one candidate only",
        E + "selection.rs",
        "            clauses.extend(baseline_integrity.clone().unwrap_or_default());",
        "            clauses.extend(baseline_integrity.clone().filter(|_| decisions.is_empty()).unwrap_or_default());",
        EVAL,
    ),
    (
        "spec 065",
        "budget_exhausted counted as upstream",
        E + "integrity.rs",
        '                    | "abstention:deadline_exceeded"',
        '                    | "abstention:deadline_exceeded" | "abstention:budget_exhausted"',
        EVAL,
    ),
]

# Spec 074's acceptance seeds (`seeds.sh "spec 074"`).
SEEDS += [
    (
        "spec 074",
        "the member applied when not declared",
        E + "selection/case_regressions.rs",
        "excluded: limit.unresolved.map(|_| CaseList::new()),",
        "excluded: Some(CaseList::new()),",
        EVAL,
    ),
    (
        "spec 074",
        "an excluded case counted as a compared non-regression",
        E + "selection/case_regressions.rs",
        "                if let Some(excluded) = cases.excluded.as_mut() {",
        "                cases.compared += 1;\n                if let Some(excluded) = cases.excluded.as_mut() {",
        EVAL,
    ),
    (
        "spec 074",
        "a case with an unknown run measure excluded",
        E + "selection/case_regressions.rs",
        "    matches!(case_value(&one, 0), CaseValue::Known(_))",
        "    let _ = case_value(&one, 0);\n    true",
        EVAL,
    ),
    (
        "spec 074",
        "a case missing for a reason other than an upstream failure excluded",
        E + "selection/case_regressions.rs",
        ".all(|(r, failed)| r.is_some() || failed.contains(case))",
        ".all(|(r, failed)| r.is_some() || failed.contains(case) || failed.is_empty())",
        EVAL,
    ),
    (
        "spec 074",
        "a case excused on both sides names the candidate",
        E + "selection/case_regressions.rs",
        "                let side = if excused(&bm, i, &case.case, &b.upstream) {\n                    \"baseline\"",
        "                let side = if excused(&bm, i, &case.case, &b.upstream) && false {\n                    \"baseline\"",
        EVAL,
    ),
]

def run(cmd, cwd, env, timeout=None):
    # A session of its own, so a timeout kills the test binaries too.
    p = subprocess.Popen(
        cmd,
        cwd=cwd,
        env=env,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
        start_new_session=True,
    )
    try:
        return p.wait(timeout=timeout)
    except subprocess.TimeoutExpired:
        os.killpg(p.pid, signal.SIGKILL)
        p.wait()
        return "timeout"


def jobs():
    # Workers, each on its own copy of the tree and target directory. One
    # seed's rebuild and test run leave cores idle (a single crate's front
    # end is serial), so two seeds at a time on a 4-core runner overlap
    # compile and test. SEEDS_JOBS overrides the default.
    if os.environ.get("SEEDS_JOBS"):
        return max(1, int(os.environ["SEEDS_JOBS"]))
    return max(1, min(4, (os.cpu_count() or 2) // 2))


def crate_manifest(src, path):
    """The Cargo.toml of the crate that owns `path` in the tree `src`."""
    d = os.path.dirname(os.path.join(src, path))
    while not os.path.isfile(os.path.join(d, "Cargo.toml")):
        if os.path.realpath(d) == os.path.realpath(src):
            return None
        d = os.path.dirname(d)
    return os.path.realpath(os.path.join(d, "Cargo.toml"))


def rebuilt(stdout, manifest):
    """Whether cargo's messages show `manifest`'s crate compiled, not reused."""
    for line in stdout.splitlines():
        try:
            m = json.loads(line)
        except ValueError:
            continue
        if (m.get("reason") == "compiler-artifact" and m.get("fresh") is False
                and os.path.realpath(m.get("manifest_path", "")) == manifest):
            return True
    return False


def try_seed(seed, src, env):
    """The verdict line and the failure (None when detected) of one seed."""
    category, name, path, old, new, packages = seed
    label = f"{category}: {name}"
    base = ["cargo", "test", "--locked", "-q"] + [a for p in packages for a in ("-p", p)]
    f = os.path.join(src, path)
    original = open(f, encoding="utf-8").read()
    if original.count(old) != 1:
        return f"BROKEN   {label}: anchor", f"{label}: anchor found {original.count(old)} times in {path}"
    manifest = crate_manifest(src, path)
    open(f, "w", encoding="utf-8").write(original.replace(old, new))
    try:
        build = subprocess.run(base + ["--no-run", "--message-format=json"], cwd=src, env=env,
                               stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
        if build.returncode != 0:
            return f"BROKEN   {label}: does not compile", f"{label}: the seeded tree does not compile"
        # The target directories start from reused artifacts, so a verdict
        # counts only when cargo compiled the seeded crate in this build: an
        # artifact of the unseeded source never stands in for the seed.
        if manifest is None or not rebuilt(build.stdout, manifest):
            return f"BROKEN   {label}: not rebuilt", f"{label}: cargo did not recompile the seeded crate"
        rc = run(base, src, env, TEST_TIMEOUT_S)
        if rc == 0:
            return f"SURVIVED {label}", f"{label}: survived (the tests passed with the defect)"
        if rc == "timeout":
            return f"TIMEOUT  {label}", f"{label}: inconclusive (the tests did not finish)"
        return f"DETECTED {label}", None
    finally:
        open(f, "w", encoding="utf-8").write(original)


def job_units(base, packages):
    """The file-name digests of every unit `packages`' tests build in the
    job's own tree and target directory `base`, as cargo reports them after
    building them there or finding them fresh; None when that build fails."""
    build = subprocess.run(
        ["cargo", "test", "--locked", "-q", "--no-run", "--message-format=json"]
        + [a for p in packages for a in ("-p", p)],
        cwd=ROOT, env=dict(os.environ, CARGO_TARGET_DIR=base),
        stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True,
    )
    if build.returncode != 0:
        return None
    digests = set()
    for line in build.stdout.splitlines():
        try:
            m = json.loads(line)
        except ValueError:
            continue
        paths = []
        if m.get("reason") == "compiler-artifact":
            paths = m.get("filenames", [])
        elif m.get("reason") == "build-script-executed" and m.get("out_dir"):
            paths = [os.path.dirname(m["out_dir"])]
        for path in paths:
            # deps/<name>-<digest>.<ext>, or a build script's
            # build/<package>-<digest>/build_script_build-<digest>.
            digests.add(os.path.basename(path).split(".", 1)[0].rpartition("-")[2])
            if os.path.basename(os.path.dirname(os.path.dirname(path))) == "build":
                digests.add(os.path.basename(os.path.dirname(path)).rpartition("-")[2])
    return digests


def seed_target(base, dest, packages):
    """Copy the units `packages`' tests build from the job's target
    directory `base` into the empty target directory `dest`. Returns the
    bytes copied, or None when nothing was copied.

    The units are the ones cargo reports for the job's own tree, which the
    seed trees copy byte for byte, so each copied artifact was built from
    the source a seed tree starts with. The copies keep their modification
    times, so cargo finds them fresh; a seed's edit makes its file newer, so
    cargo recompiles that crate and every crate depending on it, and
    try_seed refuses a verdict if it did not. Incremental state is not
    copied. A failure (a full disk) removes the partial copy: the run then
    builds the units itself, only slower."""
    source = os.path.join(base, "debug")
    if not os.path.isdir(os.path.join(source, "deps")):
        return None
    target = os.path.join(dest, "debug")
    copied = 0
    try:
        digests = job_units(base, packages)
        if not digests:
            print("seeds: the job's own build of the selected packages failed; building them instead", flush=True)
            return None
        for sub in ("deps", ".fingerprint", "build"):
            here = os.path.join(source, sub)
            if not os.path.isdir(here):
                continue
            os.makedirs(os.path.join(target, sub), exist_ok=True)
            for entry in os.scandir(here):
                if entry.name.split(".", 1)[0].rpartition("-")[2] not in digests:
                    continue
                to = os.path.join(target, sub, entry.name)
                if entry.is_dir(follow_symlinks=False):
                    shutil.copytree(entry.path, to, symlinks=True)
                    copied += tree_bytes(to)
                elif entry.is_file(follow_symlinks=False):
                    shutil.copy2(entry.path, to)
                    copied += entry.stat(follow_symlinks=False).st_size
    except OSError as e:
        shutil.rmtree(dest, ignore_errors=True)
        print(f"seeds: copying the job's units from {base} failed ({e}); building them instead", flush=True)
        return None
    return copied


def tree_bytes(path):
    """The bytes under `path`, each file counted once: cargo hard-links its
    outputs into place, and a link takes no space of its own."""
    total, seen = 0, set()
    for top, _, files in os.walk(path):
        for name in files:
            try:
                st = os.lstat(os.path.join(top, name))
            except OSError:
                continue
            if (st.st_dev, st.st_ino) not in seen:
                seen.add((st.st_dev, st.st_ino))
                total += st.st_size
    return total


def control_seeds():
    """The unfiltered run's seeds: spec 004's negative control."""
    return [x for x in SEEDS if not any(o in x[0] or o in x[1] for o in OWN_RUNS)]


def shard(seeds, part):
    """Every n-th seed for `part`, `<i>/<n>`; all of them for None. A part
    that is malformed or holds no seed is refused, never run as nothing."""
    if part is None:
        return seeds
    i, _, n = part.partition("/")
    if not (i.isdecimal() and n.isdecimal() and 1 <= int(i) <= int(n) <= len(seeds)):
        raise ValueError(f"{SHARD_ENV}: no part {part!r} of {len(seeds)} seeds")
    return seeds[int(i) - 1::int(n)]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check-anchors", action="store_true",
                        help="check each selected anchor occurs exactly once, without mutations")
    parser.add_argument("filters", nargs="*", help="seed category or name substrings")
    args = parser.parse_args()
    if args.filters:
        chosen = [x for x in SEEDS if any(a in x[1] or a in x[0] for a in args.filters)]
    else:
        chosen = control_seeds()
    # Judged over the whole control, before it is split.
    missing = [c for c in REQUIRED if not args.filters and not any(x[0] == c for x in chosen)]
    if not args.filters:
        part = os.environ.get(SHARD_ENV)
        whole = len(chosen)
        chosen = shard(chosen, part)
        if part is not None:
            print(f"seeds: part {part}, {len(chosen)} of {whole} seeds", flush=True)
    if not chosen:
        print("seeds: no seed matches the filter")
        sys.exit(1)
    if args.check_anchors:
        failures = 0
        for category, name, path, old, _, _ in chosen:
            with open(os.path.join(ROOT, path), encoding="utf-8") as source:
                count = source.read().count(old)
            failures += count != 1
            print(f"{'OK' if count == 1 else 'BROKEN'} {category}: {name}: anchor found {count} time(s)")
        print(f"anchors: {len(chosen) - failures}/{len(chosen)} matched exactly once")
        sys.exit(1 if failures else 0)
    work = tempfile.mkdtemp(prefix="rustev-eval-seeds-")
    ignore = shutil.ignore_patterns("target", ".git", ".tooling", ".bin", ".statecraft")
    n = min(jobs(), len(chosen))
    trees = []
    for i in range(n):
        src = os.path.join(work, f"src{i}")
        shutil.copytree(ROOT, src, ignore=ignore)
        trees.append((src, dict(os.environ, CARGO_TARGET_DIR=os.path.join(work, f"target{i}"))))
    failures = []
    packages = sorted({p for x in chosen for p in x[5]})
    try:
        # The job's own target directory already holds the units the seeds
        # build, restored from the cache and built by the acceptance before
        # this one; the first worker starts from a copy of those instead of
        # an empty directory. Never the directory itself: a seed tree's
        # builds would overwrite the job's artifacts.
        base = os.path.abspath(os.environ.get("CARGO_TARGET_DIR") or os.path.join(ROOT, "target"))
        start = time.monotonic()
        seeded = seed_target(base, trees[0][1]["CARGO_TARGET_DIR"], packages)
        if seeded is not None:
            print(f"seeds: {seeded / 2**30:.2f} GiB of the job's build copied from {base} "
                  f"in {time.monotonic() - start:.0f}s", flush=True)
        if n > 1:
            # Build the unseeded tree once, then give every worker a copy of
            # that target directory instead of n concurrent builds. Whatever
            # a copy lets cargo reuse, a seed's verdict counts only when its
            # crate was recompiled (see try_seed).
            src, env = trees[0]
            warm = subprocess.run(
                ["cargo", "test", "--locked", "-q", "--no-run"] + [a for p in packages for a in ("-p", p)],
                cwd=src, env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True,
            )
            if warm.returncode != 0 or not os.path.isdir(env["CARGO_TARGET_DIR"]):
                # Only a speed-up: each worker builds cold on its first seed
                # instead, and a tree that truly does not compile is still
                # reported per seed. The failure is shown, never swallowed.
                # Both streams, merged in order: cargo's diagnostics and anything else.
                tail = "\n".join((warm.stdout or "").strip().splitlines()[-20:])
                print(f"seeds: the warm build failed (exit {warm.returncode}); each worker builds cold\n{tail}", flush=True)
            else:
                # Incremental state belongs to the workspace crates, which
                # every worker rebuilds anyway, so it is not copied. A copy
                # that fails (a full runner disk) drops that worker and the
                # rest instead of the run: fewer workers is only slower.
                kept = [trees[0]]
                for j, (other_src, other) in enumerate(trees[1:], start=1):
                    try:
                        shutil.copytree(env["CARGO_TARGET_DIR"], other["CARGO_TARGET_DIR"], symlinks=True,
                                        ignore=shutil.ignore_patterns("incremental"))
                    except OSError as e:
                        # Free this worker's tree and every tree not yet
                        # attempted now, on the disk that just filled.
                        for dropped_src, dropped in trees[j:]:
                            shutil.rmtree(dropped["CARGO_TARGET_DIR"], ignore_errors=True)
                            shutil.rmtree(dropped_src, ignore_errors=True)
                        first = e.args[0][0][2] if isinstance(e, shutil.Error) and e.args and e.args[0] else str(e)
                        print(f"seeds: copying the warm target failed ({first}); running on {len(kept)} worker(s)", flush=True)
                        break
                    kept.append((other_src, other))
                trees = kept
                n = len(trees)
        queue = list(enumerate(chosen))
        results = {}
        lock = threading.Lock()

        def worker(src, env):
            while True:
                with lock:
                    if not queue:
                        return
                    i, seed = queue.pop(0)
                try:
                    line, failure = try_seed(seed, src, env)
                except Exception as e:  # a crash is never a detection
                    label = f"{seed[0]}: {seed[1]}"
                    line, failure = f"BROKEN   {label}: {e!r}", f"{label}: the harness failed: {e!r}"
                with lock:
                    results[i] = failure
                    print(line, flush=True)

        threads = [threading.Thread(target=worker, args=tree) for tree in trees]
        for t in threads:
            t.start()
        for t in threads:
            t.join()
        failures = [results[i] for i in sorted(results) if results[i]]
        # Every seed must have a verdict: one without is never counted detected.
        failures += [f"{chosen[i][0]}: {chosen[i][1]}: no verdict was recorded"
                     for i in range(len(chosen)) if i not in results]
    finally:
        # The targets only grow, so the end is the peak: the record for the
        # runner's disk budget.
        print(f"seeds: work directory {tree_bytes(work) / 2**30:.1f} GiB at the end", flush=True)
        shutil.rmtree(work, ignore_errors=True)
    print(f"seeds: {len(chosen) - len(failures)}/{len(chosen)} detected ({n} worker(s))")
    for c in missing:
        print(f"  no seed covers the required category {c!r}")
    if failures or missing:
        for x in failures:
            print(f"  {x}")
        sys.exit(1)


if __name__ == "__main__":
    main()
