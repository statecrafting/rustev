//! JSON Schema (draft 2020-12) for every public document type and version
//! (spec 027, 3.2.2), derived from the same type definitions the bounded
//! parser enforces. Emission is pure and deterministic: canonical JSON with
//! sorted keys, byte-identical across runs and targets. The schemas are
//! descriptive; the bounded parser stays the only authority on validity.

use serde_json::{Value, json};

use crate::bounded::ParseLimits;
use crate::parameter::{Enabled, MAX_PARAMETERS, MAX_VARIANTS, NAME_PATTERN, ParameterDecl};
use crate::{Document, schema};

/// A tagged content digest, `sha256:` and 64 lowercase hex digits.
pub(crate) fn digest_schema() -> schemars::Schema {
    schemars::json_schema!({
        "type": "string",
        "pattern": "^sha256:[0-9a-f]{64}$"
    })
}

/// One emitted schema: the file name it is committed under and its
/// canonical bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmittedSchema {
    pub file: String,
    pub bytes: Vec<u8>,
}

/// Versions that share one wire type (judgment 1 and 2, evidence 1 and 2,
/// and the other #76 track pairs) share its schema except for `schema`: the
/// bounded parser reads both versions with that one type and accepts a later
/// version's members under the earlier `schema` string, so a stricter
/// earlier schema would describe something the parser does not enforce.
/// The schema describes the parser; it is never stricter than it (3.2.2).
///
/// The JSON Schema of `T` for the document version `version`: draft
/// 2020-12, `schema` fixed to `version`, the parse limits the bounded parser
/// enforces recorded as `x-rustev-parse-limits` (a schema cannot express
/// byte, depth or value-count bounds), canonical bytes.
/// What every emitted schema says about itself (spec 027, 3.2.2).
const COMMENT: &str = "Descriptive, derived from the types the bounded parser reads; the parser \
is the only authority on validity. Where the parser reads two versions of a document with one \
type, this schema admits what that type admits, including members the later version adds. \
Byte, depth and count bounds are recorded in x-rustev-parse-limits (a string length here counts \
characters, the parser counts bytes), and rules applied when a plan is compiled are stated in \
field descriptions, not enforced here.";

fn emit<T: schemars::JsonSchema + Document>(version: &str, part: Option<&str>) -> EmittedSchema {
    emit_adjusted::<T>(version, part, |_| {})
}

/// [`emit`], with `adjust` applied to the derived schema before the title,
/// comment, version and limits are set: for a document whose parser holds a
/// version rule the shared type cannot express.
fn emit_adjusted<T: schemars::JsonSchema + Document>(
    version: &str,
    part: Option<&str>,
    adjust: impl FnOnce(&mut serde_json::Value),
) -> EmittedSchema {
    let generator = schemars::generate::SchemaSettings::draft2020_12().into_generator();
    let root = generator.into_root_schema_for::<T>();
    let mut v = serde_json::to_value(&root).expect("a schema is JSON");
    adjust(&mut v);
    let title = match part {
        Some(p) => format!("{version} {p}"),
        None => version.to_string(),
    };
    v["title"] = title.clone().into();
    v["$comment"] = COMMENT.into();
    // Every document is an object with a `schema` member; a schema without
    // `properties` would be a defect in the derivation, never skipped. The
    // committed-bytes test emits every document, so such a defect fails it
    // naming the document, before any schema is committed or shipped.
    v.get_mut("properties")
        .and_then(|p| p.as_object_mut())
        .unwrap_or_else(|| panic!("{title}: the derived schema has no properties"))
        .insert(
            "schema".into(),
            serde_json::json!({ "type": "string", "const": version }),
        );
    v["x-rustev-parse-limits"] = limits(&T::LIMITS);
    let file = format!(
        "{}{}.schema.json",
        version.replace('/', "-"),
        part.map(|p| format!(".{p}")).unwrap_or_default()
    );
    let bytes = crate::canonical::canonical_value_bytes(&v).expect("a schema has canonical bytes");
    EmittedSchema { file, bytes }
}

/// The members only `rustev.run/2` carries (spec 020, 3.2). The run
/// record's parser refuses them in every other version and requires the list
/// in version 2, so each run schema states exactly that.
const RUN_V2_MEMBERS: [&str; 2] = ["remote_evidence", "remote_evidence_truncated"];

fn run_members(version: &str) -> impl FnOnce(&mut serde_json::Value) + '_ {
    move |v| {
        if version != schema::RUN_V3 {
            extraction_v1(v, "/$defs/EvidenceRecord/properties");
            v["$defs"]["EvidenceRecord"]["properties"]
                .as_object_mut()
                .unwrap()
                .remove("generation");
            v["$defs"]["EvidenceRecord"]["properties"]
                .as_object_mut()
                .unwrap()
                .remove("acquisitions");
            v["$defs"]["StepEvidence"]["properties"]
                .as_object_mut()
                .unwrap()
                .remove("constructed");
            // Version 1 and 2 documents only; evidence/2 and run/3 keep `ranking` and `selection` (spec 039 3.13).
            if let Some(p) = v["$defs"]["StepEvidence"]["properties"].as_object_mut() {
                p.remove("ranking");
                p.remove("selection");
            }
            v["$defs"]["StepStatus"]["oneOf"]
                .as_array_mut()
                .unwrap()
                .retain(|v| v["properties"].get("skipped").is_none());
            v["properties"]
                .as_object_mut()
                .unwrap()
                .remove("acquisitions");
            v["$defs"]["RequestRecord"]["properties"]
                .as_object_mut()
                .unwrap()
                .remove("screen");
            v["$defs"]["RequestResult"]["oneOf"]
                .as_array_mut()
                .unwrap()
                .retain(|variant| variant["const"] != "withdrawn");
            prune_defs(v);
        }
        if version == schema::RUN_V2 {
            // The list is required and never null: `null` reads as absent,
            // which the parser refuses in version 2.
            v["required"]
                .as_array_mut()
                .expect("the run record has required members")
                .push(RUN_V2_MEMBERS[0].into());
            let list = &mut v["properties"][RUN_V2_MEMBERS[0]];
            assert_eq!(
                list["type"],
                serde_json::json!(["array", "null"]),
                "the remote evidence list is derived as an optional array"
            );
            list["type"] = "array".into();
            return;
        }
        let props = v["properties"]
            .as_object_mut()
            .expect("the run record has properties");
        for m in RUN_V2_MEMBERS {
            props
                .remove(m)
                .unwrap_or_else(|| panic!("the run record has no {m} member"));
        }
        prune_defs(v);
    }
}

/// Instantiation belongs only to plan 3 (spec 034, 3.10.1), as enforced
/// by `Plan::parse`, including an explicitly null member in an earlier plan.
fn plan_members(version: &str) -> impl FnOnce(&mut serde_json::Value) + '_ {
    move |v| {
        if version != schema::PLAN_V3 {
            if let Some(variants) = v["$defs"]["PlanStepDetail"]["oneOf"].as_array_mut() {
                variants.retain(|v| {
                    [
                        "generate",
                        "extract",
                        "accept_model_derived",
                        "rank",
                        "select",
                    ]
                    .iter()
                    .all(|key| v["properties"].get(*key).is_none())
                });
            }
            v["properties"]
                .as_object_mut()
                .unwrap()
                .remove("acquisitions");
            v["properties"]
                .as_object_mut()
                .expect("the plan has properties")
                .remove("instantiation")
                .expect("the plan has an instantiation member");
            v["properties"]
                .as_object_mut()
                .unwrap()
                .remove("screening")
                .expect("the plan has a screening member");
            prune_defs(v);
        }
    }
}

/// The parser refuses every spec 070 member and variant in a
/// `rustev.extract-rules/1` document (spec 070, 3.1.3), so the version 1
/// schema keeps the bytes it had before version 2.
fn extract_rules_v1(v: &mut serde_json::Value) {
    v["properties"]
        .as_object_mut()
        .expect("the program has properties")
        .remove("month_tables")
        .expect("the program has a month_tables member");
    for (ty, added) in [
        ("ExtractionCondition", &["equals", "one_of"][..]),
        (
            "ExtractionValue",
            &["token_after", "token_matching", "date", "vocabulary_after"][..],
        ),
    ] {
        let variants = v["$defs"][ty]["oneOf"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("{ty} is a oneOf"));
        let before = variants.len();
        variants.retain(|v| added.iter().all(|key| v["properties"].get(*key).is_none()));
        assert_eq!(
            before - variants.len(),
            added.len(),
            "{ty}: version 2 variants"
        );
    }
    prune_defs(v);
}

/// The members spec 034 adds to a template (3.1.1), which `Definition` does
/// not carry because core removes them before it parses the rest (3.8.4).
/// Only their schemas are used; core reads each member with the type here.
#[derive(schemars::JsonSchema)]
#[allow(dead_code)]
struct TemplateMembers {
    /// The parameters a profile may bind (spec 034, 3.2); names are unique.
    #[schemars(length(max = MAX_PARAMETERS))]
    parameters: Vec<ParameterDecl>,
    /// The declared variant names (spec 034, 3.4.1).
    #[schemars(length(max = MAX_VARIANTS), inner(regex(pattern = NAME_PATTERN)), extend("uniqueItems" = true))]
    variants: Vec<String>,
    /// The declared variants this item exists in; omitted, every variant
    /// (spec 034, 3.4.1).
    #[schemars(length(min = 1), inner(regex(pattern = NAME_PATTERN)))]
    only_in: Vec<String>,
    /// Whether this item is kept, or the `bool` parameter that decides it
    /// (spec 034, 3.4.3).
    enabled: Enabled,
}

const TEMPLATE_DESCRIPTION: &str = "A definition template (spec 034): a \
`rustev.definition/2` document that may declare parameters and variants, scope its items to \
variants, and hold a parameter reference wherever a parameter's value may stand. The definition \
schema without `template` in its name describes a document with none of these. Any JSON is \
admitted in an exact step's arguments.";

/// Turns the definition schema into the template schema (spec 034, 3.17):
/// the members of [`TemplateMembers`], and a reference beside the literal at
/// each site of 3.3.2. The template parameters and vocabularies of an
/// `extract` step are sites the definition's own types already admit. A site
/// the derived schema no longer has is a defect in this function, so it
/// panics, and the test of the committed bytes fails.
fn template_members(v: &mut Value) {
    let reference = json!({ "$ref": "#/$defs/ParamRef" });
    let mut members = schemars::generate::SchemaSettings::draft2020_12()
        .into_generator()
        .into_root_schema_for::<TemplateMembers>()
        .to_value();
    let defs = v["$defs"].as_object_mut().expect("definitions");
    for (name, def) in members["$defs"].as_object().expect("definitions") {
        let held = defs.entry(name).or_insert_with(|| def.clone());
        assert_eq!(held, def, "two types are named {name}");
    }
    let mut member = |name: &str| members["properties"][name].take();

    // Expressions and predicates hold references only under a policy
    // condition, so those get their own copies; `under` and `member_ref`
    // are not sites and keep the plain expression.
    let mut expr = defs["Expr"].clone();
    retarget(&mut expr, "Expr", "ParameterizedExpr");
    let forms = expr["oneOf"].as_array_mut().expect("expression forms");
    forms.push(reference.clone());
    let mut predicate = defs["Predicate"].clone();
    for form in predicate["oneOf"].as_array_mut().expect("predicate forms") {
        let tagged = |tag| form["properties"].get(tag).is_some();
        if !tagged("under") && !tagged("member_ref") {
            retarget(form, "Expr", "ParameterizedExpr");
        }
        retarget(form, "Predicate", "ParameterizedPredicate");
    }
    let mut backend = defs["BackendReq"].clone();
    for site in ["min_determinism", "artifact"] {
        admit(&mut backend["properties"][site], &reference);
    }
    retarget(&mut defs["Cond"], "Predicate", "ParameterizedPredicate");
    retarget(
        &mut defs["SemanticDecl"],
        "BackendReq",
        "ParameterizedBackendReq",
    );
    admit(form(&mut predicate, "member", "set"), &reference);
    for (condition, site) in [
        ("mass_at_least", "threshold"),
        ("top_mass_below", "threshold"),
        ("expectation_at_least", "value"),
    ] {
        admit(form(&mut defs["Cond"], condition, site), &reference);
    }
    for (ty, site) in [
        ("ParamDecl", "value"),
        ("Adjustment", "scale"),
        ("LimitsDecl", "max_semantic_requests"),
        ("LimitsDecl", "max_projection_bytes"),
        ("LimitsDecl", "deadline_ms"),
        ("LimitsDecl", "distribution_tolerance"),
    ] {
        admit(&mut defs[ty]["properties"][site], &reference);
    }
    let (only_in, enabled) = (member("only_in"), member("enabled"));
    for ty in ["InputDecl", "StepDecl", "Handler", "Rule", "Adjustment"] {
        defs[ty]["properties"]["only_in"] = only_in.clone();
        if ty != "InputDecl" {
            defs[ty]["properties"]["enabled"] = enabled.clone();
        }
    }
    defs.insert("ParameterizedExpr".into(), expr);
    defs.insert("ParameterizedPredicate".into(), predicate);
    defs.insert("ParameterizedBackendReq".into(), backend);
    for name in ["parameters", "variants"] {
        v["properties"][name] = member(name);
    }
    v["description"] = TEMPLATE_DESCRIPTION.into();
}

/// Points every reference to the type `from` inside `v` at the type `to`.
fn retarget(v: &mut Value, from: &str, to: &str) {
    match v {
        Value::Object(m) => {
            for (key, x) in m {
                if key == "$ref" && *x == format!("#/$defs/{from}") {
                    *x = format!("#/$defs/{to}").into();
                } else {
                    retarget(x, from, to);
                }
            }
        }
        Value::Array(a) => a.iter_mut().for_each(|x| retarget(x, from, to)),
        _ => {}
    }
}

/// The schema of `member` in the tagged form `tag` of an enum's schema.
fn form<'a>(v: &'a mut Value, tag: &str, member: &str) -> &'a mut Value {
    v["oneOf"]
        .as_array_mut()
        .and_then(|forms| {
            forms
                .iter_mut()
                .find_map(|f| f.get_mut("properties")?.get_mut(tag))
                .and_then(|f| f["properties"].get_mut(member))
        })
        .unwrap_or_else(|| panic!("no form {tag} with {member}"))
}

/// Admits `reference` beside what the schema `v` admits.
fn admit(v: &mut Value, reference: &Value) {
    let mut literal = v.take();
    let described = literal
        .as_object_mut()
        .expect("a site has an object schema")
        .remove("description");
    *v = json!({ "anyOf": [literal, reference] });
    if let Some(d) = described {
        v["description"] = d;
    }
}

/// Keep spec 038 members out of version 1 result schemas.
fn extraction_v1(v: &mut serde_json::Value, evidence_properties: &str) {
    if let Some(props) = v
        .pointer_mut(evidence_properties)
        .and_then(|p| p.as_object_mut())
    {
        props.remove("extraction");
        props.remove("acceptance");
    }
    for (ty, member) in [("Lineage", "producers"), ("InputEvidence", "producer")] {
        if let Some(props) = v["$defs"][ty]["properties"].as_object_mut() {
            props.remove(member);
        }
    }
    if let Some(variants) = v["$defs"]["OutValue"]["oneOf"].as_array_mut() {
        variants.retain(|v| v["properties"].get("attributed").is_none());
    }
}

/// Removes every `$defs` entry no longer reachable from the schema's own
/// members, so a version without a member does not describe its types.
fn prune_defs(v: &mut serde_json::Value) {
    fn refs(v: &serde_json::Value, out: &mut Vec<String>) {
        match v {
            serde_json::Value::Object(m) => {
                if let Some(r) = m.get("$ref").and_then(|r| r.as_str())
                    && let Some(name) = r.strip_prefix("#/$defs/")
                {
                    out.push(name.to_string());
                }
                m.values().for_each(|x| refs(x, out));
            }
            serde_json::Value::Array(a) => a.iter().for_each(|x| refs(x, out)),
            _ => {}
        }
    }
    let Some(defs) = v.get("$defs").cloned() else {
        return;
    };
    let mut root = v.clone();
    root.as_object_mut().unwrap().remove("$defs");
    let mut pending = Vec::new();
    refs(&root, &mut pending);
    let mut reached = std::collections::BTreeSet::new();
    while let Some(name) = pending.pop() {
        if reached.insert(name.clone())
            && let Some(d) = defs.get(&name)
        {
            refs(d, &mut pending);
        }
    }
    let kept: serde_json::Map<String, serde_json::Value> = defs
        .as_object()
        .unwrap()
        .iter()
        .filter(|(k, _)| reached.contains(*k))
        .map(|(k, d)| (k.clone(), d.clone()))
        .collect();
    v["$defs"] = kept.into();
}

fn limits(l: &ParseLimits) -> serde_json::Value {
    serde_json::json!({
        "max_bytes": l.max_bytes,
        "max_depth": l.max_depth,
        "max_string_bytes": l.max_string_bytes,
        "max_collection_len": l.max_collection_len,
        "max_total_values": l.max_total_values,
        "max_number_bytes": l.max_number_bytes,
        "allow_fractional_numbers": l.allow_fractional_numbers,
    })
}

/// Every public document type and version, sorted by file name.
pub fn document_schemas() -> Vec<EmittedSchema> {
    use crate::{
        calibration::CalibrationArtifact, definition::Definition, descriptor::BackendDescriptor,
        eval_report::EvalReport, evidence::EvidenceRecord, execution::ExecutionPolicy,
        judgment::Judgment, output::BackendOutputDoc, plan::Plan, reason::RuntimeReasonDoc, remote,
        replay::ReplayBundle, request::RequestDoc, run::RunRecord, snapshot::Snapshot,
        source::SourceDescriptor,
    };
    // Specs 019, 026 and 028 (R-46): the dynamic-question documents, live
    // re-execution evidence, the redaction policy and the span line.
    use crate::{
        dynamic::{DynamicCapability, DynamicOutcome, DynamicQuestion},
        live::LiveReexecution,
        redaction::{REDACTION, RedactionPolicy},
        trace::{TRACE, TraceLine},
    };
    let mut out = vec![
        emit::<crate::explanation::Explanation>(schema::EXPLANATION, None),
        emit::<crate::generation_result::TextResult>(schema::TEXT_RESULT, None),
        emit::<crate::generation::PromptTemplate>(schema::PROMPT_TEMPLATE, None),
        emit::<crate::generation::GenerateRequest>(schema::GENERATE_REQUEST, None),
        emit_adjusted::<crate::extraction_documents::ExtractRules>(
            schema::EXTRACT_RULES,
            None,
            extract_rules_v1,
        ),
        emit::<crate::extraction_documents::ExtractRules>(schema::EXTRACT_RULES_V2, None),
        emit::<crate::extraction_documents::ExtractRequest>(schema::EXTRACT_REQUEST, None),
        emit::<crate::profile::Profile>(schema::PROFILE, None),
        emit::<crate::plan_diff::PlanDiff>(schema::PLAN_DIFF, None),
        emit::<Definition>(schema::DEFINITION, None),
        emit::<Definition>(schema::DEFINITION_V2, None),
        emit_adjusted::<Definition>(schema::DEFINITION_V2, Some("template"), template_members),
        emit_adjusted::<Plan>(schema::PLAN, None, plan_members(schema::PLAN)),
        emit_adjusted::<Plan>(schema::PLAN_V3, None, plan_members(schema::PLAN_V3)),
        emit::<Snapshot>(schema::SNAPSHOT, None),
        emit::<Snapshot>(schema::SNAPSHOT_V2, None),
        emit_adjusted::<EvidenceRecord>(schema::EVIDENCE, None, |v| {
            extraction_v1(v, "/properties");
            v["properties"].as_object_mut().unwrap().remove("screening");
            v["properties"]
                .as_object_mut()
                .unwrap()
                .remove("generation");
            v["properties"]
                .as_object_mut()
                .unwrap()
                .remove("acquisitions");
            v["$defs"]["StepEvidence"]["properties"]
                .as_object_mut()
                .unwrap()
                .remove("constructed");
            // Version 1 and 2 documents only; evidence/2 and run/3 keep `ranking` and `selection` (spec 039 3.13).
            if let Some(p) = v["$defs"]["StepEvidence"]["properties"].as_object_mut() {
                p.remove("ranking");
                p.remove("selection");
            }
            v["$defs"]["StepStatus"]["oneOf"]
                .as_array_mut()
                .unwrap()
                .retain(|v| v["properties"].get("skipped").is_none());
            prune_defs(v);
        }),
        emit::<EvidenceRecord>(schema::EVIDENCE_V2, None),
        emit_adjusted::<RunRecord>(schema::RUN, None, run_members(schema::RUN)),
        emit_adjusted::<RunRecord>(schema::RUN_V2, None, run_members(schema::RUN_V2)),
        emit_adjusted::<RunRecord>(schema::RUN_V3, None, run_members(schema::RUN_V3)),
        emit_adjusted::<Judgment>(schema::JUDGMENT, None, |v| {
            extraction_v1(v, "/properties");
            prune_defs(v);
        }),
        emit::<Judgment>(schema::JUDGMENT_V2, None),
        emit::<BackendDescriptor>(schema::BACKEND, None),
        emit::<CalibrationArtifact>(schema::CALIBRATION, None),
        emit::<BackendOutputDoc>(schema::BACKEND_OUTPUT, None),
        emit::<EvalReport>(schema::EVAL_REPORT, None),
        emit::<ExecutionPolicy>(schema::EXECUTION, None),
        emit_adjusted::<ReplayBundle>(schema::REPLAY, None, |v| {
            for key in ["sources", "acquisition_pages"] {
                v["properties"].as_object_mut().unwrap().remove(key);
            }
            v["$defs"]["SupplyEntry"]["properties"]
                .as_object_mut()
                .unwrap()
                .remove("failure_context");
            prune_defs(v);
        }),
        emit::<ReplayBundle>(schema::REPLAY_V2, None),
        emit::<RequestDoc>(schema::REQUEST, None),
        emit::<RuntimeReasonDoc>(schema::RUNTIME_REASON, None),
        emit::<crate::acquisition::AcquisitionRequest>(schema::ACQUISITION_REQUEST, None),
        emit::<crate::acquisition::AcquisitionPage>(schema::ACQUISITION_PAGE, None),
        emit::<SourceDescriptor>(schema::SOURCE, None),
        emit::<remote::DescribeRequest>(schema::REMOTE_DESCRIBE, Some("request")),
        emit::<remote::DescribeResponse>(schema::REMOTE_DESCRIBE, Some("response")),
        emit::<remote::InferRequest>(schema::REMOTE_INFER, Some("request")),
        emit::<remote::InferResponse>(schema::REMOTE_INFER, Some("response")),
        emit::<remote::CancelRequest>(schema::REMOTE_CANCEL, Some("request")),
        emit::<remote::CancelResponse>(schema::REMOTE_CANCEL, Some("response")),
        emit::<remote::ExchangeRecord>(schema::REMOTE_EXCHANGE, None),
        emit::<DynamicQuestion>(schema::DYNAMIC_QUESTION, None),
        emit::<DynamicCapability>(schema::DYNAMIC_CAPABILITY, None),
        emit::<DynamicOutcome>(schema::DYNAMIC_OUTCOME, None),
        emit::<LiveReexecution>(schema::LIVE_REEXECUTION, None),
        emit::<crate::cache_entry::CacheEntry>(schema::CACHE_ENTRY, None),
        emit::<RedactionPolicy>(REDACTION, None),
        emit::<TraceLine>(TRACE, None),
    ];
    out.extend([
        emit::<crate::remote_context::DescribeRequest>(
            crate::remote_context::DESCRIBE,
            Some("request"),
        ),
        emit::<crate::remote_context::DescribeResponse>(
            crate::remote_context::DESCRIBE,
            Some("response"),
        ),
        emit::<crate::remote_context::FetchRequest>(crate::remote_context::FETCH, Some("request")),
        emit::<crate::remote_context::FetchResponse>(
            crate::remote_context::FETCH,
            Some("response"),
        ),
        emit::<crate::remote_context::CancelRequest>(
            crate::remote_context::CANCEL,
            Some("request"),
        ),
        emit::<crate::remote_context::CancelResponse>(
            crate::remote_context::CANCEL,
            Some("response"),
        ),
        emit::<crate::remote_context::Invalidation>(crate::remote_context::INVALIDATION, None),
        emit::<crate::remote_context::InvalidationsRequest>(
            crate::remote_context::INVALIDATIONS,
            Some("request"),
        ),
        emit::<crate::remote_context::InvalidationsResponse>(
            crate::remote_context::INVALIDATIONS,
            Some("response"),
        ),
        emit::<crate::remote_context::ExchangeRecord>(crate::remote_context::EXCHANGE, None),
        emit::<crate::remote_context::AcquireRequest>(
            crate::remote_context::ACQUIRE,
            Some("request"),
        ),
        emit::<crate::remote_context::AcquireResponse>(
            crate::remote_context::ACQUIRE,
            Some("response"),
        ),
        emit::<crate::remote_sink::DescribeRequest>(crate::remote_sink::DESCRIBE, Some("request")),
        emit::<crate::remote_sink::DescribeResponse>(
            crate::remote_sink::DESCRIBE,
            Some("response"),
        ),
        emit::<crate::remote_sink::DeliverRequest>(crate::remote_sink::DELIVER, Some("request")),
        emit::<crate::remote_sink::DeliverResponse>(crate::remote_sink::DELIVER, Some("response")),
        emit::<crate::serve::Serve>(crate::serve::Serve::SCHEMA, None),
        emit::<crate::serve::ServeConfig>(crate::serve::ServeConfig::SCHEMA, None),
        emit::<crate::serve::ServeService>(crate::serve::ServeService::SCHEMA, None),
        emit::<crate::serve::ServeRegister>(crate::serve::ServeRegister::SCHEMA, None),
        emit::<crate::serve::ServeDecide>(crate::serve::ServeDecide::SCHEMA, None),
        emit::<crate::serve::ServeDecision>(crate::serve::ServeDecision::SCHEMA, None),
        emit::<crate::serve::ServeDecisionState>(crate::serve::ServeDecisionState::SCHEMA, None),
        emit::<crate::serve::ServeCancel>(crate::serve::ServeCancel::SCHEMA, None),
        emit::<crate::serve::ServeEvent>(crate::serve::ServeEvent::SCHEMA, None),
        emit::<crate::serve::ServeRefusal>(crate::serve::ServeRefusal::SCHEMA, None),
        emit::<crate::serve::ServeReplay>(crate::serve::ServeReplay::SCHEMA, None),
        emit::<crate::serve::ServeEvaluate>(crate::serve::ServeEvaluate::SCHEMA, None),
        emit::<crate::serve::ServeExplain>(crate::serve::ServeExplain::SCHEMA, None),
        emit::<crate::serve::ServeExplanation>(crate::serve::ServeExplanation::SCHEMA, None),
        emit::<crate::serve::ServeReadiness>(crate::serve::ServeReadiness::SCHEMA, None),
        emit::<crate::serve::ServeShutdown>(crate::serve::ServeShutdown::SCHEMA, None),
        emit::<crate::serve::ServeInvalidations>(crate::serve::ServeInvalidations::SCHEMA, None),
        emit::<crate::serve::ServeInvalidationsAck>(
            crate::serve::ServeInvalidationsAck::SCHEMA,
            None,
        ),
        emit::<crate::plan_bundle::PlanBundle>(crate::plan_bundle::PlanBundle::SCHEMA, None),
        emit::<crate::plan_bundle::PlanBundleSignature>(
            crate::plan_bundle::PlanBundleSignature::SCHEMA,
            None,
        ),
        emit::<crate::plan_bundle::PlanRegistration>(
            crate::plan_bundle::PlanRegistration::SCHEMA,
            None,
        ),
    ]);
    out.sort_by(|a, b| a.file.cmp(&b.file));
    out
}
