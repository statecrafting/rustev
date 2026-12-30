//! The projection of a delivered run record into one decision's span tree
//! (spec 028, 3.5): `rustev.decision`, a `rustev.step` per step evidence
//! entry, a `rustev.attempt` per attempt, a `rustev.acquire` per page request
//! (spec 081, 3.3), and `rustev.policy` last.
//!
//! Every value leaves through [`SpanBuilder::put`], which applies the
//! redaction policy and the per-attribute value bound; there is no other
//! path from a record value to an exported one (3.4.7). The projection
//! reads the record and never writes it.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::Arc;

use rustev_contract::acquisition_record::{
    AcquisitionAttempt, AcquisitionCache, AcquisitionEvidence, AcquisitionKind, AcquisitionOutcome,
    AcquisitionRecord, AcquisitionResult, TierOutcome,
};
use rustev_contract::actionability::{Action, Cause, Override, Refusal, Remediation};
use rustev_contract::definition::{Operation, StepBody};
use rustev_contract::evidence::{
    CheckResult, Corroboration, EvidenceRecord, InputStatus, StepEvidence, StepStatus,
};
use rustev_contract::extraction::AbsenceReason;
use rustev_contract::extraction_results::{
    AcceptanceEvidence, AcceptanceFailure, AcceptanceOutcome, AcceptanceValidation, AcceptedOrigin,
    ExtractionEvidence, ExtractionOrigin, ExtractionRequestOutcome, FallbackIdentity,
};
use rustev_contract::generation::{output_screen_binding, output_screen_step};
use rustev_contract::generation_result::{
    FieldOrigin, GenerationEvidence, GenerationSkipReason, GenerationState, TextSource,
};
use rustev_contract::judgment::{OutValue, Outcome, Unresolved};
use rustev_contract::plan::{Plan, PlanStepDetail};
use rustev_contract::ranking::RankMode;
use rustev_contract::ranking_result::{
    CycleCount, RankingEvidence, Selection, SelectionBackfill, SelectionModel, SelectionOrigin,
};
use rustev_contract::redaction::{
    Applied, FieldClass, RedactionPolicy, Redactor, ValueShape, truncate_value, value_classes,
};
use rustev_contract::remote::{Disclosure, ExchangeRecord, MemberOutcome};
use rustev_contract::run::{
    AttemptEnd, AttemptRecord, Cancellation, Charge, CoreEvidence, CostBound, RecordedExecution,
    RequestRecord, RequestResult, RunRecord, Transition,
};
use rustev_contract::schema;
use rustev_contract::screening::{ScreenVerdict, ScreeningEvidence};
use rustev_contract::trace::{
    Mark, SpanKind, SpanStatus, TRACE, TraceAttr, TraceEvent, TraceLine, TraceLineError,
    TraceResource, TraceScope, TraceValue,
};
use rustev_contract::trace_fields::{
    PARAM_PREFIX, SCHEMA_URL, SPAN_SCHEMA_VERSION, event, fixed, span, withheld_name,
};
use serde::Serialize;

use crate::ids::{IdSource, hex};
use crate::options;

/// Events kept per span (3.5.5); the excess is counted in `rustev.events_cut`.
pub const MAX_EVENTS_PER_SPAN: usize = 128;
/// The instrumentation scope name (3.2.4).
pub const SCOPE_NAME: &str = "rustev-otel";

/// The run record versions the projection reads (spec 080, 3.1).
pub(crate) const RUN_SCHEMAS: [&str; 3] = [schema::RUN, schema::RUN_V2, schema::RUN_V3];

/// Where the decision's wall-clock anchor was read (3.5.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnchorKind {
    /// At `begin`, when the host registered the decision.
    Begin,
    /// At delivery minus `elapsed_ms`.
    Delivery,
}

impl AnchorKind {
    fn name(self) -> &'static str {
        match self {
            AnchorKind::Begin => "begin",
            AnchorKind::Delivery => "delivery",
        }
    }
}

/// The wall-clock time of submission, in Unix nanoseconds, and how it was
/// read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Anchor {
    pub unix_nanos: u64,
    pub kind: AnchorKind,
}

/// The decision's trace and root ids, and the host span it is a child of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RootIds {
    pub trace_id: [u8; 16],
    pub span_id: [u8; 8],
    pub parent_span_id: Option<[u8; 8]>,
}

/// Per backend id, which exchange `usage` keys are input and output tokens
/// (3.7.2).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UsageKeys {
    pub input: Option<String>,
    pub output: Option<String>,
}

/// Host configuration the projection reads (3.7.2). Rustev names no
/// vendor: provider names and usage keys come only from here or from the
/// exchange record.
#[derive(Debug, Clone, Default)]
pub struct Bindings {
    /// Backend id to `gen_ai.provider.name`.
    pub providers: BTreeMap<String, String>,
    /// Backend id to its usage keys.
    pub usage_keys: BTreeMap<String, UsageKeys>,
}

/// Everything one projection reads.
pub struct ProjectionInput<'a> {
    pub record: &'a RunRecord,
    /// The registered plan, when the host registered it (3.7.2).
    pub plan: Option<&'a Plan>,
    /// Joined exchange records, by attempt id (3.7.3).
    pub exchanges: &'a BTreeMap<String, Arc<ExchangeRecord>>,
    pub bindings: &'a Bindings,
    pub anchor: Anchor,
    pub root: RootIds,
    /// The per-attribute value bound in bytes (3.8.5).
    pub value_bound: usize,
}

/// One decision's span lines and what was cut on the way.
#[derive(Debug, Clone, PartialEq)]
pub struct Projected {
    /// Root first, then each step followed by its attempts, policy last.
    pub lines: Vec<TraceLine>,
    /// Attribute values cut to the value bound (3.8.5).
    pub attributes_cut: u64,
    /// Events beyond 128 on a span, or removed to fit a line (3.5.5).
    pub events_cut: u64,
    /// Facts the sink's metrics and sampling read, in their closed
    /// vocabularies: never caller text.
    pub facts: Facts,
}

/// What the metrics, logs and sampling of 3.6 and 3.9.4 need from a
/// decision, already reduced to enum and number values.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Facts {
    pub outcome: String,
    pub termination: String,
    pub plan_id: String,
    pub outcome_unresolved_reason: Option<String>,
    /// `unresolved_reason` of every unresolved step.
    pub step_unresolved_reasons: Vec<String>,
    /// `fallback` transitions.
    pub fallbacks: u64,
    pub elapsed_ms: u64,
    pub final_cost: String,
    /// Observed plus estimated cost units.
    pub cost_units: u64,
    pub attempts: Vec<AttemptFacts>,
    /// Entry and closed verdict name, never screened content or its digest.
    pub screening: Vec<(String, String)>,
    /// Total charged units, present for decisions with screening.
    pub screening_units: Option<u64>,
}

/// One attempt, for metrics and logs.
#[derive(Debug, Clone, PartialEq)]
pub struct AttemptFacts {
    /// The attempt span's index in `lines`.
    pub line: usize,
    pub step_kind: String,
    pub end: String,
    pub backend_id: String,
    pub duration_ms: u64,
    /// GenAI attributes, when the attempt has them.
    pub genai: Option<GenAiFacts>,
}

/// GenAI facts of one attempt (3.6.1).
#[derive(Debug, Clone, PartialEq)]
pub struct GenAiFacts {
    pub operation: Option<String>,
    pub provider: String,
    pub request_model: String,
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
}

/// A record the projection does not know (3.5.6): never a guessed span.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectionUnknown {
    pub what: String,
}

impl fmt::Display for ProjectionUnknown {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "projection_unknown: {}", self.what)
    }
}

impl std::error::Error for ProjectionUnknown {}

fn unknown(what: impl Into<String>) -> ProjectionUnknown {
    ProjectionUnknown { what: what.into() }
}

/// The wire name of a unit enum variant.
fn name_of<T: Serialize>(v: &T) -> String {
    match serde_json::to_value(v) {
        Ok(serde_json::Value::String(s)) => s,
        _ => "unknown".to_string(),
    }
}

/// A count or duration as an attribute value: an integer, or, beyond
/// `i64`, its exact decimal string (never converted to a float).
fn num(n: u64) -> TraceValue {
    match i64::try_from(n) {
        Ok(i) => TraceValue::Int(i),
        Err(_) => TraceValue::Str(n.to_string()),
    }
}

fn strs(items: &[String]) -> TraceValue {
    TraceValue::StrArray(items.to_vec())
}

fn ms_to_nanos(ms: u64) -> u64 {
    ms.saturating_mul(1_000_000)
}

/// Collects one span's attributes and events through the policy.
struct SpanBuilder<'r> {
    redactor: &'r Redactor,
    bound: usize,
    attributes: BTreeMap<String, TraceAttr>,
    events: Vec<TraceEvent>,
    withheld: BTreeSet<String>,
    attributes_cut: u64,
    events_cut: u64,
}

impl<'r> SpanBuilder<'r> {
    fn new(redactor: &'r Redactor, bound: usize) -> Self {
        SpanBuilder {
            redactor,
            bound,
            attributes: BTreeMap::new(),
            events: Vec::new(),
            withheld: BTreeSet::new(),
            attributes_cut: 0,
            events_cut: 0,
        }
    }

    /// Apply the policy and the value bound to one value of `field`.
    fn redact(&mut self, field: &str, class: FieldClass, value: &TraceValue) -> Option<TraceAttr> {
        match self.redactor.apply(field, class, value) {
            Applied::Dropped => {
                self.withheld.insert(withheld_name(field).to_string());
                None
            }
            Applied::Kept(mut a) => {
                let (v, cut) = truncate_value(&a.v, self.bound);
                if cut {
                    self.attributes_cut += 1;
                    a.v = v;
                    if a.r == Mark::Allow {
                        a.r = Mark::Truncated;
                    }
                }
                Some(a)
            }
        }
    }

    fn put(&mut self, field: &str, class: FieldClass, value: TraceValue) {
        if let Some(a) = self.redact(field, class, &value) {
            self.attributes.insert(field.to_string(), a);
        }
    }

    /// Leave `field` out as if it was never put: neither exported nor listed
    /// as withheld.
    fn remove(&mut self, field: &str) {
        self.attributes.remove(field);
        self.withheld.remove(withheld_name(field));
    }

    /// A fixed field (3.4.4): always exported as written.
    fn put_fixed(&mut self, field: &str, value: TraceValue) {
        self.attributes.insert(
            field.to_string(),
            TraceAttr {
                v: value,
                r: Mark::Allow,
            },
        );
    }

    /// One event; its attributes are catalogued as `<event>.<key>`.
    fn event(&mut self, name: &str, time: u64, attrs: Vec<(&str, FieldClass, TraceValue)>) {
        if self.events.len() >= MAX_EVENTS_PER_SPAN {
            self.events_cut += 1;
            return;
        }
        let mut out = BTreeMap::new();
        for (key, class, value) in attrs {
            let field = format!("{name}.{key}");
            if let Some(a) = self.redact(&field, class, &value) {
                out.insert(key.to_string(), a);
            }
        }
        self.events.push(TraceEvent {
            name: name.to_string(),
            time_unix_nanos: time,
            attributes: out,
        });
    }
}

/// The span being built, before it becomes a line.
struct Draft<'r> {
    name: &'static str,
    span_id: [u8; 8],
    parent: Option<[u8; 8]>,
    kind: SpanKind,
    start: u64,
    end: u64,
    status: SpanStatus,
    b: SpanBuilder<'r>,
}

/// One step span to build: its step evidence rows (one, except for a list
/// `screen`), when the record has any, and the requests its attempts come
/// from.
struct StepRow<'a> {
    step: &'a str,
    evidence: Vec<&'a StepEvidence>,
    requests: Vec<&'a RequestRecord>,
}

/// Decision-level context the steps read.
struct Ctx<'a> {
    evidence: Option<&'a EvidenceRecord>,
    plan: Option<&'a Plan>,
    anchor_kind: AnchorKind,
}

impl<'a> Ctx<'a> {
    fn step_body(&self, step: &str) -> Option<&StepBody> {
        self.plan?
            .definition
            .steps
            .iter()
            .find(|s| s.id == step)
            .map(|s| &s.body)
    }

    fn step_kind(&self, step: &str) -> Result<String, ProjectionUnknown> {
        if self.is_generate(step) {
            return Ok("generate".into());
        }
        if self.is_screen(step) {
            return Ok("screen".into());
        }
        let Some(plan) = self.plan else {
            // Only the record's own evidence can name the kind (spec 081,
            // 3.1.5).
            let has =
                |f: fn(&StepEvidence) -> bool| self.evidence.is_some_and(|e| rows(e, step).any(f));
            let kind = if has(|s| s.corroboration.is_some()) {
                "corroborate"
            } else if has(|s| s.ranking.is_some()) {
                "rank"
            } else if has(|s| s.selection.is_some()) {
                "select"
            } else if self.extraction(step).is_some() {
                "extract"
            } else if self.acceptance(step).is_some() {
                "accept_model_derived"
            } else if let Some(a) = self.acquisition(step) {
                match a.kind {
                    AcquisitionKind::Acquire => "acquire",
                    AcquisitionKind::Widen => "widen",
                }
            } else {
                "unknown"
            };
            return Ok(kind.into());
        };
        match self.step_body(step) {
            Some(body) => Ok(known_kind(body).into()),
            None if is_screen_items(plan, step) => Ok("exact".into()),
            None => Err(unknown(format!(
                "step {step} is not in the registered plan"
            ))),
        }
    }

    /// Whether `step` is a generate step: the record's own evidence says so,
    /// else the registered plan does.
    fn is_generate(&self, step: &str) -> bool {
        self.generation(step).is_some()
            || matches!(self.step_body(step), Some(StepBody::Generate(_)))
    }

    /// Whether `step` is a lowered input screening step (spec 081, 3.2): the
    /// registered plan names it, or, without one, the record's evidence of
    /// a screened input does.
    fn is_screen(&self, step: &str) -> bool {
        match self.plan {
            Some(p) => p
                .screening
                .iter()
                .flat_map(|s| &s.steps)
                .any(|s| s.step == step),
            None => self.screening(step).any(|e| e.field.starts_with("input:")),
        }
    }

    /// The screening evidence of `step`, one entry per screened value.
    fn screening<'s>(
        &self,
        step: &'s str,
    ) -> impl Iterator<Item = &'a ScreeningEvidence> + use<'a, 's> {
        self.evidence
            .and_then(|e| e.screening.as_deref())
            .unwrap_or(&[])
            .iter()
            .filter(move |e| e.step == step)
    }

    /// Whether `step` is a model ranking: the registered plan or the
    /// record's own evidence says so.
    fn is_rank(&self, step: &str) -> bool {
        matches!(self.step_body(step), Some(StepBody::Rank(_)))
            || self
                .evidence
                .is_some_and(|e| rows(e, step).any(|s| s.ranking.is_some()))
    }

    /// Whether `step` screens an input, also when neither a plan nor evidence
    /// says so: an authored step id has no colon (spec 035), so `screen:`
    /// begins only a lowered input screening's.
    fn screens_input(&self, step: &str) -> bool {
        self.is_screen(step) || self.plan.is_none() && step.starts_with("screen:")
    }

    /// Whether the instance of `r`, a request of `step`, is a screened item
    /// or a ranking's, which no span states (spec 081, 3.8.3). Without a plan
    /// the planner's form of the instance says that a request ranks.
    fn withholds_instance(&self, step: &str, r: Option<&RequestRecord>) -> bool {
        self.screens_input(step)
            || self.is_rank(step)
            || self.plan.is_none() && r.is_some_and(|r| rank_request(r).is_some())
    }

    /// Whether the attempt ids of `r`, a request of `step`, hold an item's or
    /// a candidate's id (spec 081, 3.8.3).
    fn withholds_attempt_id(&self, step: &str, r: &RequestRecord) -> bool {
        self.screens_input(step) && !r.instance.is_empty()
            || (self.is_rank(step) || self.plan.is_none()) && rank_request(r) == Some("cand")
    }

    /// Whether one span holds every request of `step`.
    fn one_span(&self, step: &str) -> bool {
        self.is_generate(step) || self.is_screen(step) || self.is_rank(step)
    }

    /// The step a request belongs to: the generate step whose text it
    /// screens (spec 037), by the record's own evidence or else the
    /// registered plan, and otherwise the step it names.
    fn owner(&self, step: &'a str) -> &'a str {
        let screens = |g: &&GenerationEvidence| {
            g.items
                .iter()
                .flat_map(|i| i.generated.keys())
                .any(|f| output_screen_step(&g.step, f) == step)
        };
        self.evidence
            .and_then(|e| e.generation.as_ref()?.iter().find(screens))
            .map(|g| g.step.as_str())
            .or_else(|| output_screen_binding(self.plan?, step).map(|(id, _)| id))
            .unwrap_or(step)
    }

    fn generation(&self, step: &str) -> Option<&GenerationEvidence> {
        self.evidence?
            .generation
            .as_ref()?
            .iter()
            .find(|g| g.step == step)
    }

    fn extraction(&self, step: &str) -> Option<&'a ExtractionEvidence> {
        self.evidence?
            .extraction
            .as_ref()?
            .iter()
            .find(|e| e.step == step)
    }

    fn acceptance(&self, step: &str) -> Option<&'a AcceptanceEvidence> {
        self.evidence?
            .acceptance
            .as_ref()?
            .iter()
            .find(|a| a.step == step)
    }

    fn acquisition(&self, step: &str) -> Option<&'a AcquisitionEvidence> {
        self.evidence?
            .acquisitions
            .as_ref()?
            .iter()
            .find(|a| a.step == step)
    }

    fn operation(&self, step: &str) -> Option<&'static str> {
        if self.extraction(step).is_some() {
            return Some(operation_name(Operation::Extract));
        }
        match self.step_body(step)? {
            StepBody::Semantic(s) => Some(operation_name(s.operation)),
            StepBody::Generate(_) => Some(operation_name(Operation::Generate)),
            StepBody::Extract(_) => Some(operation_name(Operation::Extract)),
            StepBody::Rank(_) => Some(operation_name(Operation::Rank)),
            _ => None,
        }
    }

    /// The class of a judgment value of `shape`: the strictest under the
    /// policy of everything its lineage was made from (028, 3.3.2).
    fn value_class(&self, policy: &RedactionPolicy, shape: ValueShape) -> FieldClass {
        self.value_class_with(policy, shape, Some(&BTreeSet::new()))
    }

    /// The same for a value whose options came from the inputs `options`,
    /// which its lineage does not name; `None` when their source is unknown.
    fn value_class_with(
        &self,
        policy: &RedactionPolicy,
        shape: ValueShape,
        options: Option<&BTreeSet<String>>,
    ) -> FieldClass {
        let Some(ev) = self.evidence else {
            return FieldClass::AttributedClaim;
        };
        let lineage = &ev.judgment.lineage;
        let inputs = lineage.inputs.iter().chain(options.into_iter().flatten());
        let mut classes = value_classes(
            shape,
            ev,
            inputs.map(String::as_str),
            lineage.steps.iter().map(String::as_str),
        );
        if options.is_none() {
            classes.insert(FieldClass::AttributedClaim);
        }
        policy.strictest_class(classes)
    }

    /// The class of the parameter `name` of the proposal `action`.
    fn param_class(
        &self,
        policy: &RedactionPolicy,
        action: &str,
        name: &str,
        v: &OutValue,
    ) -> FieldClass {
        let mut shape = ValueShape::from(v);
        let mut given = Some(BTreeSet::new());
        if options::has_option(v)
            && let Some(ev) = self.evidence
        {
            given = options::inputs(self.plan, ev, action, name);
            let declared = given.as_ref().is_some_and(BTreeSet::is_empty);
            if shape == ValueShape::Closed && !declared {
                shape = ValueShape::Other;
            }
        }
        self.value_class_with(policy, shape, given.as_ref())
    }
}

/// The evidence rows of `step`, one per instance.
fn rows<'a, 's>(
    ev: &'a EvidenceRecord,
    step: &'s str,
) -> impl Iterator<Item = &'a StepEvidence> + use<'a, 's> {
    ev.steps.iter().filter(move |s| s.step == step)
}

/// Whether `step` is the exact helper that lists a screening step's items
/// (spec 035; spec 081, 3.2). It is in the compiled plan, not the definition.
fn is_screen_items(plan: &Plan, step: &str) -> bool {
    let Some(screen) = step.strip_suffix(":items") else {
        return false;
    };
    plan.screening
        .iter()
        .flat_map(|s| &s.steps)
        .any(|s| s.step == screen)
        && plan
            .steps
            .iter()
            .any(|s| s.id == step && matches!(s.detail, PlanStepDetail::Exact { .. }))
}

/// What a request of a model ranking presents, by the planner's instance
/// name (spec 039, 3.5): `perm/<order>`, `cand/<candidate id>` or
/// `pair/<comparison>/<order>`. `None` for an instance of another form.
fn rank_request(r: &RequestRecord) -> Option<&str> {
    let [instance] = &r.instance[..] else {
        return None;
    };
    let (form, _) = instance.split_once('/')?;
    ["perm", "cand", "pair"].contains(&form).then_some(form)
}

/// Whether a selection of this decision took an entry from its backfill.
pub(crate) fn backfilled(rec: &RunRecord) -> bool {
    let CoreEvidence::Recorded(ev) = &rec.core else {
        return false;
    };
    ev.steps
        .iter()
        .filter_map(|s| s.selection.as_ref())
        .flat_map(|s| &s.entries)
        .any(|e| e.origin == SelectionOrigin::Backfill)
}

fn verdict_name(v: &ScreenVerdict) -> &'static str {
    match v {
        ScreenVerdict::Pass => "pass",
        ScreenVerdict::Blocked => "blocked",
        ScreenVerdict::Unavailable { .. } => "unavailable",
        ScreenVerdict::Empty => "empty",
    }
}

/// The kind name of a step. The match is exhaustive, so a new kind needs its
/// rows here before it can be projected (spec 081, 3.11.2).
fn known_kind(body: &StepBody) -> &'static str {
    match body {
        StepBody::Exact(_) => "exact",
        StepBody::Semantic(s) => operation_name(s.operation),
        StepBody::Generate(_) => "generate",
        StepBody::Acquire(_) => "acquire",
        StepBody::Widen(_) => "widen",
        StepBody::Rank(_) => "rank",
        StepBody::Select(_) => "select",
        StepBody::Extract(_) => "extract",
        StepBody::AcceptModelDerived(_) => "accept_model_derived",
        StepBody::Corroborate(_) => "corroborate",
    }
}

fn operation_name(op: Operation) -> &'static str {
    match op {
        Operation::Classify => "classify",
        Operation::Proposition => "proposition",
        Operation::Rubric => "rubric",
        Operation::Rank => "rank",
        Operation::Generate => "generate",
        Operation::Extract => "extract",
    }
}

/// The variant name, its fields or facts, and its detail (3.5.4).
fn unresolved_parts(u: &Unresolved) -> (&'static str, Option<&[String]>, Option<&str>) {
    let fields = match u {
        Unresolved::MissingEvidence { fields }
        | Unresolved::StaleEvidence { fields }
        | Unresolved::InvalidInput { fields, .. }
        | Unresolved::InsufficientGrade { fields } => Some(fields.as_slice()),
        Unresolved::Conflict { facts } => Some(facts.as_slice()),
        _ => None,
    };
    let detail = match u {
        Unresolved::InvalidInput { detail, .. }
        | Unresolved::BackendUnavailable { detail }
        | Unresolved::InvalidBackendOutput { detail } => Some(detail.as_str()),
        _ => None,
    };
    (u.kind().name(), fields, detail)
}

/// An outcome parameter as an attribute value. Scalars keep their kind; a composite value is its
/// record canonical JSON, never converted.
fn param_value(v: &OutValue) -> TraceValue {
    match v {
        OutValue::Bool(b) => TraceValue::Bool(*b),
        OutValue::Enum(s) | OutValue::Text(s) => TraceValue::Str(s.clone()),
        OutValue::Integer(i) => TraceValue::Int(*i),
        OutValue::Decimal(d) => TraceValue::Str(d.to_string()),
        OutValue::Timestamp(t) => TraceValue::Int(t.as_ms()),
        OutValue::Duration(d) => num(d.0),
        other => TraceValue::Str(
            rustev_contract::canonical::record_canonical_bytes(other)
                .ok()
                .and_then(|b| String::from_utf8(b).ok())
                .unwrap_or_else(|| "null".into()),
        ),
    }
}

/// Project one delivered run record (3.5). A record schema, judgment
/// outcome or step kind this schema version does not know is
/// [`ProjectionUnknown`].
pub fn project(
    input: &ProjectionInput<'_>,
    redactor: &Redactor,
    ids: &mut dyn IdSource,
) -> Result<Projected, ProjectionUnknown> {
    let rec = input.record;
    if !RUN_SCHEMAS.contains(&rec.schema.as_str()) {
        return Err(unknown(format!("run record {}", rec.schema)));
    }
    let evidence = match &rec.core {
        CoreEvidence::Recorded(ev) => {
            if ![schema::EVIDENCE, schema::EVIDENCE_V2].contains(&ev.schema.as_str())
                || ![schema::JUDGMENT, schema::JUDGMENT_V2].contains(&ev.judgment.schema.as_str())
            {
                return Err(unknown(format!(
                    "{} with {}",
                    ev.schema, ev.judgment.schema
                )));
            }
            Some(ev.as_ref())
        }
        CoreEvidence::NotProduced => None,
    };
    if let Some(p) = input.plan
        && ![schema::PLAN, schema::PLAN_V3].contains(&p.schema.as_str())
    {
        return Err(unknown(format!("plan {}", p.schema)));
    }

    let a = input.anchor.unix_nanos;
    let root_start = a.saturating_add(ms_to_nanos(rec.timing.queued_ms));
    let root_end = a
        .saturating_add(ms_to_nanos(rec.timing.elapsed_ms))
        .max(root_start);
    let ctx = Ctx {
        evidence,
        plan: input.plan,

        anchor_kind: input.anchor.kind,
    };
    let mut facts = Facts {
        termination: name_of(&rec.termination),
        plan_id: rec.plan_id.to_string(),
        elapsed_ms: rec.timing.elapsed_ms,
        final_cost: name_of(&rec.cost.final_cost),
        cost_units: rec.cost.observed.saturating_add(rec.cost.estimated),
        ..Facts::default()
    };

    if let Some(entries) = evidence.and_then(|e| e.screening.as_ref()) {
        facts.screening = entries
            .iter()
            .map(|e| (e.entry.clone(), verdict_name(&e.verdict).into()))
            .collect();
    }
    if evidence.is_some_and(|e| e.screening.is_some())
        || input.plan.is_some_and(|p| p.screening.is_some())
        || rec.requests.iter().any(|r| r.screen.is_some())
    {
        facts.screening_units = Some(
            rec.requests
                .iter()
                .filter_map(|r| r.screen.as_ref())
                .fold(0u64, |sum, r| sum.saturating_add(r.units.charged)),
        );
    }

    // The root.
    let mut root = Draft {
        name: span::DECISION,
        span_id: input.root.span_id,
        parent: input.root.parent_span_id,
        kind: SpanKind::Internal,
        start: root_start,
        end: root_end,
        status: SpanStatus::Unset,
        b: SpanBuilder::new(redactor, input.value_bound),
    };
    root_attributes(&mut root.b, rec, evidence, &ctx, &mut facts, root_start);

    // Steps: one per evidence entry, then any request with no entry (a
    // decision whose evidence was not produced still ran its requests). A
    // generate step has no step evidence and one request per item, repair
    // round and screened output: one span holds them all (spec 080, 3.2). So
    // does one span of a `screen` step, whose rows and requests are one per
    // item for a list entry, and of a model `rank`, whose requests are one
    // per candidate, order or comparison (spec 081, 3.1.2).
    let mut drafts: Vec<Draft<'_>> = vec![root];
    let mut used = vec![false; rec.requests.len()];
    let mut order: Vec<StepRow<'_>> = vec![];
    let take = |used: &mut [bool], step: &str| -> Vec<&RequestRecord> {
        let mut out = vec![];
        for (i, r) in rec.requests.iter().enumerate() {
            if !used[i] && ctx.owner(&r.step) == step {
                used[i] = true;
                out.push(r);
            }
        }
        out
    };
    for se in evidence.map(|e| e.steps.as_slice()).unwrap_or(&[]) {
        if ctx.is_screen(&se.step) || ctx.is_rank(&se.step) {
            if !order.iter().any(|o| o.step == se.step) {
                order.push(StepRow {
                    step: &se.step,
                    evidence: evidence.map_or(vec![], |e| rows(e, &se.step).collect()),
                    requests: take(&mut used, &se.step),
                });
            }
            continue;
        }
        let req = rec
            .requests
            .iter()
            .enumerate()
            .find(|(i, r)| !used[*i] && r.step == se.step && r.instance == se.instance);
        if let Some((i, _)) = req {
            used[i] = true;
        }
        order.push(StepRow {
            step: &se.step,
            evidence: vec![se],
            requests: req.map(|(_, r)| r).into_iter().collect(),
        });
    }
    let generation = evidence.and_then(|e| e.generation.as_deref());
    for g in generation.unwrap_or(&[]) {
        order.push(StepRow {
            step: &g.step,
            evidence: vec![],
            requests: take(&mut used, &g.step),
        });
    }
    for r in &rec.requests {
        let step = ctx.owner(&r.step);
        if ctx.one_span(step) {
            let requests = take(&mut used, step);
            if !requests.is_empty() {
                order.push(StepRow {
                    step,
                    evidence: vec![],
                    requests,
                });
            }
        }
    }
    for (i, r) in rec.requests.iter().enumerate() {
        if !used[i] {
            order.push(StepRow {
                step: &r.step,
                evidence: vec![],
                requests: vec![r],
            });
        }
    }
    let pages = rec.acquisitions.as_deref().unwrap_or(&[]);
    for p in pages {
        if !order.iter().any(|o| o.step == p.step) {
            order.push(StepRow {
                step: &p.step,
                evidence: vec![],
                requests: vec![],
            });
        }
    }
    for row in order {
        let step_id = row.step;
        let generate = ctx.is_generate(step_id);
        let kind = ctx.step_kind(step_id)?;
        // A list `screen`: one request per item, whose id is the instance.
        let per_item = ctx.is_screen(step_id)
            && (row.evidence.iter().any(|s| !s.instance.is_empty())
                || row.requests.iter().any(|r| !r.instance.is_empty()));
        // A ranking's one request is the step's only when its mode is
        // listwise: the others have as many as the pool gives.
        let rank = ctx.is_rank(step_id);
        let many = generate
            || per_item
            || rank && !matches!(&row.requests[..], [r] if rank_request(r) == Some("perm"));
        let step_span = ids.span_id();
        let step_index = drafts.len();
        let mut step = Draft {
            name: span::STEP,
            span_id: step_span,
            parent: Some(input.root.span_id),
            kind: SpanKind::Internal,
            start: root_end,
            end: root_end,
            status: SpanStatus::Unset,
            b: SpanBuilder::new(redactor, input.value_bound),
        };
        // Several requests have no one result to state on their span.
        let req = row.requests.first().copied().filter(|_| !many);
        step_attributes(
            &mut step.b,
            &row.evidence,
            req,
            &kind,
            &ctx,
            step_id,
            &mut facts,
        );
        drafts.push(step);
        let mut window: Option<(u64, u64)> = None;
        for r in row.requests {
            let mut first: Option<u64> = None;
            // A screening request of a generate step generates nothing.
            let operation = ctx
                .operation(step_id)
                .filter(|_| !(generate && r.screen.is_some()));
            for (n, att) in r.attempts.iter().enumerate() {
                let start = a.saturating_add(ms_to_nanos(att.dispatched_ms));
                let end = a.saturating_add(ms_to_nanos(att.ended_ms)).max(start);
                first = Some(first.map_or(start, |f| f.min(start)));
                window = Some(match window {
                    None => (start, end),
                    Some((s, e)) => (s.min(start), e.max(end)),
                });
                let retry_index = r.attempts[..n]
                    .iter()
                    .filter(|p| p.target == att.target)
                    .count() as u64;
                let mut d = Draft {
                    name: span::ATTEMPT,
                    span_id: ids.span_id(),
                    parent: Some(step_span),
                    kind: SpanKind::Internal,
                    start,
                    end,
                    status: SpanStatus::Unset,
                    b: SpanBuilder::new(redactor, input.value_bound),
                };
                let line = drafts.len();
                let genai = attempt_attributes(&mut d, att, r, retry_index, operation, input);
                if ctx.withholds_attempt_id(step_id, r) {
                    // The attempt id holds the item or candidate id, which
                    // is never exported (spec 081, 3.8.3).
                    d.b.remove("rustev.attempt.id");
                }
                facts.attempts.push(AttemptFacts {
                    line,
                    step_kind: kind.clone(),
                    end: attempt_end_name(&att.end).to_string(),
                    backend_id: att.backend_id.clone(),
                    duration_ms: att.ended_ms.saturating_sub(att.dispatched_ms),
                    genai,
                });
                drafts.push(d);
            }
            // Transitions on the step, at the request's start.
            let at = first.unwrap_or(root_end);
            for t in &r.transitions {
                transition_event(&mut drafts[step_index].b, t, at);
                if matches!(t, Transition::Fallback { .. }) {
                    facts.fallbacks += 1;
                }
            }
        }
        // An acquisition step's window is its page requests' (spec 081, 3.3).
        for att in pages
            .iter()
            .filter(|p| p.step == step_id)
            .flat_map(|p| &p.attempts)
        {
            let (start, end) = attempt_window(a, att);
            window = Some(match window {
                None => (start, end),
                Some((s, e)) => (s.min(start), e.max(end)),
            });
        }
        let s = &mut drafts[step_index];
        match window {
            Some((start, end)) => {
                s.start = start;
                s.end = end;
            }
            None => {
                s.b.put("rustev.timing", FieldClass::Enum, "not_recorded".into())
            }
        }
        if let Some(g) = ctx.generation(step_id) {
            let at = s.end;
            generation_attributes(&mut s.b, g, at);
        }
        if ctx.is_screen(step_id) {
            let at = s.end;
            screening_attributes(&mut s.b, ctx.screening(step_id), at);
        }
        if let Some(c) = row.evidence.iter().find_map(|s| s.corroboration.as_ref()) {
            corroboration_attributes(&mut s.b, c);
        }
        if let Some(e) = row.evidence.iter().find_map(|s| s.ranking.as_ref()) {
            ranking_attributes(&mut s.b, e);
        }
        if let Some(e) = row.evidence.iter().find_map(|s| s.selection.as_ref()) {
            selection_attributes(&mut s.b, e);
        }
        if let Some(e) = ctx.extraction(step_id) {
            let at = s.end;
            extraction_attributes(&mut s.b, e, at);
        }
        if let Some(a) = ctx.acceptance(step_id) {
            acceptance_attributes(&mut s.b, a);
        }
        if let Some(e) = ctx.acquisition(step_id) {
            let at = s.end;
            acquisition_attributes(&mut s.b, e, at);
        }
        let step_start = s.start;
        for page in pages.iter().filter(|p| p.step == step_id) {
            let windows = page.attempts.iter().map(|att| attempt_window(a, att));
            let mut d = Draft {
                name: span::ACQUIRE,
                span_id: ids.span_id(),
                parent: Some(step_span),
                kind: SpanKind::Internal,
                start: windows.clone().map(|w| w.0).min().unwrap_or(step_start),
                end: windows.map(|w| w.1).max().unwrap_or(step_start),
                status: SpanStatus::Unset,
                b: SpanBuilder::new(redactor, input.value_bound),
            };
            page_attributes(&mut d.b, page, a);
            drafts.push(d);
        }
    }

    // The policy span, last.
    let mut policy = Draft {
        name: span::POLICY,
        span_id: ids.span_id(),
        parent: Some(input.root.span_id),
        kind: SpanKind::Internal,
        start: root_end,
        end: root_end,
        status: SpanStatus::Unset,
        b: SpanBuilder::new(redactor, input.value_bound),
    };
    policy
        .b
        .put("rustev.timing", FieldClass::Enum, "not_recorded".into());
    if let Some(ev) = evidence {
        policy_attributes(&mut policy.b, ev, &ctx, root_end);
    }
    drafts.push(policy);

    // Lines.
    let trace_id = hex(&input.root.trace_id);
    let mut out = Projected {
        lines: Vec::with_capacity(drafts.len()),
        attributes_cut: 0,
        events_cut: 0,
        facts,
    };
    for (i, mut d) in drafts.into_iter().enumerate() {
        if i == 0 {
            d.b.put_fixed(
                fixed::POLICY_ID,
                TraceValue::Str(redactor.policy_id().to_string()),
            );
            d.b.put_fixed(
                fixed::KEY_ID,
                TraceValue::Str(redactor.key_id().to_string()),
            );
        }
        let line = finish(d, &trace_id, i == 0, &mut out)?;
        out.lines.push(line);
    }
    Ok(out)
}

/// Turn a draft into a line, cutting events (then long values) until the
/// line fits 64 KiB; every cut is counted.
fn finish(
    mut d: Draft<'_>,
    trace_id: &str,
    is_root: bool,
    out: &mut Projected,
) -> Result<TraceLine, ProjectionUnknown> {
    loop {
        if d.b.events_cut > 0 {
            d.b.put("rustev.events_cut", FieldClass::Number, num(d.b.events_cut));
        }
        let mut attributes = d.b.attributes.clone();
        attributes.insert(
            fixed::WITHHELD.to_string(),
            TraceAttr {
                v: TraceValue::StrArray(d.b.withheld.iter().cloned().collect()),
                r: Mark::Allow,
            },
        );
        let line = TraceLine {
            schema: TRACE.to_string(),
            schema_version: SPAN_SCHEMA_VERSION,
            trace_id: trace_id.to_string(),
            span_id: hex(&d.span_id),
            parent_span_id: d.parent.map(|p| hex(&p)),
            name: d.name.to_string(),
            kind: d.kind,
            start_unix_nanos: d.start,
            end_unix_nanos: d.end,
            status: d.status,
            attributes,
            events: d.b.events.clone(),
            resource: is_root.then(resource),
        };
        match line.to_line() {
            Ok(_) => {
                out.attributes_cut += d.b.attributes_cut;
                out.events_cut += d.b.events_cut;
                return Ok(line);
            }
            Err(TraceLineError::TooLong { .. }) if !d.b.events.is_empty() => {
                let drop = d.b.events.len().div_ceil(2);
                d.b.events.truncate(d.b.events.len() - drop);
                d.b.events_cut += drop as u64;
            }
            Err(TraceLineError::TooLong { .. }) => {
                // Only attributes are left: cut every long string to 256
                // bytes. Values are already bounded, so this terminates.
                let mut changed = false;
                for a in d.b.attributes.values_mut() {
                    let (v, cut) = truncate_value(&a.v, 256);
                    if cut {
                        a.v = v;
                        if a.r == Mark::Allow {
                            a.r = Mark::Truncated;
                        }
                        d.b.attributes_cut += 1;
                        changed = true;
                    }
                }
                if !changed {
                    return Err(unknown("a span that cannot fit one line"));
                }
            }
            Err(e) => return Err(unknown(format!("span line: {e}"))),
        }
    }
}

fn resource() -> TraceResource {
    let mut attributes = BTreeMap::new();
    attributes.insert(
        fixed::SCHEMA_VERSION.to_string(),
        TraceAttr {
            v: TraceValue::Int(i64::from(SPAN_SCHEMA_VERSION)),
            r: Mark::Allow,
        },
    );
    TraceResource {
        attributes,
        schema_url: SCHEMA_URL.to_string(),
        scope: TraceScope {
            name: SCOPE_NAME.to_string(),
            version: env!("CARGO_PKG_VERSION").to_string(),
            schema_url: SCHEMA_URL.to_string(),
        },
    }
}

/// The party an actionable outcome addresses (spec 082, 3.2).
pub(crate) const ADDRESSED_TO: &str = "rustev.outcome.addressed_to";

/// The party `rec`'s outcome addresses, when it is one of the three that
/// state one (spec 082, 3.6.1).
pub(crate) fn addressed_to(rec: &RunRecord) -> Option<String> {
    let CoreEvidence::Recorded(ev) = &rec.core else {
        return None;
    };
    let party = match &ev.judgment.outcome {
        Outcome::UnresolvedAction { action, .. } => &action.addressed_to,
        Outcome::Refused { addressed_to, .. } => addressed_to,
        Outcome::NeedsInput(n) => &n.action.addressed_to,
        Outcome::Propose { .. } | Outcome::Escalate { .. } | Outcome::Unresolved(_) => return None,
    };
    Some(name_of(party))
}

fn unresolved_attributes(b: &mut SpanBuilder<'_>, facts: &mut Facts, u: &Unresolved) {
    use FieldClass::*;
    let (kind, fields, detail) = unresolved_parts(u);
    b.put("rustev.outcome.unresolved_reason", Enum, kind.into());
    facts.outcome_unresolved_reason = Some(kind.into());
    if let Some(f) = fields {
        b.put("rustev.outcome.unresolved_fields", PlanMetadata, strs(f));
    }
    if let Some(d) = detail {
        b.put("rustev.outcome.unresolved_detail", FreeTextDetail, d.into());
    }
}

/// The action of an outcome (spec 082, 3.2). A remediation's parameters and
/// an override's reason are never read (3.5).
fn action_attributes(b: &mut SpanBuilder<'_>, a: &Action) {
    use FieldClass::*;
    b.put(ADDRESSED_TO, Enum, name_of(&a.addressed_to).into());
    b.put(
        "rustev.outcome.computed_party",
        Enum,
        name_of(&a.computed).into(),
    );
    let by = match &a.override_ {
        Override::None => "none".into(),
        Override::Applied { basis, .. } => name_of(basis),
    };
    b.put("rustev.outcome.override", Enum, by.into());
    b.put(
        "rustev.outcome.remediation",
        PlanMetadata,
        remediation_code(&a.remediation).into(),
    );
    b.put("rustev.outcome.transient", Enum, a.transient.into());
    let causes: BTreeSet<String> = a.caused_by.iter().map(|c| cause_kind(c).into()).collect();
    b.put(
        "rustev.outcome.causes",
        Enum,
        strs(&causes.into_iter().collect::<Vec<_>>()),
    );
}

/// The keys of one refusal's event (spec 082, 3.3).
fn refusal(r: &Refusal) -> Vec<(&'static str, FieldClass, TraceValue)> {
    use FieldClass::*;
    let a = &r.action;
    vec![
        ("check", PlanMetadata, r.check.as_str().into()),
        ("subject", PlanMetadata, r.subject.as_str().into()),
        ("addressed_to", Enum, name_of(&a.addressed_to).into()),
        (
            "remediation",
            PlanMetadata,
            remediation_code(&a.remediation).into(),
        ),
        ("transient", Enum, a.transient.into()),
    ]
}

fn remediation_code(r: &Remediation) -> &str {
    match r {
        Remediation::None => "none",
        Remediation::Some { code, .. } => code,
    }
}

/// A cause's kind, never its field, step, resource or site.
fn cause_kind(c: &Cause) -> &'static str {
    match c {
        Cause::Input { .. } => "input",
        Cause::Backend { .. } => "backend",
        Cause::Budget { .. } => "budget",
        Cause::Deadline => "deadline",
        Cause::Capability { .. } | Cause::CapabilityStep { .. } => "capability",
        Cause::Policy { .. } => "policy",
    }
}

fn root_attributes(
    b: &mut SpanBuilder<'_>,
    rec: &RunRecord,
    evidence: Option<&EvidenceRecord>,
    ctx: &Ctx<'_>,
    facts: &mut Facts,
    root_start: u64,
) {
    use FieldClass::*;
    b.put("rustev.decision.id", Id, rec.decision_id.as_str().into());
    b.put("rustev.plan.id", PlanMetadata, rec.plan_id.as_str().into());
    b.put(
        "rustev.execution.policy_id",
        PlanMetadata,
        match &rec.execution {
            RecordedExecution::None => "none".into(),
            RecordedExecution::Declared(id) => id.as_str().into(),
        },
    );
    b.put("rustev.termination", Enum, facts.termination.clone().into());
    match evidence {
        None => {
            b.put("rustev.outcome", Enum, "not_produced".into());
            facts.outcome = "not_produced".into();
        }
        Some(ev) => {
            b.put(
                "rustev.definition.id",
                PlanMetadata,
                ev.definition_id.as_str().into(),
            );
            b.put(
                "rustev.snapshot.id",
                ContentDigest,
                ev.snapshot_id.as_str().into(),
            );
            let j = &ev.judgment;
            let outcome = match &j.outcome {
                Outcome::Propose { action, params } => {
                    b.put(
                        "rustev.outcome.action",
                        PlanMetadata,
                        action.as_str().into(),
                    );
                    let policy = b.redactor.policy();
                    let classes: Vec<_> = params
                        .iter()
                        .map(|(name, v)| ctx.param_class(policy, action, name, v))
                        .collect();
                    for ((name, v), class) in params.iter().zip(classes) {
                        b.put(&format!("{PARAM_PREFIX}{name}"), class, param_value(v));
                    }
                    "propose"
                }
                Outcome::Escalate { reason } => {
                    b.put(
                        "rustev.outcome.escalate_reason",
                        PlanMetadata,
                        reason.as_str().into(),
                    );
                    "escalate"
                }
                Outcome::Unresolved(u) => {
                    unresolved_attributes(b, facts, u);
                    "unresolved"
                }
                Outcome::UnresolvedAction { reason, action } => {
                    unresolved_attributes(b, facts, reason);
                    action_attributes(b, action);
                    "unresolved"
                }
                Outcome::Refused {
                    refusals,
                    addressed_to,
                } => {
                    b.put(ADDRESSED_TO, Enum, name_of(addressed_to).into());
                    b.put(
                        "rustev.outcome.refusals",
                        Number,
                        num(refusals.len() as u64),
                    );
                    for r in refusals {
                        b.event(event::REFUSAL, root_start, refusal(r));
                    }
                    "refused"
                }
                Outcome::NeedsInput(n) => {
                    action_attributes(b, &n.action);
                    b.put(
                        "rustev.outcome.needs_input.fields",
                        PlanMetadata,
                        strs(&n.fields),
                    );
                    let ids: Vec<String> = n.questions.iter().map(|q| q.id.clone()).collect();
                    b.put(
                        "rustev.outcome.needs_input.questions",
                        PlanMetadata,
                        strs(&ids),
                    );
                    "needs_input"
                }
            };
            facts.outcome = outcome.into();
            b.put("rustev.outcome", Enum, outcome.into());
            if let Some(g) = &ev.generation {
                b.put("rustev.text_origin", Enum, decision_text_origin(g).into());
            }
            b.put("rustev.derivation", Enum, name_of(&j.derivation).into());
            b.put(
                "rustev.lineage.inputs",
                PlanMetadata,
                strs(&j.lineage.inputs),
            );
            b.put("rustev.lineage.steps", PlanMetadata, strs(&j.lineage.steps));
            for i in &ev.inputs {
                let mut attrs = vec![("field", PlanMetadata, i.field.as_str().into())];
                match &i.status {
                    InputStatus::Resolved {
                        provenance,
                        as_of_ms,
                        source,
                    } => {
                        attrs.push(("status", Enum, "resolved".into()));
                        attrs.push(("provenance", Enum, name_of(provenance).into()));
                        attrs.push(("as_of_ms", Number, TraceValue::Int(as_of_ms.as_ms())));
                        attrs.push(("source", Id, source.as_str().into()));
                    }
                    InputStatus::Unresolved(u) => {
                        attrs.push(("status", Enum, "unresolved".into()));
                        attrs.push(("unresolved_reason", Enum, u.kind().name().into()));
                    }
                }
                b.event(event::INPUT, root_start, attrs);
            }
            for n in &j.notices {
                b.event(
                    event::NOTICE,
                    root_start,
                    vec![
                        ("kind", Enum, name_of(&n.kind).into()),
                        ("subject", PlanMetadata, n.subject.as_str().into()),
                        ("reason", PlanMetadata, n.reason.as_str().into()),
                    ],
                );
            }
        }
    }
    let c = &rec.cost;
    b.put("rustev.cost.mode", Enum, name_of(&c.mode).into());
    b.put("rustev.cost.final", Enum, name_of(&c.final_cost).into());
    b.put("rustev.cost.limit", Number, num(c.limit));
    b.put("rustev.cost.observed", Number, num(c.observed));
    b.put("rustev.cost.estimated", Number, num(c.estimated));
    b.put("rustev.cost.liability", Number, num(c.liability));
    b.put(
        "rustev.cost.bound_violations",
        Number,
        num(c.bound_violations),
    );
    b.put(
        "rustev.cost.within_guaranteed_cap",
        Enum,
        c.within_guaranteed_cap.into(),
    );
    let t = &rec.timing;
    b.put("rustev.timing.queued_ms", Number, num(t.queued_ms));
    b.put("rustev.timing.elapsed_ms", Number, num(t.elapsed_ms));
    b.put("rustev.timing.deadline_ms", Number, num(t.deadline_ms));
    b.put(
        "rustev.timing.deadline_expired",
        Enum,
        t.deadline_expired.into(),
    );
    b.put(
        "rustev.deadline.remaining_ms",
        Number,
        num(t.deadline_ms.saturating_sub(t.elapsed_ms)),
    );
    b.put("rustev.time_anchor", Enum, ctx.anchor_kind.name().into());
}

fn step_attributes(
    b: &mut SpanBuilder<'_>,
    rows: &[&StepEvidence],
    req: Option<&RequestRecord>,
    kind: &str,
    ctx: &Ctx<'_>,
    step_id: &str,
    facts: &mut Facts,
) {
    use FieldClass::*;
    b.put("rustev.step.id", PlanMetadata, step_id.into());
    // A screened item's or a candidate's id is never exported (spec 081,
    // 3.8.3).
    let instance = rows
        .first()
        .map(|s| &s.instance)
        .or(req.map(|r| &r.instance));
    if let Some(inst) = instance.filter(|i| !i.is_empty() && !ctx.withholds_instance(step_id, req))
    {
        b.put("rustev.step.instance", Id, strs(inst));
    }
    b.put("rustev.step.kind", Enum, kind.into());
    if let Some(p) = ctx.plan
        && let Some(ps) = p.steps.iter().find(|s| s.id == step_id)
    {
        match &ps.detail {
            PlanStepDetail::Exact { op, version } => b.put(
                "rustev.step.operator",
                PlanMetadata,
                format!("{op}@{version}").into(),
            ),
            PlanStepDetail::Semantic(s) => b.put(
                "rustev.step.backend_id",
                PlanMetadata,
                s.backend_id.as_str().into(),
            ),
            PlanStepDetail::Unsupported { .. }
            | PlanStepDetail::Corroborate
            | PlanStepDetail::Acquire
            | PlanStepDetail::Widen
            | PlanStepDetail::Generate(_)
            | PlanStepDetail::Extract(_)
            | PlanStepDetail::AcceptModelDerived(_)
            | PlanStepDetail::Rank(_)
            | PlanStepDetail::Select(_) => {}
        }
    }
    // Of several rows, only what they all state.
    let mut stated: Option<BTreeMap<&str, String>> = None;
    for s in rows {
        let row = match &s.status {
            StepStatus::Skipped { .. } => {
                BTreeMap::from([("rustev.step.status", "skipped".to_string())])
            }
            StepStatus::Resolved { kind, derivation } => BTreeMap::from([
                ("rustev.step.status", "resolved".to_string()),
                ("rustev.step.value_kind", kind.clone()),
                ("rustev.step.derivation", name_of(derivation)),
            ]),
            StepStatus::Unresolved(u) => {
                let k = u.kind().name();
                facts.step_unresolved_reasons.push(k.into());
                BTreeMap::from([
                    ("rustev.step.status", "unresolved".to_string()),
                    ("rustev.step.unresolved_reason", k.to_string()),
                ])
            }
        };
        stated = Some(match stated {
            None => row,
            Some(mut all) => {
                all.retain(|k, v| row.get(k) == Some(v));
                all
            }
        });
    }
    for (field, value) in stated.unwrap_or_default() {
        b.put(field, Enum, value.into());
    }
    if let Some(r) = req {
        match &r.result {
            RequestResult::Output { target } => {
                b.put("rustev.step.result", Enum, "output".into());
                b.put("rustev.step.target", Number, num(u64::from(*target)));
            }
            RequestResult::Failed(_) => b.put("rustev.step.result", Enum, "failed".into()),
            RequestResult::Withdrawn => {}
            RequestResult::NotSupplied => b.put("rustev.step.result", Enum, "not_supplied".into()),
        }
        if let Some(o) = &r.optimization {
            b.put(
                "rustev.step.optimization.outcome",
                Enum,
                name_of(&o.outcome).into(),
            );
            b.put(
                "rustev.step.optimization.mechanism",
                Enum,
                name_of(&o.mechanism).into(),
            );
        }
        if let Some(from) = r.supplied_from()
            && let Some(id) = from.reused_from
            && !ctx.withholds_attempt_id(step_id, r)
        {
            b.put("rustev.step.reused_from", Id, id.into());
        }
    }
}

/// The decision's text origin (spec 080, 3.2): the contract's rule for a
/// text result, over the fields of every generate step together.
fn decision_text_origin(entries: &[GenerationEvidence]) -> &'static str {
    let sum =
        |f: fn(&GenerationEvidence) -> u64| entries.iter().map(f).fold(0u64, u64::saturating_add);
    let model = sum(|g| g.counts.generated.saturating_add(g.counts.repaired));
    let backstop = sum(|g| g.counts.backstop);
    let absent = sum(|g| g.counts.absent);
    match (model, backstop, absent) {
        (0, 0, _) => "none",
        (_, 0, 0) => "generated",
        (0, _, _) => "backstop",
        _ => "partial",
    }
}

/// A generate step's evidence (spec 080, 3.2): its state, origins and
/// counts, then one event per item and field and one per notice. The
/// evidence's value and context digests are never read here (I-1).
fn generation_attributes(b: &mut SpanBuilder<'_>, g: &GenerationEvidence, at: u64) {
    use FieldClass::*;
    let state = match &g.state {
        GenerationState::Ran => "ran",
        GenerationState::Skipped { reason } => {
            // The unresolved source's own detail is not exported.
            let reason = match reason {
                GenerationSkipReason::OutcomeNotMatched => "outcome_not_matched",
                GenerationSkipReason::SourceUnresolved(_) => "source_unresolved",
            };
            b.put("rustev.generation.skip_reason", Enum, reason.into());
            "skipped"
        }
    };
    b.put("rustev.generation.state", Enum, state.into());
    b.put(
        "rustev.generation.text_origin",
        Enum,
        name_of(&g.text_origin).into(),
    );
    b.put("rustev.generation.items", Number, num(g.items.len() as u64));
    b.put(
        "rustev.generation.notices",
        Number,
        num(g.notices.len() as u64),
    );
    let c = &g.counts;
    for (origin, n) in [
        ("generated", c.generated),
        ("repaired", c.repaired),
        ("backstop", c.backstop),
        ("absent", c.absent),
    ] {
        b.put(&format!("rustev.generation.count.{origin}"), Number, num(n));
    }
    for (reason, n) in &c.reasons {
        b.put(
            &format!("rustev.generation.count.reason.{}", name_of(reason)),
            Number,
            num(*n),
        );
    }
    for item in &g.items {
        for (name, f) in &item.generated {
            let (origin, reason) = match &f.origin {
                FieldOrigin::Generated => ("generated", None),
                FieldOrigin::Repaired => ("repaired", None),
                FieldOrigin::Backstop { reason } => ("backstop", Some(reason)),
                FieldOrigin::Absent { reason } => ("absent", Some(reason)),
            };
            let source = match &f.source {
                TextSource::Fresh => "fresh",
                TextSource::ServedFromCache { .. } => "served_from_cache",
            };
            let mut attrs = vec![
                ("item", Id, strs(&item.id)),
                ("field", PlanMetadata, name.as_str().into()),
                ("origin", Enum, origin.into()),
                ("source", Enum, source.into()),
                ("truncated", Enum, f.truncated.into()),
            ];
            if let Some(reason) = reason {
                attrs.push(("reason", Enum, name_of(reason).into()));
            }
            if let Some(n) = f.byte_length {
                attrs.push(("byte_length", Number, num(n)));
            }
            b.event(event::TEXT_FIELD, at, attrs);
        }
    }
    for n in &g.notices {
        b.event(
            event::NOTICE,
            at,
            vec![
                ("kind", Enum, name_of(&n.kind).into()),
                ("step", PlanMetadata, n.step.as_str().into()),
            ],
        );
    }
}

/// A `screen` step's evidence (spec 081, 3.2): counts by verdict, then one
/// event per screened value. The text digest, item id and categories are
/// never read here (I-1).
fn screening_attributes<'a>(
    b: &mut SpanBuilder<'_>,
    entries: impl Iterator<Item = &'a ScreeningEvidence>,
    at: u64,
) {
    use FieldClass::*;
    let mut counts = BTreeMap::from([
        ("pass", 0),
        ("blocked", 0),
        ("unavailable", 0),
        ("empty", 0),
    ]);
    let mut entry = None;
    for e in entries {
        let verdict = verdict_name(&e.verdict);
        *counts.entry(verdict).or_insert(0) += 1;
        entry = Some(&e.entry);
        b.event(
            event::SCREENING_RESULT,
            at,
            vec![
                ("field", PlanMetadata, e.field.as_str().into()),
                ("verdict", Enum, verdict.into()),
                ("consequence", Enum, name_of(&e.consequence).into()),
            ],
        );
    }
    // No evidence of this step, no counts: never zeros.
    let Some(entry) = entry else {
        return;
    };
    b.put(
        "rustev.screening.entry",
        PlanMetadata,
        entry.as_str().into(),
    );
    for (verdict, n) in counts {
        b.put(&format!("rustev.screening.count.{verdict}"), Number, num(n));
    }
}

/// A `rank` step's evidence (spec 081, 3.6): its mode and counts. No
/// candidate's id, position, score or win is read here (3.8).
fn ranking_attributes(b: &mut SpanBuilder<'_>, e: &RankingEvidence) {
    use FieldClass::*;
    // An unresolved ranking has no counts, never zeros.
    let Some(r) = &e.ranking else {
        return;
    };
    let mode = match &r.mode {
        RankMode::Listwise { .. } => "listwise",
        RankMode::Pointwise => "pointwise",
        RankMode::Pairwise { .. } => "pairwise",
    };
    b.put("rustev.ranking.mode", Enum, mode.into());
    b.put("rustev.ranking.partial", Enum, r.partial.into());
    let mut counts = vec![
        ("count.pool", r.pool.len() as u64),
        ("count.ranked", r.entries.len() as u64),
        ("count.unranked", r.unranked.len() as u64),
        ("count.dropped", r.dropped.len() as u64),
        ("score_disagreements", r.score_disagreements),
    ];
    if let Some(p) = &r.pairwise {
        counts.push(("comparisons", p.issued));
        counts.push(("inconsistent_pairs", p.inconsistent_pairs));
        if let CycleCount::Count(n) = p.cyclic_triples {
            counts.push(("cyclic_triples", n));
        }
    }
    for (name, n) in counts {
        b.put(&format!("rustev.ranking.{name}"), Number, num(n));
    }
}

fn selection_attributes(b: &mut SpanBuilder<'_>, s: &Selection) {
    use FieldClass::*;
    let of = |o| s.entries.iter().filter(|e| e.origin == o).count() as u64;
    for (name, n) in [
        ("k", s.k),
        ("shortfall", s.shortfall),
        ("count.model", of(SelectionOrigin::Model)),
        ("count.backfill", of(SelectionOrigin::Backfill)),
    ] {
        b.put(&format!("rustev.selection.{name}"), Number, num(n));
    }
    let model = match &s.model {
        SelectionModel::Ranked { .. } => "ranked",
        SelectionModel::Failed { .. } => "failed",
    };
    let backfill = match &s.backfill {
        SelectionBackfill::None => "none",
        SelectionBackfill::NotNeeded => "not_needed",
        SelectionBackfill::Used { .. } => "used",
        SelectionBackfill::Unresolved { .. } => "unresolved",
    };
    b.put("rustev.selection.model", Enum, model.into());
    b.put("rustev.selection.backfill", Enum, backfill.into());
}

/// An attempt's start and end, from the decision's anchor.
fn attempt_window(anchor: u64, att: &AcquisitionAttempt) -> (u64, u64) {
    let at = |ms| anchor.saturating_add(ms_to_nanos(ms));
    let start = at(att.dispatched_ms);
    (start, at(att.ended_ms).max(start))
}

fn acquisition_attributes(b: &mut SpanBuilder<'_>, e: &AcquisitionEvidence, at: u64) {
    use FieldClass::*;
    let outcome = match &e.outcome {
        AcquisitionOutcome::Resolved => "resolved",
        AcquisitionOutcome::Skipped { guard } => {
            b.put(
                "rustev.acquisition.guard",
                PlanMetadata,
                guard.as_str().into(),
            );
            "skipped"
        }
        // The step's own status names the reason.
        AcquisitionOutcome::Unresolved(_) => "unresolved",
    };
    b.put("rustev.acquisition.outcome", Enum, outcome.into());
    b.put(
        "rustev.acquisition.stopped_by",
        Enum,
        name_of(&e.stopped_by).into(),
    );
    b.put("rustev.acquisition.truncated", Number, num(e.truncated));
    b.put(
        "rustev.acquisition.items",
        Number,
        num(e.items.len() as u64),
    );
    // An `acquire` step has one unnamed tier, which its span already states.
    if e.kind != AcquisitionKind::Widen {
        return;
    }
    for t in &e.tiers {
        let outcome = match &t.outcome {
            TierOutcome::Ok => "ok",
            TierOutcome::Empty => "empty",
            TierOutcome::Failed { .. } => "failed",
            TierOutcome::Skipped => "skipped",
            TierOutcome::NotNeeded => "not_needed",
        };
        b.event(
            event::WIDEN_TIER,
            at,
            vec![
                ("tier", PlanMetadata, t.name.as_str().into()),
                ("outcome", Enum, outcome.into()),
                ("source", PlanMetadata, t.source.as_str().into()),
                ("operation", PlanMetadata, t.operation.as_str().into()),
                ("relaxation", Number, num(t.relaxation)),
                ("items_received", Number, num(t.items_received)),
                ("unique_items_added", Number, num(t.unique_items_added)),
                ("duplicates", Number, num(t.duplicates)),
                ("pages", Number, num(t.pages.len() as u64)),
            ],
        );
    }
}

/// One page request: its span's attributes, and an event per attempt.
fn page_attributes(b: &mut SpanBuilder<'_>, p: &AcquisitionRecord, anchor: u64) {
    use FieldClass::*;
    b.put(
        "rustev.acquisition.tier_index",
        Number,
        num(u64::from(p.tier)),
    );
    b.put("rustev.acquisition.page", Number, num(u64::from(p.page)));
    let result = match &p.result {
        AcquisitionResult::Page => "page",
        AcquisitionResult::Failed(_) => "failed",
        AcquisitionResult::NotSupplied => "not_supplied",
    };
    b.put("rustev.acquisition.result", Enum, result.into());
    let cache = match p.cache {
        AcquisitionCache::None => "none",
        AcquisitionCache::Hit { age_ms } => {
            b.put("rustev.acquisition.cache.age_ms", Number, num(age_ms));
            "hit"
        }
        AcquisitionCache::Stored => "stored",
    };
    b.put("rustev.acquisition.cache", Enum, cache.into());
    b.put(
        "rustev.acquisition.attempts",
        Number,
        num(p.attempts.len() as u64),
    );
    if p.attempts.is_empty() {
        b.put("rustev.timing", Enum, "not_recorded".into());
    }
    for att in &p.attempts {
        let (charge, units) = match att.cost.charge {
            Charge::Observed { units } => ("observed", Some(units)),
            Charge::Estimated { units } => ("estimated", Some(units)),
            Charge::Unknown => ("unknown", None),
        };
        let mut attrs = vec![
            ("end", Enum, name_of(&att.end).into()),
            ("remote_state", Enum, name_of(&att.remote).into()),
            (
                "cancellation",
                Enum,
                cancellation_name(&att.cancellation).into(),
            ),
            ("charge_kind", Enum, charge.into()),
        ];
        if let Some(n) = units {
            attrs.push(("charge_units", Number, num(n)));
        }
        b.event(
            event::ACQUISITION_ATTEMPT,
            attempt_window(anchor, att).1,
            attrs,
        );
    }
}

fn cancellation_name(c: &Cancellation) -> String {
    match c {
        Cancellation::NotRequested => "not_requested".into(),
        Cancellation::Requested { answer } => name_of(answer),
    }
}

/// A reason's variant name; a request failure's own reason is on the span
/// (spec 081, 3.4).
fn absence_name(r: &AbsenceReason) -> String {
    match r {
        AbsenceReason::RequestFailed { .. } => "request_failed".into(),
        other => name_of(other),
    }
}

fn extraction_attributes(b: &mut SpanBuilder<'_>, e: &ExtractionEvidence, at: u64) {
    use FieldClass::*;
    let (outcome, reason) = match &e.request_outcome {
        ExtractionRequestOutcome::Succeeded => ("succeeded", None),
        ExtractionRequestOutcome::Failed { reason } => ("failed", Some(name_of(reason))),
        ExtractionRequestOutcome::Withheld { reason } => ("withheld", Some(absence_name(reason))),
        ExtractionRequestOutcome::Skipped { reason } => ("skipped", Some(name_of(reason))),
    };
    b.put("rustev.extraction.request_outcome", Enum, outcome.into());
    if let Some(reason) = reason {
        b.put("rustev.extraction.request_reason", Enum, reason.into());
    }
    let fallback = match &e.fallback {
        FallbackIdentity::None => "none",
        FallbackIdentity::Identity(_) => "bound",
    };
    b.put("rustev.extraction.fallback", Enum, fallback.into());
    let mut counts = BTreeMap::from([("extracted", 0), ("fallback", 0), ("absent", 0)]);
    for f in &e.fields {
        let (origin, reason) = match &f.origin {
            ExtractionOrigin::Extracted => ("extracted", None),
            ExtractionOrigin::Fallback => ("fallback", None),
            ExtractionOrigin::Absent { reason } => ("absent", Some(absence_name(reason))),
        };
        *counts.entry(origin).or_insert(0) += 1;
        let mut attrs = vec![
            ("field", PlanMetadata, f.name.as_str().into()),
            ("origin", Enum, origin.into()),
            ("rejected", Number, num(f.rejected.len() as u64)),
        ];
        if let Some(reason) = reason {
            attrs.push(("reason", Enum, reason.into()));
        }
        if let Some(d) = &f.derivation {
            attrs.push(("derivation", Enum, name_of(d).into()));
        }
        b.event(event::EXTRACTION_FIELD, at, attrs);
    }
    for (origin, n) in counts {
        b.put(&format!("rustev.extraction.count.{origin}"), Number, num(n));
    }
}

fn acceptance_attributes(b: &mut SpanBuilder<'_>, a: &AcceptanceEvidence) {
    use FieldClass::*;
    b.put(
        "rustev.acceptance.field",
        PlanMetadata,
        a.field.as_str().into(),
    );
    let outcome = match &a.outcome {
        AcceptanceOutcome::Accepted => "accepted",
        AcceptanceOutcome::PassedThrough => "passed_through",
        AcceptanceOutcome::Dropped { cause } => {
            let cause = match cause {
                AcceptanceFailure::Absence(_) => "absence".into(),
                other => name_of(other),
            };
            b.put("rustev.acceptance.cause", Enum, cause.into());
            "dropped"
        }
        AcceptanceOutcome::Unresolved => "unresolved",
    };
    b.put("rustev.acceptance.outcome", Enum, outcome.into());
    // A fault's detail and a host's producer are not exported.
    let validation = match &a.validation {
        AcceptanceValidation::NotApplied => "not_applied",
        AcceptanceValidation::Passed => "passed",
        AcceptanceValidation::Failed => "failed",
        AcceptanceValidation::Fault(_) => "fault",
    };
    b.put("rustev.acceptance.validation", Enum, validation.into());
    if let Some(origin) = &a.origin {
        let origin = match origin {
            AcceptedOrigin::Supplied => "supplied",
            AcceptedOrigin::Extracted => "extracted",
            AcceptedOrigin::Fallback => "fallback",
            AcceptedOrigin::HostExtracted { .. } => "host_extracted",
        };
        b.put("rustev.acceptance.origin", Enum, origin.into());
    }
}

/// A `corroborate` step's evidence (spec 081, 3.7). The claim's and the
/// reads' digests are never read here (I-1).
fn corroboration_attributes(b: &mut SpanBuilder<'_>, c: &Corroboration) {
    use FieldClass::*;
    for (field, value) in [
        ("rustev.corroboration.outcome", name_of(&c.outcome)),
        (
            "rustev.corroboration.grade_before",
            name_of(&c.grade_before),
        ),
        ("rustev.corroboration.grade_after", name_of(&c.grade_after)),
    ] {
        b.put(field, Enum, value.into());
    }
    for (name, result) in [
        ("supports", CheckResult::Supports),
        ("contradicts", CheckResult::Contradicts),
        ("no_evidence", CheckResult::NoEvidence),
    ] {
        let n = c.checks.iter().filter(|x| x.result == result).count();
        b.put(
            &format!("rustev.corroboration.count.{name}"),
            Number,
            num(n as u64),
        );
    }
}

fn transition_event(b: &mut SpanBuilder<'_>, t: &Transition, at: u64) {
    use FieldClass::*;
    let attrs = match t {
        Transition::Retry {
            after,
            class,
            delay_ms,
        } => vec![
            ("kind", Enum, "retry".into()),
            ("class", Enum, class.name().into()),
            ("after", Number, num(u64::from(*after))),
            ("delay_ms", Number, num(*delay_ms)),
        ],
        Transition::Fallback { after, class, to } => vec![
            ("kind", Enum, "fallback".into()),
            ("class", Enum, class.name().into()),
            ("after", Number, num(u64::from(*after))),
            ("to", Number, num(u64::from(*to))),
        ],
        Transition::Stop { after, reason } => vec![
            ("kind", Enum, "stop".into()),
            ("after", Number, num(u64::from(*after))),
            ("reason", FreeTextDetail, reason.as_str().into()),
        ],
    };
    b.event(event::TRANSITION, at, attrs);
}

fn attempt_end_name(e: &AttemptEnd) -> &'static str {
    match e {
        AttemptEnd::Output => "output",
        AttemptEnd::Failed { .. } => "failed",
        AttemptEnd::Deadline => "deadline",
        AttemptEnd::Cancelled => "cancelled",
    }
}

/// The attempt's attributes; returns its GenAI facts when it has them.
fn attempt_attributes(
    d: &mut Draft<'_>,
    att: &AttemptRecord,
    req: &RequestRecord,
    retry_index: u64,
    operation: Option<&'static str>,
    input: &ProjectionInput<'_>,
) -> Option<GenAiFacts> {
    use FieldClass::*;
    let b = &mut d.b;
    b.put("rustev.attempt.id", Id, att.attempt_id.as_str().into());
    if let Some(n) = att
        .attempt_id
        .rsplit('/')
        .next()
        .and_then(|n| n.parse::<u64>().ok())
    {
        b.put("rustev.attempt.ordinal", Number, num(n));
    }
    b.put("rustev.attempt.retry_index", Number, num(retry_index));
    b.put("rustev.attempt.target", Number, num(u64::from(att.target)));
    b.put(
        "rustev.attempt.backend_id",
        PlanMetadata,
        att.backend_id.as_str().into(),
    );
    b.put(
        "rustev.attempt.artifact",
        PlanMetadata,
        att.artifact.as_str().into(),
    );
    b.put(
        "rustev.attempt.end",
        Enum,
        attempt_end_name(&att.end).into(),
    );
    match &att.end {
        AttemptEnd::Failed { class, detail } => {
            b.put("rustev.attempt.failure_class", Enum, class.name().into());
            b.put("error.type", Enum, class.name().into());
            b.put(
                "rustev.attempt.failure_detail",
                FreeTextDetail,
                detail.as_str().into(),
            );
            d.status = SpanStatus::Error;
        }
        AttemptEnd::Deadline => {
            b.put("error.type", Enum, "deadline".into());
            d.status = SpanStatus::Error;
        }
        AttemptEnd::Output | AttemptEnd::Cancelled => {}
    }
    b.put(
        "rustev.attempt.cancel",
        Enum,
        cancellation_name(&att.cancellation).into(),
    );
    b.put(
        "rustev.attempt.remote_state",
        Enum,
        name_of(&att.remote).into(),
    );
    let (bound, _) = match att.cost.bound {
        CostBound::Bounded { max_units } => ("bounded", Some(max_units)),
        CostBound::Estimated { units } => ("estimated", Some(units)),
        CostBound::Unknown => ("unknown", None),
    };
    b.put("rustev.attempt.cost.bound", Enum, bound.into());
    b.put(
        "rustev.attempt.cost.reserved",
        Number,
        num(att.cost.reserved),
    );
    let (charge, units) = match att.cost.charge {
        Charge::Observed { units } => ("observed", Some(units)),
        Charge::Estimated { units } => ("estimated", Some(units)),
        Charge::Unknown => ("unknown", None),
    };
    b.put("rustev.attempt.charge_kind", Enum, charge.into());
    if let Some(u) = units {
        b.put("rustev.attempt.charge_units", Number, num(u));
    }
    if let Some(o) = &req.optimization {
        if let Some(id) = &o.batch_id {
            b.put("rustev.batch.id", Id, id.as_str().into());
        }
        if let Some(m) = o.batch_member {
            b.put("rustev.batch.member", Number, num(u64::from(m)));
        }
    }

    // GenAI attributes (3.5.4): only for an attempt that joined an exchange
    // record or whose backend id the host mapped to a provider name.
    let exchange = input.exchanges.get(&att.attempt_id);
    let provider = input.bindings.providers.get(&att.backend_id);
    if exchange.is_none() && provider.is_none() {
        return None;
    }
    d.kind = SpanKind::Client;
    let provider = provider.cloned().unwrap_or_else(|| "unknown".into());
    b.put(
        "gen_ai.provider.name",
        ModelIdentity,
        provider.as_str().into(),
    );
    if let Some(op) = operation {
        b.put("gen_ai.operation.name", Enum, op.into());
    }
    let request_model = exchange
        .and_then(|x| x.requested_model.clone())
        .unwrap_or_else(|| att.artifact.to_string());
    b.put(
        "gen_ai.request.model",
        ModelIdentity,
        request_model.as_str().into(),
    );
    let mut facts = GenAiFacts {
        operation: operation.map(str::to_string),
        provider,
        request_model,
        input_tokens: None,
        output_tokens: None,
    };
    let Some(x) = exchange else {
        b.put("gen_ai.response.model", ModelIdentity, "unknown".into());
        b.put("rustev.served.disclosure", Enum, "unknown".into());
        return Some(facts);
    };
    let response_model = match (&x.served.disclosure, &x.served.identity) {
        (Disclosure::Pinned | Disclosure::Reported, Some(id)) => id.clone(),
        _ => "unknown".into(),
    };
    b.put(
        "gen_ai.response.model",
        ModelIdentity,
        response_model.into(),
    );
    b.put(
        "rustev.served.disclosure",
        Enum,
        name_of(&x.served.disclosure).into(),
    );
    if let Some(g) = &x.generation_id {
        b.put("gen_ai.response.id", Id, g.as_str().into());
    }
    if let Some(keys) = input.bindings.usage_keys.get(&att.backend_id) {
        // Absent, never 0, when not reported.
        if let Some(n) = keys.input.as_ref().and_then(|k| x.usage.get(k)) {
            b.put("gen_ai.usage.input_tokens", Number, num(*n));
            facts.input_tokens = Some(*n);
        }
        if let Some(n) = keys.output.as_ref().and_then(|k| x.usage.get(k)) {
            b.put("gen_ai.usage.output_tokens", Number, num(*n));
            facts.output_tokens = Some(*n);
        }
    }
    if let Some(dg) = &x.request_digest {
        b.put(
            "rustev.exchange.request_digest",
            ContentDigest,
            dg.as_str().into(),
        );
    }
    if let Some(dg) = &x.response_digest {
        b.put(
            "rustev.exchange.response_digest",
            ContentDigest,
            dg.as_str().into(),
        );
    }
    if let Some(s) = x.status {
        b.put(
            "rustev.exchange.status",
            Number,
            TraceValue::Int(i64::from(s)),
        );
    }
    b.put("rustev.exchange.bytes_sent", Enum, x.bytes_sent.into());
    b.put("rustev.exchange.late", Enum, x.late.into());
    b.put("rustev.exchange.truncated", Enum, x.truncated.into());
    if !x.route.is_empty() {
        b.put("rustev.exchange.route", ModelIdentity, strs(&x.route));
    }
    if let Some(c) = &x.reported_cost {
        b.put(
            "rustev.exchange.reported_cost",
            Number,
            c.amount.as_str().into(),
        );
        b.put(
            "rustev.exchange.reported_currency",
            Enum,
            c.currency.as_str().into(),
        );
    }
    if let Some(r) = &x.retry_after {
        b.put("rustev.exchange.retry_after", ThirdParty, r.as_str().into());
    }
    for (k, v) in &x.provider_extras {
        b.put(
            &format!("rustev.exchange.extra.{k}"),
            ThirdParty,
            v.as_str().into(),
        );
    }
    if let Some(m) = x.members.iter().find(|m| m.attempt_id == att.attempt_id)
        && let MemberOutcome::Failure { detail, .. } = &m.outcome
    {
        b.put(
            "rustev.exchange.member_detail",
            FreeTextDetail,
            detail.as_str().into(),
        );
    }
    Some(facts)
}

fn policy_attributes(b: &mut SpanBuilder<'_>, ev: &EvidenceRecord, ctx: &Ctx<'_>, at: u64) {
    use FieldClass::*;
    let j = &ev.judgment;
    b.put("rustev.policy.rules_fired", PlanMetadata, strs(&j.trace));
    let Outcome::Propose { params, .. } = &j.outcome else {
        return;
    };
    let class = ctx.value_class(b.redactor.policy(), ValueShape::Other);
    let mut excluded = None::<u64>;
    let mut truncated = None::<u64>;
    let mut excl = |b: &mut SpanBuilder<'_>, list: &[rustev_contract::judgment::Excluded]| {
        *excluded.get_or_insert(0) += list.len() as u64;
        for e in list {
            b.event(
                event::EXCLUDED,
                at,
                vec![
                    ("candidate", Id, e.id.as_str().into()),
                    ("reasons", PlanMetadata, strs(&e.reasons)),
                ],
            );
        }
    };
    for v in params.values() {
        match v {
            OutValue::Filtered(f) => excl(b, &f.excluded),
            OutValue::Shortlist(s) => {
                *truncated.get_or_insert(0) += s.truncated;
                excl(b, &s.excluded);
            }
            OutValue::Ranking(r) => {
                excl(b, &r.excluded);
                for e in &r.entries {
                    b.event(
                        event::POSITION,
                        at,
                        vec![
                            ("position", Number, num(e.position)),
                            ("candidate", Id, e.candidate.as_str().into()),
                            ("score", class, TraceValue::Double(e.score)),
                        ],
                    );
                }
            }
            _ => {}
        }
    }
    if let Some(n) = excluded {
        b.put("rustev.policy.excluded_count", Number, num(n));
    }
    if let Some(n) = truncated {
        b.put("rustev.policy.truncated", Number, num(n));
    }
}
