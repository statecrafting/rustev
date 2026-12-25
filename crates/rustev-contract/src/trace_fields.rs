//! The field catalogue of span schema `rustev.otel/1` (spec 028, 3.5 and
//! 3.6): the closed table of exportable field names and each one's class
//! rule. A name outside it is never exported, and a reader withholds it.
//!
//! Span attributes are named as in 3.5.4. An event attribute is catalogued
//! as `<event name>.<attribute key>` (`rustev.input.source` for the `source`
//! attribute of a `rustev.input` event), and a metric attribute that is no
//! span attribute as `<instrument>.<attribute key>`. Two names are
//! templates whose last segment is instance-specific:
//! `rustev.outcome.param.<name>` (the plan's parameter name) and
//! `rustev.exchange.extra.<key>` (a key the provider supplies).

use crate::redaction::FieldClass;

/// The span schema version of `rustev.otel/1` (3.2.4).
pub const SPAN_SCHEMA_VERSION: u32 = 1;
/// The pinned semantic-conventions schema URL (3.2.2).
pub const SCHEMA_URL: &str = "https://opentelemetry.io/schemas/1.41.1";

/// Span names (3.5.1). Constant; they never carry a value (3.4.4).
pub mod span {
    pub const DECISION: &str = "rustev.decision";
    pub const STEP: &str = "rustev.step";
    pub const ATTEMPT: &str = "rustev.attempt";
    pub const POLICY: &str = "rustev.policy";
    /// One page request of an `acquire` or `widen` step (spec 081, 3.3).
    pub const ACQUIRE: &str = "rustev.acquire";
    pub const ALL: [&str; 5] = [DECISION, STEP, ATTEMPT, POLICY, ACQUIRE];
}

/// Event names (3.5.5).
pub mod event {
    pub const INPUT: &str = "rustev.input";
    pub const NOTICE: &str = "rustev.notice";
    pub const TRANSITION: &str = "rustev.transition";
    pub const EXCLUDED: &str = "rustev.excluded";
    pub const POSITION: &str = "rustev.position";
    /// One per item and field of a generate step (spec 080, 3.2).
    pub const TEXT_FIELD: &str = "rustev.text.field";
    /// One per screened value of a `screen` step (spec 081, 3.2).
    pub const SCREENING_RESULT: &str = "rustev.screening.result";
    /// One per declared field of an `extract` step (spec 081, 3.4).
    pub const EXTRACTION_FIELD: &str = "rustev.extraction.field";
    /// One per tier of a `widen` step, in order (spec 081, 3.3).
    pub const WIDEN_TIER: &str = "rustev.widen.tier";
    /// One per attempt of a page request (spec 081, 3.3).
    pub const ACQUISITION_ATTEMPT: &str = "rustev.acquisition.attempt";
    /// One per refusal of a `refused` outcome (spec 082, 3.3).
    pub const REFUSAL: &str = "rustev.outcome.refusal";
    pub const ALL: [&str; 11] = [
        INPUT,
        NOTICE,
        TRANSITION,
        EXCLUDED,
        POSITION,
        TEXT_FIELD,
        SCREENING_RESULT,
        EXTRACTION_FIELD,
        WIDEN_TIER,
        ACQUISITION_ATTEMPT,
        REFUSAL,
    ];
}

/// The fixed fields (3.4.4): always `allow`, never overridable.
pub mod fixed {
    pub const SCHEMA_VERSION: &str = "rustev.otel.schema_version";
    pub const POLICY_ID: &str = "rustev.redaction.policy_id";
    pub const KEY_ID: &str = "rustev.redaction.key_id";
    pub const WITHHELD: &str = "rustev.redaction.withheld";
}

/// The template prefix of outcome parameters (3.5.4).
pub const PARAM_PREFIX: &str = "rustev.outcome.param.";
/// The template prefix of provider extras (3.5.4).
pub const EXTRA_PREFIX: &str = "rustev.exchange.extra.";
/// How a dropped provider extra is listed in `rustev.redaction.withheld`:
/// once per span, never by its key (3.4.6).
pub const EXTRA_WITHHELD: &str = "rustev.exchange.extra.*";

/// How a catalogue field's class is decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClassRule {
    /// Always this class.
    Class(FieldClass),
    /// The lineage rule of 3.3.2, from the value and its judgment lineage.
    Lineage,
    /// A fixed field (3.4.4).
    Fixed,
}

/// One catalogue entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CatalogueField {
    /// The exact name, or for a template the prefix ending in `.`.
    pub name: &'static str,
    pub rule: ClassRule,
    /// A template: matches `name` followed by one non-empty segment.
    pub template: bool,
    /// A GenAI content field (3.5.7), requiring an explicit content policy.
    pub content: bool,
}

const fn f(name: &'static str, class: FieldClass) -> CatalogueField {
    CatalogueField {
        name,
        rule: ClassRule::Class(class),
        template: false,
        content: false,
    }
}

const fn fixed_field(name: &'static str) -> CatalogueField {
    CatalogueField {
        name,
        rule: ClassRule::Fixed,
        template: false,
        content: false,
    }
}

use FieldClass::{
    ContentDigest as CD, Enum as E, FreeTextDetail as FT, Id as ID, ModelIdentity as MI,
    Number as N, PlanMetadata as PM, ThirdParty as TP,
};

/// The catalogue (3.5.4, 3.5.5, 3.6.1), sorted by name.
pub const CATALOGUE: &[CatalogueField] = &[
    f("error.type", E),
    f("gen_ai.operation.name", E),
    f("gen_ai.provider.name", MI),
    f("gen_ai.request.model", MI),
    f("gen_ai.response.id", ID),
    f("gen_ai.response.model", MI),
    f("gen_ai.token.type", E),
    f("gen_ai.usage.input_tokens", N),
    f("gen_ai.usage.output_tokens", N),
    f("rustev.acceptance.cause", E),
    f("rustev.acceptance.field", PM),
    f("rustev.acceptance.origin", E),
    f("rustev.acceptance.outcome", E),
    f("rustev.acceptance.validation", E),
    f("rustev.acquisition.attempt.cancellation", E),
    f("rustev.acquisition.attempt.charge_kind", E),
    f("rustev.acquisition.attempt.charge_units", N),
    f("rustev.acquisition.attempt.end", E),
    f("rustev.acquisition.attempt.remote_state", E),
    f("rustev.acquisition.attempt_id", ID),
    f("rustev.acquisition.attempts", N),
    f("rustev.acquisition.cache", E),
    f("rustev.acquisition.cache.age_ms", N),
    f("rustev.acquisition.cancellation", E),
    f("rustev.acquisition.constructed", E),
    f("rustev.acquisition.cost.bound", E),
    f("rustev.acquisition.cost.charge", N),
    f("rustev.acquisition.cost.reserved", N),
    f("rustev.acquisition.derivation", E),
    f("rustev.acquisition.digest", CD),
    f("rustev.acquisition.dispatched_ms", N),
    f("rustev.acquisition.end", E),
    f("rustev.acquisition.ended_ms", N),
    f("rustev.acquisition.guard", PM),
    f("rustev.acquisition.item.digest", CD),
    f("rustev.acquisition.items", N),
    f("rustev.acquisition.operation", PM),
    f("rustev.acquisition.outcome", E),
    f("rustev.acquisition.page", N),
    f("rustev.acquisition.rank", N),
    f("rustev.acquisition.relaxation", N),
    f("rustev.acquisition.remote_state", E),
    f("rustev.acquisition.request", CD),
    f("rustev.acquisition.request_constructed", E),
    f("rustev.acquisition.result", E),
    f("rustev.acquisition.source", PM),
    f("rustev.acquisition.step", PM),
    f("rustev.acquisition.stopped_by", E),
    f("rustev.acquisition.tier", PM),
    f("rustev.acquisition.tier_index", N),
    f("rustev.acquisition.truncated", N),
    f("rustev.acquisition.unique_items_added", N),
    f("rustev.attempt.artifact", PM),
    f("rustev.attempt.backend_id", PM),
    f("rustev.attempt.cancel", E),
    f("rustev.attempt.charge_kind", E),
    f("rustev.attempt.charge_units", N),
    f("rustev.attempt.cost.bound", E),
    f("rustev.attempt.cost.reserved", N),
    f("rustev.attempt.end", E),
    f("rustev.attempt.failure_class", E),
    f("rustev.attempt.failure_detail", FT),
    f("rustev.attempt.id", ID),
    f("rustev.attempt.ordinal", N),
    f("rustev.attempt.remote_state", E),
    f("rustev.attempt.retry_index", N),
    f("rustev.attempt.target", N),
    f("rustev.batch.id", ID),
    f("rustev.batch.member", N),
    f("rustev.corroboration.count.contradicts", N),
    f("rustev.corroboration.count.no_evidence", N),
    f("rustev.corroboration.count.supports", N),
    f("rustev.corroboration.grade_after", E),
    f("rustev.corroboration.grade_before", E),
    f("rustev.corroboration.outcome", E),
    f("rustev.cost.bound_violations", N),
    f("rustev.cost.estimated", N),
    f("rustev.cost.final", E),
    f("rustev.cost.liability", N),
    f("rustev.cost.limit", N),
    f("rustev.cost.mode", E),
    f("rustev.cost.observed", N),
    f("rustev.cost.within_guaranteed_cap", E),
    f("rustev.deadline.remaining_ms", N),
    f("rustev.decision.id", ID),
    f("rustev.definition.id", PM),
    f("rustev.derivation", E),
    f("rustev.events_cut", N),
    f("rustev.evidence.sink.result", E),
    f("rustev.exchange.bytes_sent", E),
    CatalogueField {
        name: EXTRA_PREFIX,
        rule: ClassRule::Class(TP),
        template: true,
        content: false,
    },
    f("rustev.exchange.late", E),
    f("rustev.exchange.member_detail", FT),
    f("rustev.exchange.reported_cost", N),
    f("rustev.exchange.reported_currency", E),
    f("rustev.exchange.request_digest", CD),
    f("rustev.exchange.response_digest", CD),
    f("rustev.exchange.retry_after", TP),
    f("rustev.exchange.route", MI),
    f("rustev.exchange.status", N),
    f("rustev.exchange.truncated", E),
    f("rustev.excluded.candidate", ID),
    f("rustev.excluded.reasons", PM),
    f("rustev.execution.policy_id", PM),
    f("rustev.extraction.count.absent", N),
    f("rustev.extraction.count.extracted", N),
    f("rustev.extraction.count.fallback", N),
    f("rustev.extraction.fallback", E),
    f("rustev.extraction.field.derivation", E),
    f("rustev.extraction.field.field", PM),
    f("rustev.extraction.field.origin", E),
    f("rustev.extraction.field.reason", E),
    f("rustev.extraction.field.rejected", N),
    f("rustev.extraction.request_outcome", E),
    f("rustev.extraction.request_reason", E),
    f("rustev.fallbacks.kind", E),
    f("rustev.generation.attempt", ID),
    f("rustev.generation.backend_id", PM),
    f("rustev.generation.byte_length", N),
    CatalogueField {
        name: "rustev.generation.context",
        rule: ClassRule::Lineage,
        template: false,
        content: true,
    },
    f("rustev.generation.context_digest", CD),
    f("rustev.generation.count.absent", N),
    f("rustev.generation.count.backstop", N),
    f("rustev.generation.count.generated", N),
    f("rustev.generation.count.reason.backend_unavailable", N),
    f("rustev.generation.count.reason.budget_exhausted", N),
    f("rustev.generation.count.reason.deadline", N),
    f("rustev.generation.count.reason.invalid_output", N),
    f("rustev.generation.count.reason.not_attempted", N),
    f("rustev.generation.count.reason.retries_exhausted", N),
    f("rustev.generation.count.reason.screen_blocked", N),
    f("rustev.generation.count.reason.screen_unavailable", N),
    f("rustev.generation.count.repaired", N),
    f("rustev.generation.counts", N),
    f("rustev.generation.derivation", E),
    f("rustev.generation.field", PM),
    f("rustev.generation.helpers_version", PM),
    f("rustev.generation.item", ID),
    f("rustev.generation.items", N),
    f("rustev.generation.max_items", N),
    f("rustev.generation.notice", E),
    f("rustev.generation.notices", N),
    f("rustev.generation.origin", E),
    f("rustev.generation.original_decision_id", ID),
    f("rustev.generation.projection", PM),
    f("rustev.generation.reason", E),
    f("rustev.generation.skip_reason", E),
    f("rustev.generation.source", E),
    f("rustev.generation.state", E),
    f("rustev.generation.step", PM),
    f("rustev.generation.template_id", CD),
    f("rustev.generation.template_name", PM),
    f("rustev.generation.text_origin", E),
    f("rustev.generation.truncated", E),
    CatalogueField {
        name: "rustev.generation.value",
        rule: ClassRule::Class(FieldClass::GeneratedText),
        template: false,
        content: true,
    },
    f("rustev.generation.value_digest", CD),
    f("rustev.generation.worst_case_projection_bytes", N),
    f("rustev.generation.worst_case_requests", N),
    f("rustev.input.as_of_ms", N),
    f("rustev.input.field", PM),
    f("rustev.input.provenance", E),
    f("rustev.input.source", ID),
    f("rustev.input.status", E),
    f("rustev.input.unresolved_reason", E),
    f("rustev.lineage.inputs", PM),
    f("rustev.lineage.steps", PM),
    f("rustev.notice.kind", E),
    f("rustev.notice.reason", PM),
    f("rustev.notice.step", PM),
    f("rustev.notice.subject", PM),
    fixed_field(fixed::SCHEMA_VERSION),
    f("rustev.outcome", E),
    f("rustev.outcome.action", PM),
    f("rustev.outcome.addressed_to", E),
    f("rustev.outcome.causes", E),
    f("rustev.outcome.computed_party", E),
    f("rustev.outcome.escalate_reason", PM),
    f("rustev.outcome.needs_input.fields", PM),
    f("rustev.outcome.needs_input.questions", PM),
    f("rustev.outcome.override", E),
    CatalogueField {
        name: PARAM_PREFIX,
        rule: ClassRule::Lineage,
        template: true,
        content: false,
    },
    f("rustev.outcome.refusal.addressed_to", E),
    f("rustev.outcome.refusal.check", PM),
    f("rustev.outcome.refusal.remediation", PM),
    f("rustev.outcome.refusal.subject", PM),
    f("rustev.outcome.refusal.transient", E),
    f("rustev.outcome.refusals", N),
    f("rustev.outcome.remediation", PM),
    f("rustev.outcome.transient", E),
    f("rustev.outcome.unresolved_detail", FT),
    f("rustev.outcome.unresolved_fields", PM),
    f("rustev.outcome.unresolved_reason", E),
    f("rustev.plan.id", PM),
    f("rustev.policy.excluded_count", N),
    f("rustev.policy.rules_fired", PM),
    f("rustev.policy.truncated", N),
    f("rustev.position.candidate", ID),
    f("rustev.position.position", N),
    CatalogueField {
        name: "rustev.position.score",
        rule: ClassRule::Lineage,
        template: false,
        content: false,
    },
    f("rustev.ranking.comparisons", N),
    f("rustev.ranking.count.dropped", N),
    f("rustev.ranking.count.pool", N),
    f("rustev.ranking.count.ranked", N),
    f("rustev.ranking.count.unranked", N),
    f("rustev.ranking.cyclic_triples", N),
    f("rustev.ranking.inconsistent_pairs", N),
    f("rustev.ranking.mode", E),
    f("rustev.ranking.partial", E),
    f("rustev.ranking.score_disagreements", N),
    fixed_field(fixed::KEY_ID),
    fixed_field(fixed::POLICY_ID),
    fixed_field(fixed::WITHHELD),
    f("rustev.screening.artifact", PM),
    f("rustev.screening.backend_id", PM),
    f("rustev.screening.cache", E),
    f("rustev.screening.categories", E),
    f("rustev.screening.consequence", E),
    f("rustev.screening.count.blocked", N),
    f("rustev.screening.count.empty", N),
    f("rustev.screening.count.pass", N),
    f("rustev.screening.count.unavailable", N),
    f("rustev.screening.descriptor", PM),
    f("rustev.screening.entry", PM),
    f("rustev.screening.field", PM),
    f("rustev.screening.item", ID),
    f("rustev.screening.items", ID),
    f("rustev.screening.result.consequence", E),
    f("rustev.screening.result.field", PM),
    f("rustev.screening.result.verdict", E),
    f("rustev.screening.source_attempt", ID),
    f("rustev.screening.step", PM),
    f("rustev.screening.text_digest", CD),
    f("rustev.screening.units.basis", E),
    f("rustev.screening.units.bound_violation.computed", N),
    f("rustev.screening.units.bound_violation.reported", N),
    f("rustev.screening.units.charged", N),
    f("rustev.screening.verdict", E),
    f("rustev.selection.backfill", E),
    f("rustev.selection.count.backfill", N),
    f("rustev.selection.count.model", N),
    f("rustev.selection.k", N),
    f("rustev.selection.model", E),
    f("rustev.selection.shortfall", N),
    f("rustev.served.disclosure", E),
    f("rustev.snapshot.id", CD),
    f("rustev.step.backend_id", PM),
    f("rustev.step.derivation", E),
    f("rustev.step.id", PM),
    f("rustev.step.instance", ID),
    f("rustev.step.kind", E),
    f("rustev.step.operator", PM),
    f("rustev.step.optimization.mechanism", E),
    f("rustev.step.optimization.outcome", E),
    f("rustev.step.result", E),
    f("rustev.step.reused_from", ID),
    f("rustev.step.status", E),
    f("rustev.step.target", N),
    f("rustev.step.unresolved_reason", E),
    f("rustev.step.value_kind", E),
    f("rustev.telemetry.lost.reason", E),
    f("rustev.termination", E),
    f("rustev.text.field.byte_length", N),
    f("rustev.text.field.field", PM),
    f("rustev.text.field.item", ID),
    f("rustev.text.field.origin", E),
    f("rustev.text.field.reason", E),
    f("rustev.text.field.source", E),
    f("rustev.text.field.truncated", E),
    f("rustev.text_origin", E),
    f("rustev.time_anchor", E),
    f("rustev.timing", E),
    f("rustev.timing.deadline_expired", E),
    f("rustev.timing.deadline_ms", N),
    f("rustev.timing.elapsed_ms", N),
    f("rustev.timing.queued_ms", N),
    f("rustev.transition.after", N),
    f("rustev.transition.class", E),
    f("rustev.transition.delay_ms", N),
    f("rustev.transition.kind", E),
    f("rustev.transition.reason", FT),
    f("rustev.transition.to", N),
    f("rustev.unresolved.scope", E),
    f("rustev.widen.tier.duplicates", N),
    f("rustev.widen.tier.items_received", N),
    f("rustev.widen.tier.operation", PM),
    f("rustev.widen.tier.outcome", E),
    f("rustev.widen.tier.pages", N),
    f("rustev.widen.tier.relaxation", N),
    f("rustev.widen.tier.source", PM),
    f("rustev.widen.tier.tier", PM),
    f("rustev.widen.tier.unique_items_added", N),
];

/// One instance-specific segment of a template name: non-empty, at most
/// 128 bytes, with no `.`, `*`, whitespace or control character (so
/// `rustev.outcome.param.a.b` and `rustev.exchange.extra.*` are no field).
fn is_segment(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && !s
            .chars()
            .any(|c| c == '.' || c == '*' || c.is_whitespace() || c.is_control())
}

/// The catalogue entry `name` names, exactly or as a template instance.
pub fn lookup(name: &str) -> Option<&'static CatalogueField> {
    CATALOGUE.iter().find(|e| {
        if e.template {
            name.strip_prefix(e.name).is_some_and(is_segment)
        } else {
            e.name == name
        }
    })
}

/// The catalogue name of attribute `key` of event `event`.
pub fn event_field(event: &str, key: &str) -> String {
    format!("{event}.{key}")
}

/// The name a dropped field is listed under in `rustev.redaction.withheld`
/// (3.4.6): its own name, except provider extras.
pub fn withheld_name(field: &str) -> &str {
    if field.starts_with(EXTRA_PREFIX) {
        EXTRA_WITHHELD
    } else {
        field
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_catalogue_is_sorted_and_unique() {
        for w in CATALOGUE.windows(2) {
            assert!(w[0].name < w[1].name, "{} / {}", w[0].name, w[1].name);
        }
    }

    #[test]
    fn templates_match_one_segment() {
        assert!(lookup("rustev.outcome.param.amount").is_some());
        assert!(lookup("rustev.outcome.param.").is_none());
        assert!(lookup("rustev.outcome.param.a.b").is_none());
        assert_eq!(
            lookup("rustev.exchange.extra.x_cache").map(|e| e.rule),
            Some(ClassRule::Class(FieldClass::ThirdParty))
        );
        assert!(lookup("rustev.exchange.extra.*").is_none());
        assert!(lookup("rustev.nope").is_none());
    }

    #[test]
    fn fixed_fields_are_the_four_of_3_4_4() {
        let fixed: Vec<_> = CATALOGUE
            .iter()
            .filter(|e| e.rule == ClassRule::Fixed)
            .map(|e| e.name)
            .collect();
        assert_eq!(
            fixed,
            vec![
                fixed::SCHEMA_VERSION,
                fixed::KEY_ID,
                fixed::POLICY_ID,
                fixed::WITHHELD
            ]
        );
    }

    #[test]
    fn generation_content_is_explicit() {
        assert_eq!(
            CATALOGUE
                .iter()
                .filter(|e| e.content)
                .map(|e| e.name)
                .collect::<Vec<_>>(),
            vec!["rustev.generation.context", "rustev.generation.value"]
        );
    }

    #[test]
    fn extras_are_withheld_without_their_key() {
        assert_eq!(
            withheld_name("rustev.exchange.extra.secret"),
            EXTRA_WITHHELD
        );
        assert_eq!(withheld_name("rustev.decision.id"), "rustev.decision.id");
    }
}
