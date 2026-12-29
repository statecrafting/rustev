//! The deterministic phrase screener (spec 078): `rustev.screen-rules/1`
//! programs, their validation (3.2), the request (3.3), matching (3.4), the
//! verdict (3.5) and identity (3.7).
//!
//! A screen program answers spec 035's `screen` operation with the ids of the
//! rules that matched, never with the text or a matched span. Matching uses
//! no regular expressions and never backtracks: every atom consumes the
//! longest run it can and gives none of it back.

use std::collections::BTreeSet;
use std::fmt;

use rustev_contract::bounded::{ParseLimits, parse_bounded};
use rustev_contract::canonical::{CanonicalError, tagged_digest};
use rustev_contract::definition::{Determinism, Operation};
use rustev_contract::descriptor::{
    BackendDescriptor, InputExcess, InputLimit, OperationSupport, OutputKind, ScreenProfile,
    ScreenScope,
};
use rustev_contract::ids::ArtifactId;
use rustev_contract::limits::DESCRIPTOR_V1;
use rustev_contract::output::{RawOutput, ScreenUnits};
use rustev_contract::run::{Charge, CostBound, CostModel};
use rustev_contract::{Document, DocumentError, schema};
use rustev_core::seams::{
    AdapterFailure, AttemptCall, AttemptReport, BoxFuture, CancelAck, CancelSignal,
    DecisionBackend, RemoteEnd,
};
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

use crate::Evaluated;
use crate::program::ProgramCost;

pub const SCHEMA: &str = "rustev.screen-rules/1";

/// The limits of schema version 1 (spec 078, 3.2).
pub mod limits {
    pub const BACKEND_ID_BYTES: usize = 64;
    pub const POLICY_VERSION_BYTES: usize = 64;
    pub const MAX_TEXT_BYTES: u64 = 16_384;
    pub const RULES: usize = 64;
    pub const RULE_ID_BYTES: usize = 64;
    pub const ONLY_FIELDS: usize = 32;
    pub const FIELD_NAME_BYTES: usize = 64;
    pub const PATTERNS_PER_RULE: usize = 256;
    pub const PATTERNS: usize = 1_024;
    pub const ATOMS: usize = 16;
    pub const TEXT_ATOM_BYTES: usize = 128;
    /// The input limit beyond six bytes per text byte (3.6.1).
    pub const PROJECTION_OVERHEAD_BYTES: u64 = 1_024;
}

/// A `rustev.screen-rules/1` program (spec 078, 3.1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScreenRulesProgram {
    pub schema: String,
    pub backend_id: String,
    pub policy_version: String,
    pub limits: ScreenLimits,
    pub cost: ProgramCost,
    pub case: CaseMode,
    pub rules: Vec<ScreenRule>,
}

impl Document for ScreenRulesProgram {
    const SCHEMA: &'static str = SCHEMA;
    const LIMITS: rustev_contract::bounded::ParseLimits = DESCRIPTOR_V1;
    fn schema(&self) -> &str {
        &self.schema
    }
}

impl ScreenRulesProgram {
    /// The program's identity, the artifact identity of its backend: the
    /// contract's tagged digest of its canonical bytes (spec 078, 3.7).
    pub fn artifact_id(&self) -> Result<ArtifactId, CanonicalError> {
        let digest = tagged_digest(SCHEMA, &self.canonical()?);
        ArtifactId::parse(&digest).map_err(|e| CanonicalError::Serialize {
            message: e.to_string(),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScreenLimits {
    /// The longest text, in UTF-8 bytes, one request may carry.
    pub max_text_bytes: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaseMode {
    Exact,
    AsciiInsensitive,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScreenRule {
    pub id: String,
    pub fields: FieldScope,
    pub any: Vec<Pattern>,
}

/// Which generated fields a rule reaches (spec 078, 3.3.2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum FieldScope {
    All,
    Only(Vec<String>),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pattern {
    pub anchor: Anchor,
    pub boundary: Boundary,
    pub atoms: Vec<Atom>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Anchor {
    None,
    Start,
    End,
    Whole,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Boundary {
    Word,
    None,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Atom {
    Text(String),
    Digits,
    Ws,
    OptWs,
}

/// Why a screen program was refused (spec 078, 3.2). `at` locates the item,
/// for example `rules[1].any[0].atoms[2]`. No variant carries screened text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScreenProgramError {
    pub at: String,
    pub kind: ScreenProgramErrorKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScreenProgramErrorKind {
    /// The bytes are not a `rustev.screen-rules/1` document.
    Document(DocumentError),
    /// The program has no canonical form.
    Canonical(CanonicalError),
    /// A count, length or value outside its bound.
    Bound {
        what: &'static str,
        min: u64,
        max: u64,
        found: u64,
    },
    BackendId,
    PolicyVersion,
    RuleId(String),
    FieldName(String),
    Duplicate {
        what: &'static str,
        name: String,
    },
    /// A pattern whose atoms are all `opt_ws`, so it could match nothing.
    OnlyOptionalWhitespace,
    /// Two whitespace atoms next to each other.
    AdjacentWhitespace,
    /// A `text` atom that is not in canonical form.
    TextAtom(&'static str),
}

impl fmt::Display for ScreenProgramError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.kind {
            // Its text repeats nothing of the refused bytes.
            ScreenProgramErrorKind::Document(e) => write!(f, "{}: {e}", self.at),
            kind => write!(f, "{}: {kind:?}", self.at),
        }
    }
}

impl std::error::Error for ScreenProgramError {}

fn err(at: impl Into<String>, kind: ScreenProgramErrorKind) -> ScreenProgramError {
    ScreenProgramError {
        at: at.into(),
        kind,
    }
}

fn bound(
    at: &str,
    what: &'static str,
    found: u64,
    min: u64,
    max: u64,
) -> Result<(), ScreenProgramError> {
    if found < min || found > max {
        return Err(err(
            at,
            ScreenProgramErrorKind::Bound {
                what,
                min,
                max,
                found,
            },
        ));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Characters (spec 078, 3.4.1 to 3.4.3).

/// The closed whitespace set of schema version 1, independent of the
/// toolchain's Unicode tables.
pub(crate) fn is_space(c: char) -> bool {
    matches!(c,
        '\u{0009}'..='\u{000D}'
        | '\u{0020}'
        | '\u{0085}'
        | '\u{00A0}'
        | '\u{1680}'
        | '\u{2000}'..='\u{200A}'
        | '\u{2028}'
        | '\u{2029}'
        | '\u{202F}'
        | '\u{205F}'
        | '\u{3000}')
}

pub(crate) fn is_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || (!c.is_ascii() && !is_space(c))
}

// ---------------------------------------------------------------------------
// The checked form.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Seg {
    Char(char),
    /// A U+0020 in a `text` atom: one or more whitespace characters.
    Space,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum CAtom {
    Text(Vec<Seg>),
    Digits,
    Ws,
    OptWs,
}

#[derive(Debug, Clone)]
struct CPattern {
    anchor: Anchor,
    boundary: Boundary,
    atoms: Vec<CAtom>,
}

#[derive(Debug, Clone)]
pub(crate) struct CRule {
    pub(crate) id: String,
    /// `None` reaches every field.
    pub(crate) only: Option<BTreeSet<String>>,
    patterns: Vec<CPattern>,
}

fn rule_id_ok(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty()
        && b.len() <= limits::RULE_ID_BYTES
        && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit())
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b"._-".contains(c))
}

fn field_name_ok(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty()
        && b.len() <= limits::FIELD_NAME_BYTES
        && b[0].is_ascii_lowercase()
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'_')
}

fn check_text(at: &str, s: &str, case: CaseMode) -> Result<Vec<Seg>, ScreenProgramError> {
    bound(
        at,
        "text atom bytes",
        s.len() as u64,
        1,
        limits::TEXT_ATOM_BYTES as u64,
    )?;
    let kind = ScreenProgramErrorKind::TextAtom;
    if s.chars().any(char::is_control) {
        return Err(err(at, kind("control character")));
    }
    if s.starts_with(' ') || s.ends_with(' ') {
        return Err(err(at, kind("leading or trailing space")));
    }
    if s.contains("  ") {
        return Err(err(at, kind("two adjacent spaces")));
    }
    if case == CaseMode::AsciiInsensitive && s.bytes().any(|b| b.is_ascii_uppercase()) {
        return Err(err(at, kind("upper-case letter under ascii_insensitive")));
    }
    Ok(s.chars()
        .map(|c| if c == ' ' { Seg::Space } else { Seg::Char(c) })
        .collect())
}

fn check_pattern(at: &str, p: &Pattern, case: CaseMode) -> Result<CPattern, ScreenProgramError> {
    bound(at, "atoms", p.atoms.len() as u64, 1, limits::ATOMS as u64)?;
    if p.atoms.iter().all(|a| *a == Atom::OptWs) {
        return Err(err(at, ScreenProgramErrorKind::OnlyOptionalWhitespace));
    }
    let space = |a: &Atom| matches!(a, Atom::Ws | Atom::OptWs);
    if p.atoms.windows(2).any(|w| space(&w[0]) && space(&w[1])) {
        return Err(err(at, ScreenProgramErrorKind::AdjacentWhitespace));
    }
    let atoms = p
        .atoms
        .iter()
        .enumerate()
        .map(|(i, a)| {
            Ok(match a {
                Atom::Text(s) => CAtom::Text(check_text(&format!("{at}.atoms[{i}]"), s, case)?),
                Atom::Digits => CAtom::Digits,
                Atom::Ws => CAtom::Ws,
                Atom::OptWs => CAtom::OptWs,
            })
        })
        .collect::<Result<_, ScreenProgramError>>()?;
    Ok(CPattern {
        anchor: p.anchor,
        boundary: p.boundary,
        atoms,
    })
}

/// Validate a program (spec 078, 3.2).
fn check(p: &ScreenRulesProgram) -> Result<Vec<CRule>, ScreenProgramError> {
    use ScreenProgramErrorKind as K;
    if p.schema != SCHEMA {
        return Err(err(
            "schema",
            K::Document(DocumentError::Schema {
                expected: SCHEMA,
                found: p.schema.chars().take(80).collect(),
            }),
        ));
    }
    let id = p.backend_id.as_bytes();
    if id.is_empty()
        || id.len() > limits::BACKEND_ID_BYTES
        || !id
            .iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b"._-".contains(c))
    {
        return Err(err("backend_id", K::BackendId));
    }
    let pv = p.policy_version.as_bytes();
    if pv.is_empty()
        || pv.len() > limits::POLICY_VERSION_BYTES
        || !pv.iter().all(|c| (0x21..=0x7e).contains(c))
    {
        return Err(err("policy_version", K::PolicyVersion));
    }
    bound(
        "limits.max_text_bytes",
        "max_text_bytes",
        p.limits.max_text_bytes,
        1,
        limits::MAX_TEXT_BYTES,
    )?;
    bound(
        "rules",
        "rules",
        p.rules.len() as u64,
        1,
        limits::RULES as u64,
    )?;
    let mut ids = BTreeSet::new();
    let mut total = 0usize;
    let mut out = Vec::with_capacity(p.rules.len());
    for (r, rule) in p.rules.iter().enumerate() {
        let at = format!("rules[{r}]");
        if !rule_id_ok(&rule.id) {
            return Err(err(&at, K::RuleId(rule.id.clone())));
        }
        if !ids.insert(rule.id.clone()) {
            return Err(err(
                &at,
                K::Duplicate {
                    what: "rule id",
                    name: rule.id.clone(),
                },
            ));
        }
        let only = match &rule.fields {
            FieldScope::All => None,
            FieldScope::Only(names) => {
                let at = format!("{at}.fields.only");
                bound(
                    &at,
                    "fields",
                    names.len() as u64,
                    1,
                    limits::ONLY_FIELDS as u64,
                )?;
                let mut set = BTreeSet::new();
                for n in names {
                    if !field_name_ok(n) {
                        return Err(err(&at, K::FieldName(n.clone())));
                    }
                    if !set.insert(n.clone()) {
                        return Err(err(
                            &at,
                            K::Duplicate {
                                what: "field",
                                name: n.clone(),
                            },
                        ));
                    }
                }
                Some(set)
            }
        };
        bound(
            &format!("{at}.any"),
            "patterns per rule",
            rule.any.len() as u64,
            1,
            limits::PATTERNS_PER_RULE as u64,
        )?;
        total += rule.any.len();
        bound(
            "rules",
            "patterns",
            total as u64,
            0,
            limits::PATTERNS as u64,
        )?;
        let patterns = rule
            .any
            .iter()
            .enumerate()
            .map(|(i, pat)| check_pattern(&format!("{at}.any[{i}]"), pat, p.case))
            .collect::<Result<_, _>>()?;
        out.push(CRule {
            id: rule.id.clone(),
            only,
            patterns,
        });
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Matching (spec 078, 3.4).

/// The text prepared for matching: its characters and, for each position,
/// where the whitespace and digit runs starting there end, so no atom ever
/// rescans or backtracks.
struct Prepared {
    chars: Vec<char>,
    ws_end: Vec<usize>,
    digits_end: Vec<usize>,
}

impl Prepared {
    fn new(text: &str, case: CaseMode) -> Self {
        let chars: Vec<char> = match case {
            CaseMode::Exact => text.chars().collect(),
            CaseMode::AsciiInsensitive => text.chars().map(|c| c.to_ascii_lowercase()).collect(),
        };
        let n = chars.len();
        let mut ws_end = vec![n; n + 1];
        let mut digits_end = vec![n; n + 1];
        for i in (0..n).rev() {
            ws_end[i] = if is_space(chars[i]) { ws_end[i + 1] } else { i };
            let digit = |j: usize| j < n && chars[j].is_ascii_digit();
            digits_end[i] = if !digit(i) {
                i
            } else if digit(i + 1) {
                digits_end[i + 1]
            } else if matches!(chars.get(i + 1), Some(',' | '.')) && digit(i + 2) {
                digits_end[i + 2]
            } else {
                i + 1
            };
        }
        Self {
            chars,
            ws_end,
            digits_end,
        }
    }

    /// The end of a match of `p` starting at `start`, if any.
    fn match_at(&self, p: &CPattern, start: usize) -> Option<usize> {
        let mut pos = start;
        for atom in &p.atoms {
            match atom {
                CAtom::Text(segs) => {
                    for seg in segs {
                        match seg {
                            Seg::Char(c) => {
                                if self.chars.get(pos) != Some(c) {
                                    return None;
                                }
                                pos += 1;
                            }
                            Seg::Space => {
                                if self.ws_end[pos] == pos {
                                    return None;
                                }
                                pos = self.ws_end[pos];
                            }
                        }
                    }
                }
                CAtom::Digits => {
                    if self.digits_end[pos] == pos {
                        return None;
                    }
                    pos = self.digits_end[pos];
                }
                CAtom::Ws => {
                    if self.ws_end[pos] == pos {
                        return None;
                    }
                    pos = self.ws_end[pos];
                }
                CAtom::OptWs => pos = self.ws_end[pos],
            }
        }
        Some(pos)
    }

    fn matches(&self, p: &CPattern) -> bool {
        let n = self.chars.len();
        let starts = match p.anchor {
            Anchor::Start | Anchor::Whole => 0..=0,
            Anchor::None | Anchor::End => 0..=n,
        };
        starts.into_iter().any(|s| {
            let Some(e) = self.match_at(p, s) else {
                return false;
            };
            if matches!(p.anchor, Anchor::End | Anchor::Whole) && e != n {
                return false;
            }
            if p.boundary == Boundary::Word {
                let before = s == 0 || !is_word(self.chars[s - 1]);
                let after = e == n || !is_word(self.chars[e]);
                return before && after;
            }
            true
        })
    }
}

// ---------------------------------------------------------------------------
// The backend.

/// A validated screen program, ready to answer `screen` requests.
#[derive(Debug, Clone)]
pub struct ScreenRulesBackend {
    program: ScreenRulesProgram,
    pub(crate) rules: Vec<CRule>,
    pub(crate) descriptor: BackendDescriptor,
}

impl ScreenRulesBackend {
    /// Validate `program` and derive its descriptor and artifact identity
    /// (spec 078, 3.2, 3.6.1, 3.7). The program is the only input.
    pub fn new(program: ScreenRulesProgram) -> Result<Self, ScreenProgramError> {
        let rules = check(&program)?;
        let artifact = program
            .artifact_id()
            .map_err(|e| err("", ScreenProgramErrorKind::Canonical(e)))?;
        let descriptor = derive_descriptor(&program, &rules, artifact);
        Ok(Self {
            program,
            rules,
            descriptor,
        })
    }

    /// Parse and validate program bytes supplied by the host.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, ScreenProgramError> {
        let program = ScreenRulesProgram::parse(bytes)
            .map_err(|e| err("", ScreenProgramErrorKind::Document(e)))?;
        Self::new(program)
    }

    pub fn program(&self) -> &ScreenRulesProgram {
        &self.program
    }

    /// The artifact identity: the program's digest.
    pub fn artifact(&self) -> &ArtifactId {
        &self.descriptor.artifact
    }

    /// The largest projection accepted, the descriptor's input limit
    /// (spec 078, 3.6.1).
    pub fn max_projection_bytes(&self) -> u64 {
        self.descriptor.input_limit.max_bytes
    }

    /// Answer one canonical screen projection synchronously, observing
    /// `cancel` before parsing and before each rule.
    pub fn evaluate(&self, projection: &[u8], cancel: &CancelSignal) -> Evaluated {
        self.evaluate_observed(projection, &mut || cancel.is_raised())
    }

    pub(crate) fn evaluate_observed(
        &self,
        projection: &[u8],
        cancelled: &mut dyn FnMut() -> bool,
    ) -> Evaluated {
        if cancelled() {
            return Evaluated::Cancelled("before parsing the projection".into());
        }
        let (text, field) = match self.request(projection) {
            Ok(r) => r,
            Err(e) => return Evaluated::Failed(e.into()),
        };
        let prepared = Prepared::new(&text, self.program.case);
        let mut categories = vec![];
        for rule in &self.rules {
            if cancelled() {
                return Evaluated::Cancelled(format!("before rule {:?}", rule.id));
            }
            let reached = match (&rule.only, field.as_deref()) {
                (None, _) => true,
                (Some(names), Some(f)) => names.contains(f),
                (Some(_), None) => false,
            };
            if reached && rule.patterns.iter().any(|p| prepared.matches(p)) {
                categories.push(rule.id.clone());
            }
        }
        categories.sort();
        Evaluated::Output(RawOutput::Screen {
            blocked: !categories.is_empty(),
            categories,
            units: ScreenUnits::Reported { n: 1 },
        })
    }

    /// Read the screen projection (spec 078, 3.3.1). Error messages never
    /// carry any part of the projection, which holds the screened text.
    fn request(&self, projection: &[u8]) -> Result<(String, Option<String>), &'static str> {
        let max = self.max_projection_bytes();
        if projection.len() as u64 > max {
            return Err("projection exceeds the program's input limit");
        }
        let max = usize::try_from(max).unwrap_or(usize::MAX);
        let limits = ParseLimits {
            max_bytes: max,
            max_depth: 4,
            max_string_bytes: max,
            max_collection_len: 8,
            max_total_values: 32,
            max_number_bytes: 32,
            allow_fractional_numbers: false,
        };
        let not_screen = "projection is not a screen projection";
        let doc: Json =
            parse_bounded(projection, &limits).map_err(|_| "projection is malformed")?;
        let obj = doc.as_object().ok_or(not_screen)?;
        let keys: Vec<&str> = obj.keys().map(String::as_str).collect();
        if keys
            != [
                "candidates",
                "instance",
                "operation",
                "options",
                "question",
                "task",
                "values",
            ]
        {
            return Err(not_screen);
        }
        let s = |k: &str, v: &str| obj[k].as_str() == Some(v);
        if !(s("operation", "proposition")
            && s("task", "rustev.screen/1")
            && s("question", "screen")
            && obj["options"] == serde_json::json!(["false", "true"])
            && obj["candidates"].as_array().is_some_and(Vec::is_empty))
        {
            return Err(not_screen);
        }
        let field = match obj["instance"].as_object() {
            Some(i) if i.is_empty() => None,
            Some(i) if i.len() == 1 => match i.get("field").and_then(Json::as_str) {
                Some(f) => Some(f.to_owned()),
                None => return Err(not_screen),
            },
            _ => return Err(not_screen),
        };
        let values = obj["values"].as_object().ok_or(not_screen)?;
        let text = match (values.len(), values.get("text").and_then(Json::as_str)) {
            (1, Some(t)) => t.to_owned(),
            _ => return Err(not_screen),
        };
        if text.len() as u64 > self.program.limits.max_text_bytes {
            return Err("text exceeds the program's max_text_bytes");
        }
        Ok((text, field))
    }
}

/// The descriptor, derived from the program alone (spec 078, 3.6.1): one
/// `proposition` with output `screen`, the sorted rule ids as categories,
/// and `scope: field` exactly when some rule has an `only` list.
fn derive_descriptor(
    program: &ScreenRulesProgram,
    rules: &[CRule],
    artifact: ArtifactId,
) -> BackendDescriptor {
    let mut categories: Vec<String> = rules.iter().map(|r| r.id.clone()).collect();
    categories.sort();
    let scope = if rules.iter().any(|r| r.only.is_some()) {
        ScreenScope::Field
    } else {
        ScreenScope::Value
    };
    let max_text_bytes = program.limits.max_text_bytes;
    BackendDescriptor {
        ranking: None,
        schema: schema::BACKEND.into(),
        backend_id: program.backend_id.clone(),
        artifact,
        operations: vec![OperationSupport {
            isolation: None,
            screen: Some(ScreenProfile {
                policy_version: program.policy_version.clone(),
                categories,
                max_text_bytes,
                text_unit_bytes: max_text_bytes,
                scope,
            }),
            operation: Operation::Proposition,
            output: OutputKind::Screen,
            max_options: 2,
        }],
        input_limit: InputLimit {
            max_bytes: max_text_bytes
                .saturating_mul(6)
                .saturating_add(limits::PROJECTION_OVERHEAD_BYTES),
            on_excess: InputExcess::Refuse,
        },
        determinism: Determinism::Bitwise,
    }
}

impl DecisionBackend for ScreenRulesBackend {
    fn descriptor(&self) -> &BackendDescriptor {
        &self.descriptor
    }

    /// Every call is bounded by the program's `units_per_call`.
    fn cost_model(&self) -> CostModel {
        CostModel::Bounded
    }

    fn cost_bound(&self, _projection: &[u8]) -> CostBound {
        CostBound::Bounded {
            max_units: self.program.cost.units_per_call,
        }
    }

    fn infer<'a>(&'a self, call: AttemptCall<'a>) -> BoxFuture<'a, AttemptReport> {
        Box::pin(async move {
            let charge = Charge::Observed {
                units: self.program.cost.units_per_call,
            };
            let (result, cancel) = match self.evaluate(call.projection, &call.cancel) {
                Evaluated::Output(output) => (Ok(output), CancelAck::NotRequested),
                // 3.3.1: a request this program cannot screen is permanent.
                Evaluated::Failed(detail) => (
                    Err((AdapterFailure::Permanent, detail)),
                    CancelAck::NotRequested,
                ),
                // A local evaluation that observed the signal has stopped.
                Evaluated::Cancelled(point) => (
                    Err((AdapterFailure::Cancelled, format!("cancelled {point}"))),
                    CancelAck::Stopped,
                ),
            };
            AttemptReport {
                result,
                charge,
                cancel,
                remote: RemoteEnd::Finished,
            }
        })
    }
}
