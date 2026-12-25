---
id: "082-telemetry-for-actionable-outcomes"
title: "Telemetry for actionable outcomes (amends 028)"
status: approved
implementation: complete
created: "2026-12-22"
summary: >
  Ratified by the owner on 2026-12-25 (A-105). For a plan that declares `actionability` (spec 033), the
  OpenTelemetry projection refuses every decision that ends `unresolved` or
  `needs_input`, as one counted `projection_unknown` loss. It exports a
  `refused` decision, but without saying who can act and without a log
  record. This spec gives the three outcomes their root span attributes: the
  variant, the party addressed, the remediation code, the causes' kinds, the
  refusing checks and the declared question ids. Remediation parameters,
  question texts, override reasons and the continuation digest are never
  exported. No document, schema or record byte changes; the field catalogue
  gains names.
amends:
  - "028-opentelemetry-evidence-sink"
extends:
  # The projection, the sink, its goldens and tests (3.1 to 3.7).
  - { spec: "028-opentelemetry-evidence-sink", unit: { kind: directory, path: "integrations/rustev-otel/" }, nature: amending }
  # The names of 3.6.5 in the field catalogue. Purely additive.
  - { spec: "002-decision-contract-and-pure-core", unit: { kind: directory, path: "crates/rustev-contract/" }, nature: additive }
  # The Node test of 3.7.
  - { spec: "027-node-and-wasm-bindings", unit: { kind: directory, path: "integrations/rustev-node/" }, nature: additive }
  # Adds 082 to `make verify` and a CI acceptance group at completion.
  - { spec: "001-boundaries-and-authority", unit: { kind: file, path: "Makefile" }, nature: additive }
  - { spec: "001-boundaries-and-authority", unit: { kind: directory, path: "scripts/acceptance/" }, nature: additive }
depends_on:
  - "028-opentelemetry-evidence-sink"
  - "033-provenance-rules-and-actionable-outcomes"
  - "080-telemetry-for-generation-records"
references:
  - { unit: { kind: file, path: "docs/decisions/00-founding-decisions.md" }, role: context }
obligations:
  - id: "I-1"
    kind: invariant
    text: "No exported span, event, attribute, log record or metric carries, from an action, refusal or needs_input outcome, a remediation parameter, a question text, an override reason or a continuation digest, whatever the redaction policy allows."
    anchor: "3-5-what-is-never-exported"
  - id: "I-2"
    kind: invariant
    text: "A record whose judgment outcome is not refused and that projects today projects to the same span lines, and no judgment, run record, plan or evidence byte changes."
    anchor: "3-1-the-outcome-attribute"
  - id: "R-1"
    kind: requirement
    text: "Every judgment outcome variant has rows, so no decision is refused by the projection for its outcome; a variant a later spec adds is still one counted `projection_unknown` loss, never a guessed span."
    anchor: "3-1-the-outcome-attribute"
---

# 082: Telemetry for actionable outcomes (amends 028)

Approved: ratified by the owner on 2026-12-25 (A-105), accepting every
recommendation the draft wrote; implementation is complete (see the
implementation record).
The approved text of 028 is not edited; this spec records what it changes in
it. Spec 081 covers the step kinds and leaves these outcomes to a
separate spec (its question 4). The two are independent and may land in
either order.

## 1. Purpose

A plan that declares `actionability` writes `rustev.judgment/2`. The core
then turns every unresolved outcome into `{reason, action}` (033 3.5.1), and
a policy rule or handler may answer `needs_input` (033 3.7). For a host with
telemetry, after spec 080:

| Outcome of such a plan | Today |
|---|---|
| `propose`, `escalate` | Exported. |
| `unresolved` with its action | Refused before any span is built: "judgment outcome of a later spec". One `projection_unknown` loss. |
| `needs_input` | The same. |
| `refused` | Exported as `rustev.outcome` = `refused` and nothing more. No log record. |

So a host that adopts actionable outcomes loses the traces and metrics of the
decisions that did not proceed, which are the ones an operator looks for, and
with `require_telemetry` their deliveries fail. The decision itself is
unaffected when `require_telemetry` is false.

Spec 028 foresaw part of this: 3.6.1 names `rustev.addressed_to` on
`rustev.decisions` "with B3". Spec 033 is B3 and landed without it. (028 3.9.4
also put B3's refusals under `always_sample_on: refusal`; the sink has done
that since 2026-12-23.)

The test `an_actionable_outcome_is_refused_or_exported_by_name_only` shows
this table with the CLI's committed `actionable` outcomes. Increment 1 turns
it into the tests of the new rows.

## 2. Territory

The `extends` edges:

- `integrations/rustev-otel/` (028, amending): the projection, the sink's
  sampling, metrics and logs, goldens and tests.
- `crates/rustev-contract/` (002, additive): the field catalogue names of 3.6.
- `integrations/rustev-node/` (027, additive): the Node test of 3.7.
- `Makefile` and `scripts/acceptance/` (001, additive): 082 joins
  `make verify` and the `runtime-evidence` acceptance group at completion.

Unchanged: every document, schema and identity, the `rustev.trace/1` line,
the redaction policy document, `rustev-core`, `rustev-runtime`, `accepts`, the
WebAssembly package, and every existing golden.

### 2.1 Binding principles

- **Proposals, never grants.** An exported party or remediation code says who
  could act. It authorizes nobody, and an exported `needs_input` is not a
  request to the caller; the host's own response is.
- **Unresolved, never a default.** `needs_input` is exported as itself, not
  as `unresolved` or as `missing_evidence` (033 3.7.1).
- **Derivation classes and lineage.** The root span keeps 028's
  `rustev.derivation` and lineage attributes for these outcomes.

## 3. Behavior

### 3.1 The outcome attribute

1. `rustev.outcome` gains the value `needs_input`. An unresolved outcome of
   either judgment version is `unresolved`, with 028's
   `rustev.outcome.unresolved_reason`, `.unresolved_fields` and
   `.unresolved_detail` from its reason, under their existing classes.
2. The projection's match over the outcome stays exhaustive, with no
   catch-all, so a new variant does not compile until it has rows or is
   refused by name.
3. A record whose outcome is `propose`, `escalate` or a version 1
   `unresolved` projects to the same bytes as today. A `refused` record gains
   the attributes of 3.2 and 3.3. No committed golden holds one.

### 3.2 The action

On the root span, for the three outcomes:

| Name | Class | Source |
|---|---|---|
| `rustev.outcome.addressed_to` | enum | `action.addressed_to`; for `refused`, its own `addressed_to` |
| `rustev.outcome.computed_party` | enum | `action.computed`; absent for `refused` |
| `rustev.outcome.override` | enum | `none`, `declared` or `remediation`; absent for `refused` |
| `rustev.outcome.remediation` | plan-metadata | the remediation `code`, or `none`; absent for `refused` |
| `rustev.outcome.transient` | enum | `action.transient`; absent for `refused` |
| `rustev.outcome.causes` | enum | the distinct cause kinds, sorted: `input`, `backend`, `budget`, `deadline`, `capability`, `policy`; absent for `refused` |

A code is a built-in or declared name (033 3.6), never a value. A cause's
field, step, resource or site is not exported here: the reason's fields and
the step spans already carry what 028 allows.

### 3.3 The refusals

Each refusal of a `refused` outcome is one root span event
`rustev.outcome.refusal`, in the recorded order, timed at the root's start:

| Key | Class | Source |
|---|---|---|
| `check` | plan-metadata | `check` |
| `subject` | plan-metadata | `subject` |
| `addressed_to` | enum | `action.addressed_to` |
| `remediation` | plan-metadata | the code, or `none` |
| `transient` | enum | `action.transient` |

`rustev.outcome.refusals` (number) on the root span is the number of refusals
the judgment holds, never the number of events exported. 028's limit of 128
events per span applies to the root span's events together, and the
excess is counted in the existing `rustev.events_cut`, so a reader can tell
that refusal events are missing.

### 3.4 The needs-input outcome

| Name | On | Class | Source |
|---|---|---|---|
| `rustev.outcome.needs_input.fields` | root span | plan-metadata | `fields` |
| `rustev.outcome.needs_input.questions` | root span | plan-metadata | the declared question ids, in order |

### 3.5 What is never exported

Under no class and no policy, because none of these is a catalogue field:

1. A remediation's parameters. An authored parameter may be an `input:`
   reference (033 3.6.3), so it can hold a caller's value.
2. A question's `text`. It is a declared literal, but a host reads it from
   the plan by the question's id.
3. An override's `reason`, which is authored prose.
4. The `continuation` digest. A host may accept it back as the source of an
   answer (033 3.7.4), so a trace reader does not need it, and a trace is
   the wrong place for it.

### 3.6 Metrics, sampling, logs and the catalogue

1. `rustev.decisions` gains `rustev.addressed_to`, as 028 3.6.1 states, only
   for the three outcomes. Every other series keeps its attributes.
2. `rustev.unresolved` with scope `outcome` counts an unresolved outcome of
   either version. `needs_input` is not counted there.
3. `always_sample_on: unresolved` covers both versions of the outcome and
   `needs_input`. `refusal` covers `refused` already.
4. With `logs: on`, `refused` and `needs_input` decisions get one log record
   each, with the fixed bodies `decision refused: addressed to <party>` and
   `decision needs input`.
5. The names of 3.2 to 3.4 become catalogue entries with the class shown, the
   event keys as `rustev.outcome.refusal.<key>`. An existing redaction policy
   keeps its identity and its effect.

### 3.7 Goldens and Node

Goldens, each under the default and an all-`allow` policy: `needs_input`,
`unresolved` with its action, and `refused` with two refusals, one of them
with a remediation parameter that is a canary. They are built from the
conformance `actionable` plan and its four CLI inputs. A Node test runs that
plan with `requireTelemetry: true` and checks that a `needs_input` decision is
delivered and that no exported line holds a question's text.

### 3.8 Compatibility and release

A host whose decisions were a counted loss now gets their spans, and with
`require_telemetry` their deliveries succeed. A host
with logs on also gets a log record for a `refused` decision. The
change is additive for `rustev-otel` and the npm package: a minor version
before 1.0 (021 3.2). Ratification opens no release cycle.

## 4. Out of scope

The step kinds of spec 081; the actions that version 2 notices carry; a
change to `rustev.trace/1` or to the redaction policy document; any
suggestion to a host about how to answer its caller (033 3.10).

## 5. Observable negative cases

| Case | Expected |
|---|---|
| An actionable plan ends `unresolved`, `require_telemetry` true | Delivery succeeds; `rustev.outcome` is `unresolved` with its reason and party; the `rustev.unresolved` counter rises. |
| An unresolved reason with a detail, default policy | The detail is withheld, as 028 does for version 1. |
| A `needs_input` outcome | Fields and question ids; no text, no continuation; not counted as unresolved. |
| A remediation parameter that is an `input:` reference to a canary | The canary is in no line, log record or metric, under an all-`allow` policy. |
| An override with a reason | `override` is `declared`; the reason is in no line. |
| A `needs_input` outcome, root sampling `never`, `always_sample_on: unresolved` | The trace is exported. |
| A `refused` outcome with 130 refusals | `rustev.outcome.refusals` is 130; the root span holds at most 128 events. |
| A redaction policy that names `rustev.outcome.continuation` | The policy is refused: not a catalogue field. |
| A record that projects today and is not `refused` | Span lines byte-identical to today's goldens. |

## Increments

One pull request, under 1,000 changed lines with its catalogue entries, tests
and goldens, starting with the failing tests of section 1. Closure follows in
its own pull request.

## Acceptance

- Every row of section 5 has a test, and each of the three outcomes a golden
  (I-1, I-2, R-1).
- Every existing `rustev-otel` golden and test passes unchanged.
- `make code`, `make bindings`, declared verification and `make gate` pass.

## Verification

Declared for `spec-spine verify 082-telemetry-for-actionable-outcomes`; 082 is
in `make verify` and in CI's `runtime-evidence` acceptance group beside 028, 080
and 081. The Node test of 3.7 is in
`integrations/rustev-node/test/telemetry.test.mjs` and runs in `make bindings`
(CI's `bindings` job).

```verify:cli
# 3.6.5: the catalogue entries and their classes.
cargo test -p rustev-contract --locked --test redaction
# 3.1 to 3.6 and the other rows of section 5: the three outcomes' attributes,
# refusal events, metrics, sampling, logs and goldens, nothing 3.5 lists under
# any policy, and a policy that names a field 3.5 keeps out is refused.
cargo test -p rustev-otel --locked --test actionable
# I-2: every earlier golden and test, those of 080 and 081 included.
cargo test -p rustev-otel --locked --test generation --test step_kinds --test golden --test projection --test sink --test redaction_property
```

## Implementation record

**2026-12-25.** `rustev-otel` projects the three outcomes with the rows of 3.2
to 3.4, and the field catalogue has their 14 names and the event
`rustev.outcome.refusal`. The match over the outcome names every variant, so
a new one does not compile until it has rows (R-1). The choices:

- **Refusal events come first** on the root span, before the input and notice
  events, so 028's limit of 128 cuts those before it cuts a refusal.
- **The metric dimension** `rustev.addressed_to` is redacted as the field
  `rustev.outcome.addressed_to`: a policy that drops one drops the other. It
  is read from the record, not added to the public `Facts`, whose fields a
  caller may construct.
- **The log body** of a `refused` decision names the party, as 028's names an
  unresolved reason, whatever the policy says of the attribute.
- **The goldens** are `needs-input`, `unresolved` and `refused`. No committed
  document is the run record of an `actionable` decision, so the tests run
  the plan over its CLI inputs under a manual clock and check each outcome
  against the CLI's own golden. The second refusal is added to the record.

`tests/actionable.rs` has the rows of section 5, and replaces the test
`an_actionable_outcome_is_refused_or_exported_by_name_only`. The Node test of
3.7 is in `telemetry.test.mjs`.

**Closure, 2026-12-25.** The acceptance is declared above, 082 is in
`make verify` and in the `runtime-evidence` acceptance group, and the spec moves
to `complete`. No code changes with it.

## Decisions at ratification

The owner ratified this spec on 2026-12-25 (A-105), accepting each
recommendation below as written. No release cycle is opened.

1. **Ratify, and when.** Recommended: ratify, and ship in the same release as
   the first increment of 081, or before it if 081 waits. The loss covers
   every unresolved decision of an actionable plan.
2. **Never export remediation parameters and question texts (3.5).**
   Recommended: as written. The alternative is a deny class that a host may
   grant by naming the field, as 028 does for an unresolved detail.
3. **`needs_input` under `always_sample_on: unresolved` (3.6.3).**
   Recommended: yes, since a host that keeps every undecided trace wants
   these. The alternative is a new trigger, which changes the sink's
   configuration.
4. **Log records for `refused` and `needs_input` (3.6.4).** Recommended: yes
   for both. 028 3.6.3 lists only `unresolved`, `escalate` and `cancelled`,
   so this widens it; a host with logs on gets more `WARN` records.
5. **Check ids and subjects of refusals (3.3).** Recommended: export them, as
   plan metadata. Both are declared names. The alternative is the count and
   the party only.
