use super::*;
use rustev_contract::redaction::{Action, FieldClass, truncate_str};
use serde_json::Value;

fn redacted(p: &RedactionPolicy, class: FieldClass, action: WithholdingAction) -> Unavailable {
    Unavailable::Redacted {
        policy: p.policy_id(),
        field_class: class,
        action,
    }
}
pub(super) fn withheld(policy: Option<&RedactionPolicy>, class: FieldClass) -> Option<Unavailable> {
    let p = policy?;
    let action = match p.class_action(class) {
        Action::Drop => WithholdingAction::Drop,
        Action::Digest => WithholdingAction::Digest,
        _ => return None,
    };
    Some(redacted(p, class, action))
}
/// Like [`withheld`], for a string that is shown whole or not at all: an
/// identity, an object key or a part of a path. A string `truncate` would
/// cut is dropped.
pub(super) fn whole(
    policy: Option<&RedactionPolicy>,
    class: FieldClass,
    s: &str,
) -> Option<Unavailable> {
    let p = policy?;
    match p.class_action(class) {
        Action::Truncate { bytes } if s.len() > bytes as usize => {
            Some(redacted(p, class, WithholdingAction::Drop))
        }
        _ => withheld(policy, class),
    }
}
/// `s` as `truncate` leaves it.
pub(super) fn cut(policy: Option<&RedactionPolicy>, class: FieldClass, s: &str) -> String {
    match policy.map(|p| p.class_action(class)) {
        Some(Action::Truncate { bytes }) => truncate_str(s, bytes as usize).0,
        _ => s.into(),
    }
}
fn is_digest(s: &str) -> bool {
    rustev_contract::ids::ContentDigest::parse(s).is_ok()
}
pub(super) fn item(item: &mut Item, policy: Option<&RedactionPolicy>, class: FieldClass) {
    if let Item::String(s) = item {
        let short = cut(policy, class, s);
        // An id is never empty, so one with nothing left is withheld.
        let gone = if short.is_empty() || is_digest(s) {
            whole(policy, class, s)
        } else {
            withheld(policy, class)
        };
        match gone {
            Some(u) => *item = Item::Withheld(Withheld { not_available: u }),
            None => *s = short,
        }
    }
}
/// The two items of `why_order`. The query refuses two equal ids, so ids
/// that `truncate` makes equal are both withheld.
pub(super) fn pair(a: &mut Item, b: &mut Item, policy: Option<&RedactionPolicy>) {
    let given = [a.clone(), b.clone()];
    for i in [&mut *a, &mut *b] {
        item(i, policy, FieldClass::Id);
    }
    if a == b
        && let Item::String(_) = a
    {
        for (i, s) in [a, b].into_iter().zip(given) {
            if let Item::String(s) = s
                && let Some(u) = whole(policy, FieldClass::Id, &s)
            {
                *i = Item::Withheld(Withheld { not_available: u });
            }
        }
    }
}
// A composite copy is withheld as a whole if any of its members is withheld.
// This preserves the verbatim-copy invariant instead of inventing a new payload.
pub(super) fn apply(
    value: &mut Value,
    class: FieldClass,
    policy: Option<&RedactionPolicy>,
    composite: bool,
) -> Result<Option<Truncated>, Unavailable> {
    apply_members(value, class, policy, composite, false)
}
pub(super) fn apply_query(
    value: &mut Value,
    class: FieldClass,
    policy: Option<&RedactionPolicy>,
    composite: bool,
) -> Result<Option<Truncated>, Unavailable> {
    apply_members(value, class, policy, composite, true)
}
fn apply_members(
    value: &mut Value,
    class: FieldClass,
    policy: Option<&RedactionPolicy>,
    composite: bool,
    query: bool,
) -> Result<Option<Truncated>, Unavailable> {
    let Some(p) = policy else { return Ok(None) };
    if let Some(u) = withheld(Some(p), class) {
        return Err(u);
    }
    let mut cut = None;
    match value {
        Value::String(s) => {
            if let Action::Truncate { bytes } = p.class_action(class) {
                // A cut digest would be no digest.
                if is_digest(s)
                    && let Some(u) = whole(Some(p), class, s)
                {
                    return Err(u);
                }
                let (t, changed) = truncate_str(s, bytes as usize);
                *s = t;
                if changed {
                    cut = Some(Truncated {
                        policy: p.policy_id(),
                        bytes: bytes.into(),
                    });
                }
            }
        }
        // A number among closed values is an observation of its own.
        Value::Number(_) if class == FieldClass::Enum => {
            if let Some(u) = withheld(Some(p), FieldClass::Number) {
                return Err(u);
            }
        }
        Value::Array(a) => {
            for v in a {
                cut = apply_members(v, class, Some(p), composite, query)?.or(cut);
            }
        }
        Value::Object(o) => {
            for (k, v) in o {
                let c = if composite {
                    if query {
                        match k.as_str() {
                            "param" | "descriptor" => FieldClass::PlanMetadata,
                            "index" | "position" | "units" | "reserved" | "max_units" => {
                                FieldClass::Number
                            }
                            "value_kind"
                            | "mode"
                            | "final_cost"
                            | "within_guaranteed_cap"
                            | "charge"
                            | "bound" => FieldClass::Enum,
                            // Ids (`candidate`, `attempt_id`, ...) take their
                            // class from `member_class` below (spec 040 3.13).
                            _ => member_class(k, class),
                        }
                    } else {
                        member_class(k, class)
                    }
                } else {
                    class
                };
                cut = apply_members(v, c, Some(p), composite, query)?.or(cut);
            }
        }
        _ => {}
    }
    Ok(cut)
}
fn member_class(key: &str, parent: FieldClass) -> FieldClass {
    match key {
        "attempt_id" | "decision_id" | "candidate" | "instance" | "ids" | "eligible" | "id" => {
            FieldClass::Id
        }
        "detail" | "reason" if parent != FieldClass::PlanMetadata => FieldClass::FreeTextDetail,
        "step" | "field" | "fields" | "inputs" | "steps" | "subject" | "backend_id"
        | "artifact" | "action" | "rule" | "capability" | "facts" | "resource" => {
            FieldClass::PlanMetadata
        }
        "digest" | "snapshot_id" => FieldClass::ContentDigest,
        "dispatched_ms" | "ended_ms" | "queued_ms" | "elapsed_ms" | "deadline_ms" | "cost"
        | "target" | "after" | "to" | "delay_ms" => FieldClass::Number,
        "derivation" | "kind" | "class" | "provenance" | "end" | "result" | "cancellation"
        | "remote" => FieldClass::Enum,
        _ => parent,
    }
}
/// The keys of a map the plan or definition authored: names, which no form
/// withholds alone.
pub(super) fn keys(value: &Value, policy: Option<&RedactionPolicy>) -> Result<(), Unavailable> {
    let names = value.as_object().into_iter().flat_map(|o| o.keys());
    match names
        .filter_map(|k| whole(policy, FieldClass::PlanMetadata, k))
        .next()
    {
        Some(u) => Err(u),
        None => Ok(()),
    }
}
/// An input's recorded presence or status. The label the host gave the
/// input's source is an identifier (`id`), as in telemetry.
pub(super) fn input(
    value: &mut Value,
    class: FieldClass,
    policy: Option<&RedactionPolicy>,
) -> Result<Option<Truncated>, Unavailable> {
    let mut label = value.pointer("/resolved/source").cloned();
    let mut cut = None;
    if let Some(label) = &mut label {
        cut = apply(label, FieldClass::Id, policy, false)?;
    }
    cut = apply(value, class, policy, true)?.or(cut);
    if let (Some(at), Some(label)) = (value.pointer_mut("/resolved/source"), label) {
        *at = label;
    }
    Ok(cut)
}
/// A judgment outcome. Its key is the outcome kind; a proposal's parameters
/// hold recorded values, whose own keys are names and never members.
pub(super) fn outcome(
    value: &mut Value,
    class: FieldClass,
    policy: Option<&RedactionPolicy>,
) -> Result<Option<Truncated>, Unavailable> {
    if let Some(u) = withheld(policy, FieldClass::Enum) {
        return Err(u);
    }
    let Some(propose) = value.get_mut("propose") else {
        return apply(value, class, policy, true);
    };
    let mut cut = apply(
        &mut propose["action"],
        FieldClass::PlanMetadata,
        policy,
        false,
    )?;
    keys(&propose["params"], policy)?;
    for v in propose["params"].as_object_mut().into_iter().flatten() {
        cut = out_value(v.1, class, policy)?.or(cut);
    }
    Ok(cut)
}
fn out_value(
    v: &mut Value,
    class: FieldClass,
    policy: Option<&RedactionPolicy>,
) -> Result<Option<Truncated>, Unavailable> {
    use FieldClass as C;
    if let Some(u) = withheld(policy, class) {
        return Err(u);
    }
    let mut cut = None;
    let Some((tag, body)) = v.as_object_mut().and_then(|o| o.iter_mut().next()) else {
        // `none`, the only value without a body.
        return apply(v, class, policy, false);
    };
    match tag.as_str() {
        "list" => {
            for v in body.as_array_mut().into_iter().flatten() {
                cut = out_value(v, class, policy)?.or(cut);
            }
        }
        "record" => {
            keys(body, policy)?;
            for (_, v) in body.as_object_mut().into_iter().flatten() {
                cut = out_value(v, class, policy)?.or(cut);
            }
        }
        "attributed" => {
            for (k, v) in body.as_object_mut().into_iter().flatten() {
                cut = match k.as_str() {
                    "value" => out_value(v, class, policy)?,
                    _ => apply(v, C::Enum, policy, true)?,
                }
                .or(cut);
            }
        }
        "filtered" | "shortlist" | "ranking" | "selection" => {
            for (k, v) in body.as_object_mut().into_iter().flatten() {
                cut = match k.as_str() {
                    "eligible" | "ids" => apply(v, C::Id, policy, false)?,
                    "counts" => {
                        keys(v, policy)?;
                        apply(v, C::Number, policy, false)?
                    }
                    "excluded" | "entries" => {
                        let mut cut = None;
                        let members = v.as_array_mut().into_iter().flatten();
                        for (k, v) in members.filter_map(Value::as_object_mut).flatten() {
                            let c = match k.as_str() {
                                "id" | "candidate" => C::Id,
                                "reasons" | "lineage" => C::PlanMetadata,
                                "position" | "source_position" => C::Number,
                                "score" | "components" => class,
                                _ => C::Enum,
                            };
                            if k == "components" {
                                keys(v, policy)?;
                            }
                            cut = apply(v, c, policy, false)?.or(cut);
                        }
                        cut
                    }
                    // Counts, and closed values with what they carry.
                    _ => apply(v, C::Enum, policy, true)?,
                }
                .or(cut);
            }
        }
        // A scalar.
        _ => cut = apply(body, class, policy, false)?,
    }
    Ok(cut)
}
/// The path of the nearest part of `path` that names nothing withheld. An
/// array index is a position (`number`); a parameter or record field name,
/// and an index into a list of authored declarations, is a name
/// (`plan-metadata`); the member under `outcome` is its kind (`enum`).
pub(super) fn cite(path: &EvidencePath, policy: Option<&RedactionPolicy>) -> EvidencePath {
    use FieldClass as C;
    if policy.is_none() {
        return path.clone();
    }
    let Some((head, pointer)) = path.as_str().split_once(':') else {
        return path.clone();
    };
    let (side, role) = match head.split_once('.') {
        Some((side, role)) => (format!("{side}."), role),
        None => (String::new(), head),
    };
    let hides = |class, s: &str| whole(policy, class, s).is_some();
    // The document of a bundle's list item is named by its position.
    let numbered = role
        .split_once('/')
        .map(|(list, _)| match list {
            "descriptor" => "/descriptors",
            "calibration" => "/calibrations",
            _ => "/supplies",
        })
        .or_else(|| role.starts_with("source-").then_some("/sources"))
        .or_else(|| {
            role.starts_with("acquisition-page-")
                .then_some("/acquisition_pages")
        });
    let shown = |pointer: &str, role: &str| {
        EvidencePath::parse(&format!("{side}{role}:{pointer}")).unwrap_or_else(|_| path.clone())
    };
    if let Some(list) = numbered
        && withheld(policy, C::Number).is_some()
    {
        return shown(list, "bundle");
    }
    let outcome = format!("{}/outcome", facts::J);
    let params = format!("{outcome}/propose/params");
    let mut kept = String::new();
    // Inside a parameter's value, `record` introduces a field name.
    let mut in_value = false;
    let mut name_next = false;
    for part in pointer.split('/').skip(1) {
        let index = !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
        let name = facts::unescape(part);
        let named = std::mem::replace(&mut name_next, false);
        let stop = if role == "record" && (kept == params || named) {
            in_value = true;
            hides(C::PlanMetadata, &name)
        } else if role == "record" && kept == outcome {
            hides(C::Enum, &name)
        } else if index {
            let authored = role == "plan"
                || role == "snapshot"
                || (role == "record"
                    && [
                        format!("{}/steps", facts::CORE),
                        format!("{}/inputs", facts::CORE),
                    ]
                    .contains(&kept));
            withheld(policy, C::Number).is_some()
                || (authored && withheld(policy, C::PlanMetadata).is_some())
        } else {
            name_next = in_value && part == "record";
            false
        };
        if stop {
            break;
        }
        kept.push('/');
        kept.push_str(part);
    }
    shown(&kept, role)
}
/// [`cite`] over a fact's sorted, unique list.
pub(super) fn cites(paths: &mut Vec<EvidencePath>, policy: Option<&RedactionPolicy>) {
    if policy.is_some() {
        for p in paths.iter_mut() {
            *p = cite(p, policy);
        }
    }
    paths.sort();
    paths.dedup();
}
/// A retention reason names its item's path.
pub(super) fn reason(u: &mut Unavailable, policy: Option<&RedactionPolicy>) {
    if let Unavailable::Retention { item, .. } = u {
        *item = cite(item, policy);
    }
}
pub(super) fn lineage(
    l: Option<FactLineage>,
    policy: Option<&RedactionPolicy>,
) -> Option<FactLineage> {
    if withheld(policy, FieldClass::PlanMetadata).is_some() {
        return None;
    }
    let mut l = l?;
    for names in [&mut l.inputs, &mut l.steps] {
        for n in names.iter_mut() {
            *n = cut(policy, FieldClass::PlanMetadata, n);
        }
        names.sort();
        names.dedup();
    }
    Some(l)
}
pub(super) fn side(side: &mut Side, policy: Option<&RedactionPolicy>) {
    use FieldClass as C;
    item(&mut side.decision_id, policy, C::Id);
    item(&mut side.plan_id, policy, C::PlanMetadata);
    for i in [&mut side.decision_id, &mut side.plan_id] {
        if let Item::Withheld(w) = i {
            reason(&mut w.not_available, policy);
        }
    }
    let plan = side.plan.take();
    side.plan = plan.filter(|p| whole(policy, C::PlanMetadata, p.as_str()).is_none());
    let bundle = side.bundle.take();
    side.bundle = bundle.filter(|d| whole(policy, C::ContentDigest, d.as_str()).is_none());
    if let DigestRef::Digest(d) = &side.record
        && let Some(u) = whole(policy, C::ContentDigest, d.digest.as_str())
    {
        side.record = DigestRef::Withheld(Withheld { not_available: u });
    }
    if withheld(policy, C::Enum).is_some() {
        side.capture = None;
    }
}
