//! Where the options of an enum parameter come from (spec 028, 3.3.2). The
//! plan declares them, except that an extraction step can take a vocabulary
//! from an input when it runs (spec 038).

use std::collections::{BTreeMap, BTreeSet};

use rustev_contract::definition::{Definition, OutcomeDecl, ParamSource, StepBody};
use rustev_contract::evidence::EvidenceRecord;
use rustev_contract::extraction::{Extract, ExtractionType, ExtractionVocabulary};
use rustev_contract::judgment::OutValue;
use rustev_contract::plan::Plan;
use rustev_core::expr::{Ref, TyEnv, ref_ty, split_step};
use rustev_core::value::Ty;

/// Whether `v` is or holds an option.
pub(crate) fn has_option(v: &OutValue) -> bool {
    match v {
        OutValue::Enum(_) => true,
        OutValue::Attributed { value, .. } => has_option(value),
        OutValue::List(items) => items.iter().any(has_option),
        OutValue::Record(fields) => fields.values().any(has_option),
        _ => false,
    }
}

/// The inputs that supplied options the parameter `name` of `action` can
/// hold; none when the plan declares every option. `None` when the source is
/// unknown: without the plan, for a record whose lineage does not rule out an
/// extraction step.
pub(crate) fn inputs(
    plan: Option<&Plan>,
    evidence: &EvidenceRecord,
    action: &str,
    name: &str,
) -> Option<BTreeSet<String>> {
    let judgment = &evidence.judgment;
    let Some(plan) = plan else {
        let declared = judgment.lineage.steps.iter().all(|s| {
            let step = split_step(s).0;
            let extracts = evidence.extraction.iter().flatten().any(|e| e.step == step);
            !extracts && evidence.steps.iter().any(|e| e.step == step)
        });
        return declared.then(BTreeSet::new);
    };
    let def = &plan.definition;
    // The rule that proposed; every rule when the trace names none.
    let rule = judgment
        .trace
        .iter()
        .rev()
        .filter_map(|t| t.strip_prefix("rule:"))
        .find(|id| def.policy.rules.iter().any(|r| r.id == *id));
    let mut sources = def
        .policy
        .rules
        .iter()
        .filter(|r| rule.is_none_or(|id| r.id == id))
        .filter_map(|r| match &r.then {
            OutcomeDecl::Propose { action: a, params } if a == action => Some(params),
            _ => None,
        })
        .flatten()
        .filter(|p| p.name == name)
        .peekable();
    sources.peek()?;
    let mut refs = vec![];
    for p in sources {
        match &p.value {
            ParamSource::Ref(r) => refs.push(r.clone()),
            ParamSource::Lit(_) => {}
        }
    }
    trace(def, refs)
}

/// Follows what a value can be copied from back to the extraction steps.
fn trace(def: &Definition, mut refs: Vec<String>) -> Option<BTreeSet<String>> {
    let (mut out, mut seen) = (BTreeSet::new(), BTreeSet::new());
    while let Some(r) = refs.pop() {
        // Any other reference is an input, whose type declares its options.
        let Some(s) = r.strip_prefix("step:") else {
            continue;
        };
        if !seen.insert(r.clone()) {
            continue;
        }
        let (id, path) = split_step(s);
        match &def.steps.iter().find(|s| s.id == id)?.body {
            StepBody::Extract(e) => {
                let fields = &e.output.fields;
                for f in fields
                    .iter()
                    .filter(|f| path.first().is_none_or(|p| *p == f.name))
                {
                    vocabularies(def, e, &f.ty, path.get(1..).unwrap_or(&[]), &mut out)?;
                }
            }
            StepBody::AcceptModelDerived(a) => {
                let rest = path.iter().map(|p| format!("/{p}")).collect::<String>();
                refs.push(format!("{}{rest}", a.field));
            }
            StepBody::Corroborate(c) => refs.push(c.claim.clone()),
            StepBody::Exact(e) => {
                refs.extend(
                    rustev_core::ops::decode_v2(&e.op, e.version, &e.args)?
                        .ok()?
                        .refs(),
                );
            }
            // Their options are the plan's or the contract's own.
            _ => {}
        }
    }
    Some(out)
}

/// Adds the inputs that supply a vocabulary of `ty` at `path`.
fn vocabularies(
    def: &Definition,
    e: &Extract,
    ty: &ExtractionType,
    path: &[String],
    out: &mut BTreeSet<String>,
) -> Option<()> {
    match ty {
        ExtractionType::List { item, .. } => vocabularies(def, e, item, &[], out)?,
        ExtractionType::Record { fields } => {
            for f in fields
                .iter()
                .filter(|f| path.first().is_none_or(|p| *p == f.name))
            {
                vocabularies(def, e, &f.ty, path.get(1..).unwrap_or(&[]), out)?;
            }
        }
        ExtractionType::Enum { vocabulary } => {
            if let ExtractionVocabulary::Input { input } = e.vocabularies.get(vocabulary)? {
                let inputs = def
                    .inputs
                    .iter()
                    .map(|i| (i.name.clone(), Ty::from_decl(&i.ty)))
                    .collect();
                let env = TyEnv {
                    inputs: &inputs,
                    steps: &BTreeMap::new(),
                    item: None,
                    v2: true,
                };
                // An enum input lends the options the plan declares for it.
                if !matches!(ref_ty(input, &env), Ok(Ty::Enum(_)))
                    && let Ref::Input(name, _) = Ref::parse(input).ok()?
                {
                    out.insert(name);
                }
            }
        }
        _ => {}
    }
    Some(())
}
