---
id: "078-deterministic-output-phrase-screening"
title: "A deterministic phrase screener for generated text (amends 005, 035 and 037)"
status: approved
implementation: complete
created: "2026-12-16"
summary: >
  Ratified by the owner on 2026-12-16 (A-97) for release 0.9.0, for
  issue #640 gap 1: ships a deterministic output screener
  for generation steps. Spec 037 3.11 item 5 already screens each valid
  generated text field through a backend serving spec 035's `screen`
  operation and gives a blocked field its backstop with `screen_blocked`,
  and spec 035's evidence already records the field path, the screener's
  categories and a digest of the text, never the text. What is missing is a
  screener: every shipped backend and adapter declares `screen: None`, and
  035 section 4 leaves a reference screener out of scope. This spec adds a
  second program kind to spec 005's rules crate, `rustev.screen-rules/1`:
  a versioned list of rules, each an id, a field scope and up to 256 literal
  phrases or anchored token patterns, matched without regular expressions
  or backtracking. Its backend serves `screen` with the matched rule ids as
  the verdict's categories, so evidence names the rule and never the
  matched text; its artifact identity is the program's digest, so any list
  change changes the bound screener's `DescriptorId` and the `PlanId`. A
  rule may be scoped to named generated fields: 035's screen profile gains
  the optional member `scope: field`, and 037's output screening request
  then names the field it carries. It also records that 037's interim
  "until spec 035 is implemented" refusals have had no effect since 037
  increment 8. The text result's exposure through the Node binding is
  spec 079.
amends:
  - "005-reference-backends"
  - "035-screening-seam"
  - "037-generation-steps"
extends:
  # The screen-rules document, validation, matcher, descriptor, plan check,
  # `ScreenRulesBackend` and the schema-dispatching loader (3.1 to 3.7).
  - { spec: "005-reference-backends", unit: { kind: directory, path: "backends/rustev-backend-rules/" }, nature: amending }
  # The optional `scope` member of the screen profile and its JSON Schema (3.8.1).
  - { spec: "002-decision-contract-and-pure-core", unit: { kind: directory, path: "crates/rustev-contract/" }, nature: additive }
  # The input-screening candidate filter and the field-scoped request
  # projection and its bound (3.8.2, 3.8.3).
  - { spec: "002-decision-contract-and-pure-core", unit: { kind: directory, path: "crates/rustev-core/" }, nature: amending }
  # The plan refusal's `field_scoped` shortfall in the shared surface, the
  # regenerated WebAssembly declarations, and the remote adapter's screen
  # profile test fixture (3.8.1, 3.8.2).
  - { spec: "027-node-and-wasm-bindings", unit: { kind: directory, path: "crates/rustev-surface/" }, nature: additive }
  - { spec: "027-node-and-wasm-bindings", unit: { kind: directory, path: "integrations/rustev-wasm/" }, nature: additive }
  - { spec: "009-remote-adapter-protocol", unit: { kind: directory, path: "integrations/rustev-remote-http/" }, nature: additive }
  # `--rules`, `rulesBackends` and `command`'s rules input call the loader (3.6.3).
  - { spec: "006-cli-surface", unit: { kind: directory, path: "crates/rustev-cli/" }, nature: additive }
  - { spec: "027-node-and-wasm-bindings", unit: { kind: directory, path: "integrations/rustev-node/" }, nature: additive }
  # Tests only: generation end to end and replay (3.9).
  - { spec: "003-runtime-execution-and-evidence", unit: { kind: directory, path: "crates/rustev-runtime/" }, nature: additive }
  - { spec: "004-evaluation-and-replay", unit: { kind: directory, path: "crates/rustev-eval/" }, nature: additive }
  # New source files join the reviewed archive lists.
  - { spec: "031-public-api-and-release-family", unit: { kind: directory, path: "tools/rustev-release/" }, nature: additive }
  # Adds 078 to `make verify` and a CI acceptance group at completion.
  - { spec: "001-boundaries-and-authority", unit: { kind: file, path: "Makefile" }, nature: additive }
  - { spec: "001-boundaries-and-authority", unit: { kind: directory, path: "scripts/acceptance/" }, nature: additive }
depends_on:
  - "002-decision-contract-and-pure-core"
  - "005-reference-backends"
  - "021-packaging-and-first-release"
  - "035-screening-seam"
  - "037-generation-steps"
references:
  - { unit: { kind: file, path: "docs/decisions/00-founding-decisions.md" }, role: context }
obligations:
  - id: "I-1"
    kind: invariant
    text: "A screen-rules verdict is a pure function of the program and the projection: the same program and projection give byte-identical outputs in every build, with no I/O, clock, randomness or state between calls."
    anchor: "3-4-matching"
  - id: "I-2"
    kind: invariant
    text: "No screen-rules output, error or evidence entry carries any part of the screened text or of a matched span; a verdict names only rule ids."
    anchor: "3-5-the-verdict"
  - id: "I-3"
    kind: invariant
    text: "Changing any behavior-affecting item of a screen-rules program (a rule id, scope, phrase, pattern, anchor, boundary, case mode, limit, cost or policy version) changes its ArtifactId, the derived DescriptorId and the PlanId of every plan whose output screener it is."
    anchor: "3-7-identity"
  - id: "I-4"
    kind: invariant
    text: "A plan, descriptor, request or evidence document that involves no screen-rules program and no field-scoped screener keeps its bytes and identities."
    anchor: "3-10-compatibility"
  - id: "R-1"
    kind: requirement
    text: "A generated text field that matches a rule in scope for it takes its backstop (or absence) with reason `screen_blocked`, is never repaired, and its screening evidence names the field path and the matched rule ids; replay reproduces the text result and evidence byte for byte with no dispatch."
    anchor: "3-9-generation-end-to-end"
  - id: "R-2"
    kind: requirement
    text: "A field-scoped screener is bound only to generate output screening; every other screening binding refuses it with category 5 `no_capable_backend`."
    anchor: "3-8-field-scope-amends-035-and-037"
---

# 078: A deterministic phrase screener for generated text (amends 005, 035 and 037)

Approved: ratified by the owner on 2026-12-16 (A-97) for release 0.9.0,
accepting every recommendation the draft wrote; implemented in three
increments (see the implementation record).
The approved
texts of 005, 035 and 037 are not edited; this spec records what it changes
in them. Section numbers such as "037 3.11" refer to those specs.

## 1. Purpose

A host that generates user-facing text often has rules about what that text
must never say. Issue #640's example is a recommendation page whose copy is
cached and shared across users with different budgets, so it must never
make a price or budget claim. Such rules are cheap to check
deterministically with a fixed list, after generation and after repair,
with the field's backstop as the fallback.

Spec 037 already has that shape. With `screen.output: screener{backend}`
each valid generated text field is screened once, one field per request; a
block gives the field its backstop with `screen_blocked` and no repair;
spec 035 3.13 evidence records the field reference, the verdict, the
screener's categories and a digest of the text; replay supplies captured
verdicts. The compiler accepts `screener{backend}` since 037 increment 8,
part b (2026-10-26).

Two things keep a host from using it:

1. **No screener is shipped.** The rules backend, the embedding backend and
   every adapter declare `screen: None`, and 035 section 4 lists "a
   reference screener backend" as out of scope. A host can declare a
   `screen` profile on its own `DecisionBackend` (nothing in 035 or 037
   restricts which backend serves `screen`), but each host then writes and
   identifies its own matcher.
2. **A screener cannot tell fields apart.** A screen request's projection
   carries only the text (`values.text`, instance `{}`), so one screener
   applies one list to every field of a step. A list "per field or field
   group", as #640 asks, needs one step per field group today.

This spec closes both: a deterministic, identified phrase screener in the
rules crate, and an optional field scope for screeners. It makes no claim
about the quality of generated text and ships no domain list; the host
supplies its own.

## 2. Territory

The `extends` edges, added at ratification:

- `backends/rustev-backend-rules/` (005, amending): the
  `rustev.screen-rules/1` document, its validation, matcher, descriptor
  derivation, plan check, the `ScreenRulesBackend` type and the loader that
  dispatches on a document's `schema` (3.1 to 3.7).
- `crates/rustev-contract/` (002, additive): the optional `scope` member of
  the screen profile (3.8.1) and its JSON Schema.
- `crates/rustev-core/` (002, amending): the screener filter of 035
  screening entries and the request projection and its bound for a
  field-scoped output screener (3.8.2, 3.8.3).
- `crates/rustev-cli/` (006, additive) and `integrations/rustev-node/`
  (027, additive): the `--rules` reader and `rulesBackends` (and
  `command`'s rules input) call the loader, so a screen program registers
  where a rules program does (3.6). No flag, field or option is added.
- `crates/rustev-runtime/` (003, additive): tests only, the end-to-end
  cases of 3.9.
- `crates/rustev-eval/` (004, additive): tests only, replay of 3.9.
- `tools/rustev-release/` (031, additive): new source files join the
  reviewed archive lists.
- `Makefile` and `scripts/acceptance/` (001, additive): at completion, 078
  joins `make verify` and CI's acceptance group beside 037.

Unchanged: every existing document's bytes (3.10); spec 037's origin
vocabulary, repair rules and text result; spec 035's consequences,
verdict cache and evidence schema; `rustev.rules/1` and its evaluation.

### 2.1 Binding principles

- **Proposals, never grants.** A pass verdict authorizes nothing; it only
  lets a generated field stand as presentation (035 2.1).
- **Derivation classes and lineage.** Unchanged. A screening verdict is
  model-derived under 035 whatever the screener; this spec does not
  reclassify deterministic screeners (3.11, decision 4).
- **Unresolved, never a default.** A screener failure is
  `screen_unavailable` (037 3.11 item 5), never a pass.
- **No silent conversion.** A `screen` output is never converted to a
  label, distribution or probability (035 3.3.2).
- **Pure core.** The matcher lives in the rules crate, which performs no
  I/O and reads no clock; `rustev-core` gains no dependency.

## 3. Behavior

### 3.1 The program, `rustev.screen-rules/1`

A JSON document, parsed with the contract's bounded parser under
`DESCRIPTOR_V1` like `rustev.rules/1` (005 3.2): unknown fields and
duplicate keys refused, every field required, enums `snake_case`.

```text
program  = { schema: "rustev.screen-rules/1", backend_id, policy_version,
             limits: { max_text_bytes }, cost: { units_per_call },
             case: exact | ascii_insensitive, rules: [rule] }
rule     = { id, fields: "all" | { only: [field_name] }, any: [pattern] }
pattern  = { anchor: none | start | end | whole, boundary: word | none,
             atoms: [atom] }
atom     = { text: string } | "digits" | "ws" | "opt_ws"
```

Illustrative (a "no price or budget claims" list):

```json
{ "schema": "rustev.screen-rules/1", "backend_id": "copy-screen",
  "policy_version": "2026-12-16.1",
  "limits": { "max_text_bytes": 4096 }, "cost": { "units_per_call": 0 },
  "case": "ascii_insensitive",
  "rules": [
    { "id": "price.currency-amount", "fields": "all", "any": [
      { "anchor": "none", "boundary": "none", "atoms": [ { "text": "$" }, "opt_ws", "digits" ] },
      { "anchor": "none", "boundary": "word", "atoms": [ "digits", "opt_ws", { "text": "usd" } ] } ] },
    { "id": "budget.claim", "fields": { "only": ["headline", "why"] }, "any": [
      { "anchor": "none", "boundary": "word", "atoms": [ { "text": "within your budget" } ] },
      { "anchor": "none", "boundary": "word", "atoms": [ { "text": "cheapest" } ] } ] } ] }
```

### 3.2 Validation and limits

`ScreenRulesBackend::new` refuses a program with a typed error naming the
rule, pattern or atom (`rules[1].any[0].atoms[2]`) when any of these fails.
Every limit is a constant of schema version 1.

| Item | Rule |
|---|---|
| `backend_id` | as 005 3.3: 1 to 64 bytes of `[a-z0-9._-]` |
| `policy_version` | 1 to 64 bytes of printable ASCII (U+0021 to U+007E) |
| `max_text_bytes` | 1 to 16 384 (037's largest text field) |
| `units_per_call` | as 005 3.12 |
| rules | 1 to 64 (035 3.2.1's category bound); ids unique |
| rule `id` | 1 to 64 bytes matching `[a-z0-9][a-z0-9._-]{0,63}` |
| `fields.only` | 1 to 32 names, unique, each matching 037 3.2's field-name pattern `[a-z][a-z0-9_]{0,63}` |
| `any` | 1 to 256 patterns per rule, at most 1 024 per program |
| `atoms` | 1 to 16 per pattern, at least one not `opt_ws`; no two adjacent whitespace atoms (`ws`, `opt_ws`) |
| `text` atom | 1 to 128 bytes; no `Cc` character; does not begin or end with U+0020 and holds no two adjacent U+0020; under `ascii_insensitive`, no ASCII upper-case letter (the canonical form is lower case) |

### 3.3 The request

1. The backend serves one operation, `proposition` with output `screen`.
   The projection must be spec 035's screen projection: `operation`
   `proposition`, `task` `rustev.screen/1`, `question` `screen`, `options`
   `["false", "true"]`, `candidates` empty, `values` holding exactly
   `text`, a string, and `instance` either `{}` or `{"field": <name>}`
   (3.8.3). Anything else, a projection over the descriptor's input limit,
   or a `text` over `max_text_bytes` fails the request `permanent`, which
   the runtime supplies as `backend_unavailable`, so the field takes
   `screen_unavailable` (037 3.11 item 5).
2. An instance without `field` reaches only rules with `fields: "all"`. An
   instance naming a field reaches `all` rules and every rule whose `only`
   list holds that name.

### 3.4 Matching

1. **Characters.** The text is matched as a sequence of Unicode scalar
   values. Under `ascii_insensitive` ASCII `A` to `Z` in the text are
   mapped to lower case before matching; no other character is changed.
   There is no Unicode case folding, normalization or confusable mapping
   (005 section 4 keeps text normalization beyond ASCII case out).
2. **Whitespace** is this closed set, fixed by the schema version and
   independent of the toolchain's Unicode tables: U+0009 to U+000D,
   U+0020, U+0085, U+00A0, U+1680, U+2000 to U+200A, U+2028, U+2029,
   U+202F, U+205F and U+3000.
3. **Word characters** are ASCII letters and digits, `_`, and every
   non-ASCII scalar not in the whitespace set.
4. **Atoms.**
   - `text{s}` matches `s` character for character, except that each
     U+0020 in `s` matches a run of one or more whitespace characters.
   - `digits` matches one or more ASCII digits, where a single `,` or `.`
     between two digits continues the run (`1,299.99` is one run).
   - `ws` matches one or more whitespace characters; `opt_ws` zero or more.
5. **No backtracking.** Each atom consumes the longest run it can at its
   position and never gives any back; a pattern matches at a start position
   when every atom in order matches. So matching is a pure function, and
   one pattern costs at most the text length times the pattern's bytes.
6. **Anchors and boundaries.** `start` requires the match to begin at the
   text's first character, `end` to end at its last, `whole` both.
   `boundary: word` requires the character before the match (if any) and
   the character after it (if any) not to be word characters.
7. A rule **matches** a text when any of its patterns matches at some start
   position; the order of rules and patterns never changes the verdict.

### 3.5 The verdict

1. The output is 035's `screen{blocked, categories, units}`: `blocked` is
   true exactly when at least one rule in reach (3.3.2) matches;
   `categories` is the sorted list of every matching rule's id (empty on a
   pass); `units` is `reported{1}`.
2. No output, error message or diagnostic carries the text, a matched span,
   a pattern's text or an offset. Spec 035 3.13 evidence then records, per
   screened field, the field reference (`output:<step>/<field>`), the
   item, the text digest, the verdict, the rule ids as categories and the
   screener's identities: the rule id and field path #640 asks for, with
   the text digest-only as 037 3.15.1 requires.

### 3.6 Descriptor, loading and setup

1. The descriptor is derived from the program alone (005 3.9): one
   operation entry, `proposition` with output `screen` and `max_options` 2,
   whose `screen` profile is `policy_version` from the program, the rule
   ids as `categories` (sorted), `max_text_bytes` from the program,
   `text_unit_bytes` equal to `max_text_bytes`, and `scope: field` exactly
   when some rule has an `only` list (3.8.1); `input_limit` refuses past
   `max_text_bytes * 6 + 1024` bytes; determinism `bitwise`; no ranking.
2. `rustev_backend_rules::load(bytes)` reads the document's `schema` and
   returns a rules backend for `rustev.rules/1` or a screen backend for
   `rustev.screen-rules/1`, and refuses any other schema naming both.
   `RulesBackend::from_bytes` keeps its behavior.
3. The CLI's `--rules`, Node's `rulesBackends` and `command`'s rules
   input call `load`, so a screen program is registered and described
   wherever a rules program is. No new flag or option is added.
4. `check_plan(plan)` reports every generate step bound to this backend as
   output screener whose text fields cannot be screened (a field's
   `max_bytes` over `max_text_bytes`), and every `only` name that is no
   text field of any bound step (a likely typo, reported, never refused at
   run time).

### 3.7 Identity

The artifact identity is the tagged digest over `rustev.screen-rules/1`
and the program's canonical bytes (005 3.10.1). Every behavior-affecting
item is in the program, so any change changes the `ArtifactId`, the
derived `DescriptorId` and, because 037 3.5 binds the output screener's
`DescriptorId` into the generate step's plan binding, the `PlanId`.
`prepare` refuses a backend loaded with a changed program for a plan
compiled against the old one (005 3.10.4). The evaluation semantics of 3.4
are fixed by the schema version; changing them is `rustev.screen-rules/2`.

### 3.8 Field scope (amends 035 and 037)

1. **The profile member.** 035 3.2.1's screen profile gains the optional
   member `scope`: `value` (the default, omitted, so every existing
   descriptor keeps its bytes) or `field`. A field-scoped screener applies
   lists per generated field, so it needs the field's name.
2. **Where it binds.** A field-scoped screener satisfies only a generate
   step's `screen.output: screener{backend}`. For a 035 `screening` entry
   (input screening, 035 3.5.4) it is not a candidate, and when no
   candidate remains the refusal is category 5 `no_capable_backend` with
   the shortfall `field_scoped`.
3. **The request.** For a field-scoped output screener, 037 3.11 item 5's
   request projection carries `instance: {"field": "<field name>"}` in
   place of `{}`; the worst-case projection bound adds that member's
   canonical bytes for the longest field name. For a `value` screener the
   request is byte-identical to today's.

### 3.9 Generation end to end

With a screen program bound as a generate step's output screener:

1. a valid generated text field that matches a rule in reach takes its
   declared backstop (or `absent{screen_blocked}` when it has none) with
   reason `screen_blocked` and is never repaired (037 3.11 item 5);
2. a field that matches nothing is accepted with origin `generated` or
   `repaired`;
3. a field whose `max_bytes` exceeds the program's `max_text_bytes` is
   refused at compile (category 5, 035 3.5.4), never truncated;
4. list fields are not screened: their items are options of a declared
   vocabulary, authored with the definition (037 3.2), so a vocabulary
   option that must never appear is removed from the vocabulary. #640's
   "block only the failing items of a list field" therefore needs no
   mechanism; a free-text bullet list is a `lines: multi` text field and
   is screened, and blocked, as one field;
5. replay of a capture supplies the captured verdicts with no dispatch and
   reproduces the text result and evidence byte for byte (037 increment 8,
   part b).

### 3.10 Compatibility

1. No existing document changes bytes or identity: `scope` is omitted
   when `value`, a value-scoped request is unchanged, and
   `rustev.rules/1` and its evaluation are untouched.
2. **037's interim refusals.** 037 3.5's phase b clause "until spec 035 is
   implemented, a projection that can carry untrusted text or a
   `screen.output` other than `none`" and the paragraph after 037 3.11
   item 5 describe the state before 035 was implemented. Since 037
   increment 8 (parts a and b, 2026-10-26) neither refusal exists: the
   compiler applies 035's `unscreened_text` check and compiles
   `screener{backend}`. This spec records that those clauses have no
   effect; 037's text is otherwise unchanged.
3. **Release.** New public items in `rustev-backend-rules` and the new
   profile member in `rustev-contract` are public API additions, which
   spec 021 3.2 assigns to the minor version before 1.0. The proposed
   target is 0.9.0, as the owner decided (decision 1).

### 3.11 What this spec amends in 005, 035 and 037

- 005 3.1: the rules crate also serves `screen` through a separate program
  kind; the `rustev.rules/1` backend still serves only `logits`.
- 005 section 4: regular expressions and normalization beyond ASCII case
  stay out of scope; the token atoms of 3.4.4 are not a pattern language.
- 035 section 4: "a reference screener backend" is no longer out of scope
  for the deterministic list screener of this spec; any particular
  model-based screener and detection quality stay out.
- 035 3.2.1, 3.5.4: the `scope` member and its binding rule (3.8).
- 037 3.11 item 5: the field-scoped request projection (3.8.3).
- 037 section 4's "quality claims about generated text" stay out of
  scope: a phrase list makes no quality claim.

## 4. Out of scope

Model-based screening or any judgement of text quality; shipped domain
lists; regular expressions, Unicode case folding, normalization or
confusable detection (a model can evade a literal list with look-alike
characters or paraphrase; the list is a deterministic floor, not a
guarantee); screening list-field items (3.9.4); per-line blocking inside a
multi-line field; rewriting or redacting text; exposing the text result
through the Node binding (spec 079); the service's response (spec 042);
input screening with field scope (3.8.2).

## 5. Observable negative cases

| Case | Expected |
|---|---|
| A program with 65 rules, a duplicate rule id, 257 patterns in a rule, 1 025 in a program, 17 atoms, two adjacent whitespace atoms, only `opt_ws`, or a `text` atom with a control character, a leading space or (under `ascii_insensitive`) an upper-case letter | Refused by `ScreenRulesBackend::new`, naming the item. |
| `load` given `rustev.extract-rules/1` or an unknown schema | Refused, naming both accepted schemas. |
| A projection that is not the screen projection, or a `text` over `max_text_bytes` | `permanent`; the field takes `screen_unavailable`. |
| `$ 1,299` against `[text "$", opt_ws, digits]` | Blocked, categories `["price.currency-amount"]`. |
| `cheapest` in `field: tags`-scoped text, rule `only: ["headline"]` | Pass: the rule is not in reach. |
| `Cheapest` under `ascii_insensitive`; under `exact` | Blocked; pass. |
| `cheapestly` with `boundary: word` | Pass. |
| `within   your budget` against `text "within your budget"` | Blocked: each space matches a whitespace run. |
| Two rules both matching | Blocked, both ids, sorted, whatever the rule order. |
| A screen output or error inspected for the text or a span | Neither appears. |
| One phrase, rule id, scope, anchor, case mode, limit or `policy_version` changed | Different `ArtifactId`, `DescriptorId` and `PlanId`. |
| A backend loaded with a changed program, plan compiled against the old one | `prepare` refuses with `DescriptorMismatch`. |
| A field-scoped screener named by a 035 `screening` entry | Category 5, shortfall `field_scoped`. |
| A generate field with `max_bytes` 8 192, screener `max_text_bytes` 4 096 | Category 5 at compile. |
| A blocked generated field with a repair round left | `backstop{screen_blocked}`, no repair request. |
| Capture replayed offline | Byte-identical text result and evidence, zero dispatch. |
| A plan with no screen program, and today's descriptors | Byte-identical plans, descriptors and requests. |

## Increments

Each a separately reviewed pull request of about 1,000 changed lines or
fewer (generated files excluded), in this order:

1. **The program and matcher.** `rustev.screen-rules/1`, validation (3.2),
   matching (3.4), the verdict (3.5) and identity (3.7) in the rules crate,
   with unit tests for every row of section 5 the crate alone reaches.
2. **Field scope and descriptor.** The `scope` profile member and schema
   (3.8.1), the screener filter and request projection in the core (3.8.2,
   3.8.3), the derived descriptor, `load` and `check_plan` (3.6), and the
   CLI and Node registration paths.
3. **End to end and closure.** Runtime and replay tests of 3.9 with a
   generate step and a screen program; 078 joins `make verify` and CI's
   acceptance group beside 037.

## Acceptance

- Every validation rule of 3.2 has a failing program and a passing
  neighbour, each limit at and one past its bound.
- Each atom, anchor, boundary and case mode of 3.4 is tested, including the
  whitespace set, non-ASCII word characters and possessive `digits`;
  repeated evaluation is byte-identical (I-1).
- No output or error carries screened text (I-2), checked with a canary.
- Changing any program item changes `ArtifactId`, `DescriptorId` and
  `PlanId`; an unchanged program reproduces them (I-3).
- Through `rustev-runtime`, a generate step with a screen program as output
  screener: a matching field takes `backstop{screen_blocked}` with no
  repair, its evidence names `output:<step>/<field>` and the rule id; a
  non-matching field is `generated`; a field-scoped rule applies only to
  its fields (R-1).
- The capture replays offline byte for byte with zero dispatch (R-1).
- A field-scoped screener is refused for input screening (R-2).
- Every existing golden, plan, descriptor, request and conformance case
  keeps its bytes (I-4); `make boundaries` passes.
- `make code`, declared verification and `make gate` pass.

## Verification

Declared for `spec-spine verify 078-deterministic-output-phrase-screening`
by the closing increment; 078 is in `make verify` and in CI's
`integrations-core` acceptance group beside 037.

```verify:cli
# 3.1 to 3.7: the program, validation, matching, verdict, identity,
# descriptor, `load` and `check_plan`.
cargo test -p rustev-backend-rules --locked
# 3.8: field scope at compile; the screening refusal and request bound.
cargo test -p rustev-core --locked --test generation_compile --test screening_compile
# 037 3.11 item 5: the generation stage's output screening is unchanged.
cargo test -p rustev-runtime --locked --test generation
# 3.9: a screen program as output screener through the runtime, and replay.
cargo test -p rustev-eval --locked --test generation_replay
```

## Implementation record

Planned increments, each a separately reviewed pull request: (1) the
program and matcher; (2) field scope and the descriptor; (3) end to end and
closure (see Increments).

**Increment 1 (2026-12-16): the program and matcher.**
`backends/rustev-backend-rules/src/screen.rs` adds the
`rustev.screen-rules/1` document (`ScreenRulesProgram`), its validation
with every limit of 3.2 (`ScreenProgramError`, a type of its own, so
`ProgramErrorKind` of `rustev.rules/1` is unchanged), the request reader
of 3.3.1, matching of 3.4 and the verdict of 3.5, and identity of 3.7
(`ScreenRulesBackend::new`, `from_bytes`, `artifact`, `evaluate`).
Matching precomputes, for each position, where the whitespace and digit
runs starting there end, so every atom is a constant-time step or a
literal comparison and nothing backtracks. A request failure's message
names the reason only, never any part of the projection, since a parse
error's text could quote it. The backend does not yet implement
`DecisionBackend` or derive a descriptor: both need the `scope` member
of 3.8.1 and come in increment 2. Tests:
`backends/rustev-backend-rules/src/screen_tests.rs` (13: every row of
section 5 the crate alone reaches, each limit at and one past its bound,
the whitespace set, case modes, anchors, boundaries, possessive atoms, a
canary that never appears in an output or error, byte-identical repeats,
cancellation, identity under each program item, and adversarial inputs).

**Increment 2, part a (2026-12-17): field scope in the contract and the
core.** `rustev-contract`'s `ScreenProfile` gains `scope: ScreenScope`
(`value`, the default, omitted when serialized, or `field`), so every
existing descriptor keeps its bytes and `DescriptorId` (3.8.1, 3.10.1);
an explicit `null`, an unknown value or a non-string is refused. The core
refuses a field-scoped screener as a candidate for a 035 `screening` entry
with the shortfall `field_scoped`, so with none left the refusal is
category 5 `no_capable_backend` (3.8.2); the plan refusal's JSON and the
serve refusal's compiler reasons carry it. For a field-scoped output
screener the request's `instance` is `{"field": "<name>"}` and the
projection bound adds that member for the longest text field name; a
value-scoped request is byte-identical to before (3.8.3). The compiler
and the evaluator decide field scope from the same operation, the
`proposition` with output `screen`. Tests: `rustev-contract`
`screening_wire` and `042_serve_documents`, `rustev-core`
`screening_compile` and `generation_eval`. Part b adds the rules crate's
descriptor, `load` and `check_plan` (3.6) and the CLI and Node
registration paths.

**Increment 2, part b (2026-12-17): the screen backend, its descriptor,
`load` and `check_plan`.** `ScreenRulesBackend` implements
`DecisionBackend` and answers with the `screen` output of 3.5; a request
it cannot screen fails `permanent`. Its descriptor is derived from the
program alone (3.6.1): one `proposition` with output `screen` and
`max_options` 2, the sorted rule ids as categories, `text_unit_bytes`
equal to `max_text_bytes`, `scope: field` exactly when a rule has an
`only` list, an input limit of `max_text_bytes * 6 + 1024` bytes refused
past it, determinism `bitwise`, no ranking. Increment 1's request reader
already read `instance: {"field": <name>}` and applied `only` lists by
that name, as 3.3 and 3.8.3 require, so it is unchanged. `load(bytes)`
(`src/load.rs`) reads the document's `schema` and returns a
`LoadedBackend`, `Rules` or `Screen`, which itself implements
`DecisionBackend`, so a caller registers either kind the same way; any
other schema, or none, is refused naming both (3.6.2).
`ScreenRulesBackend::check_plan` returns `ScreenPlanFinding`s, a type of
its own so `PlanMismatchKind` is unchanged: a descriptor other than the
one the plan bound, a text field over `max_text_bytes`, and an `only` name
that is no text field of any bound step (3.6.4). The CLI's `--rules`,
Node's `rulesBackends` and `command`'s rules input call `load` (3.6.3);
`run` refuses on the first two findings, as on a rules program's
mismatches, and never on an unknown `only` name. The release consumer
check loads only the rules example and keeps `RulesBackend::from_bytes`.
Tests: `backends/rustev-backend-rules/tests/screen_backend.rs` (descriptor
bytes and identity for value and field scope, `load` of both schemas and
refusals, evaluation through the trait with field-scoped requests, a
generate plan binding a field-scoped program as output screener within
its input limit, and every `check_plan` finding), `rustev-cli` `plan` and
`run` (`--rules` accepts a screen program, refuses another schema), and
`rustev-node` `commands` (the rules input loads a screen program).

**Increment 3 (2026-12-17): generation end to end and closure.**
`crates/rustev-eval/tests/generation_replay.rs` runs 3.9 through
`rustev-runtime` with a `rustev.screen-rules/1` program, loaded with
`load`, as a generate step's output screener beside a scripted generator,
captures each decision and replays it offline. A field-scoped program
blocks `headline` (`budget.claim`, scoped to it) with
`backstop{screen_blocked}` and one generate request, though a repair round
is left, while the same phrase in `why` passes, since the rule is out of
reach there; each request names its field and the list field `tags` is
not screened. Evidence holds one entry per text field with
`output:item_text/<field>`, the rule ids as categories, the text digest,
the verdict and the screener's backend, artifact and descriptor
identities, and the run record holds no screened text. A value-scoped
program sends `instance: {}` and names both matching rules, sorted. Replay
reproduces the text result and judgment byte for byte, twice, with zero
dispatch to either backend. A changed phrase changes the `ArtifactId`,
`DescriptorId` and `PlanId`, an unchanged program reproduces them, and
`prepare` refuses the old plan with `DescriptorMismatch`; an 8 192-byte
text field against a 4 096-byte program is category 5 at compile and
binds at 8 192. The tests live in `rustev-eval`, which already
dev-depends on the runtime and the rules crate, rather than in
`rustev-runtime`: a dev-dependency there on the rules crate would change
`Cargo.lock`, and `rustev-runtime --test generation` keeps covering the
generation stage's screening with scripted screeners. 078 joins `make
verify` and the `integrations-core` acceptance group beside 037, and its
Verification section is declared.

Section 5 coverage, by row:

| Row | Test |
|---|---|
| Program limits refused, naming the item | `rustev-backend-rules` `screen_tests::validation_limits_at_and_past_their_bounds` |
| `load` of another schema | `screen_backend::load_dispatches_on_schema_and_names_both_accepted_schemas` |
| Not the screen projection, text over the limit: `permanent`; field takes `screen_unavailable` | `screen_backend::evaluation_through_the_trait_applies_only_lists_by_the_requested_field` (`permanent`); `rustev-runtime` `generation::output_screening_verdicts_and_repair_request_count` (a `permanent` screener gives `screen_unavailable`) |
| `$ 1,299`; out-of-reach scope; case modes; `cheapestly`; whitespace runs; two rules | `screen_tests::section_5_examples`, `case_modes`, `anchors_and_boundaries`, `atoms`; end to end in `generation_replay::a_field_scoped_screen_program_blocks_in_reach_fields_without_repair_and_replays` and `a_value_scoped_screen_program_names_every_matching_rule_and_replays` |
| No text or span in an output or error | `screen_tests::verdict_and_errors_carry_no_text`; the run record in `generation_replay::a_field_scoped_screen_program_blocks_in_reach_fields_without_repair_and_replays` |
| A changed program item changes `ArtifactId`, `DescriptorId`, `PlanId` | `screen_tests::identity_moves_with_every_item`; `generation_replay::a_changed_screen_program_changes_the_plan_and_prepare_refuses_the_old_plan` |
| `prepare` refuses a changed program | `generation_replay::a_changed_screen_program_changes_the_plan_and_prepare_refuses_the_old_plan` |
| A field-scoped screener for a 035 `screening` entry | `rustev-core` `screening_compile::field_scoped_screener_is_no_input_screening_candidate` |
| `max_bytes` 8 192 against `max_text_bytes` 4 096 | `generation_replay::a_text_field_longer_than_the_program_limit_is_refused_at_compile` |
| A blocked field with a repair round left | `generation_replay::a_field_scoped_screen_program_blocks_in_reach_fields_without_repair_and_replays` |
| Capture replayed offline | both `generation_replay` end-to-end tests |
| No screen program: unchanged bytes | `rustev-contract` `screening_wire::screen_scope_is_omitted_when_value_and_binds_identity_when_field`, `rustev-core` `identity` and `reference_plans`, and every existing golden and conformance case, unchanged |

**Two refusals added (2026-12-23).** A field-scoped screener was refused as the
screener of a `screening` entry but accepted as the runtime fallback of its
lowered step (3.8.2, R-2); it is now refused there too, as spec 035's record of
this date states. `ScreenRulesBackend::new` accepted a typed program whose
`schema` is not `rustev.screen-rules/1`, which `load` and `from_bytes` already
refused (3.1). Tests:
`screening_compile::a_fallback_screener_meets_the_checks_of_the_bound_one` and
`screen_tests::a_typed_program_of_another_schema_is_refused`.

**2026-12-27, test only (no claim of this spec changes).** Rules no test
held are now tested. Rule ids, field names, backend ids and policy versions
are checked at every byte and at their lengths, and a refusal names the
rule, pattern and atom (3.2). Only the whole screen projection is answered,
and a text of exactly `max_text_bytes` is screened (3.3.1).

**2026-12-27, code (no requirement of this spec changes).** The refusal of a
screen program that does not parse, and of the other documents this backend
loads, names the place and the kind of the error (spec 002, 3.2.6).

## Decisions at ratification

The owner ratified this spec on 2026-12-16 (A-97), accepting each
recommendation below as written, and opened the 0.9.0 cycle.

1. **Ratify, and choose the release.** Recommended: ratify as written and
   ship in 0.9.0 with spec 079 (both add public API, a minor version
   before 1.0). Decided: 0.9.0.
2. **A program kind in the rules crate, not a new crate or a host-only
   route.** Recommended as written: the rules crate already owns
   deterministic, identified programs, and every surface already loads it.
   A host may still declare `screen` on its own backend; nothing here
   restricts that.
3. **Field scope as a profile member (3.8), rather than one step per field
   group.** Recommended: it is additive and keeps today's bytes. The
   alternative needs no 035 or 037 change, but splits one item's text
   across steps and requests.
4. **Verdicts stay model-derived.** 035 classes every screening verdict
   model-derived, and a deterministic screener does not change that,
   since nothing reads a verdict as a decision value. Recommended: keep.
5. **List fields are not screened** (3.9.4). Recommended: keep; #640's
   item-level blocking is met because list items are authored vocabulary
   options. Per-line blocking inside a multi-line field would change
   037's per-field origin and is left out.
