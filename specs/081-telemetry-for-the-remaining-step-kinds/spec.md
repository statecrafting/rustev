---
id: "081-telemetry-for-the-remaining-step-kinds"
title: "Telemetry for the remaining step kinds (amends 028 and 080)"
status: approved
implementation: complete
created: "2026-12-23"
summary: >
  Ratified by the owner on 2026-12-23 (A-102). After spec 080 a host with telemetry can prepare every `rustev.plan/3` plan, but
  the OpenTelemetry projection still refuses, as one counted
  `projection_unknown` loss per decision, any plan that holds an `acquire`,
  `widen`, `extract`, `accept_model_derived`, `rank`, `select` or
  `corroborate` step, and any plan that screens inputs (its lowered screening
  steps are not in the authored definition). Such a host gets no trace, and
  with `require_telemetry` its deliveries fail. This spec gives each of those
  kinds a step span built from the evidence the record already holds: states,
  outcomes, counts, origins and reasons, never a value, a value digest, a
  candidate id or a score. No document, schema or record byte changes; the
  field catalogue gains names. The judgment outcomes `needs_input` and
  `unresolved_action` stay refused.
amends:
  - "028-opentelemetry-evidence-sink"
  - "080-telemetry-for-generation-records"
extends:
  # The projection, its goldens and tests (3.1 to 3.8, 3.10).
  - { spec: "028-opentelemetry-evidence-sink", unit: { kind: directory, path: "integrations/rustev-otel/" }, nature: amending }
  # The names of 3.9 in the field catalogue. Purely additive.
  - { spec: "002-decision-contract-and-pure-core", unit: { kind: directory, path: "crates/rustev-contract/" }, nature: additive }
  # The Node test of 3.10.
  - { spec: "027-node-and-wasm-bindings", unit: { kind: directory, path: "integrations/rustev-node/" }, nature: additive }
  # Adds 081 to `make verify` and a CI acceptance group at completion.
  - { spec: "001-boundaries-and-authority", unit: { kind: file, path: "Makefile" }, nature: additive }
  - { spec: "001-boundaries-and-authority", unit: { kind: directory, path: "scripts/acceptance/" }, nature: additive }
depends_on:
  - "028-opentelemetry-evidence-sink"
  - "032-evidence-quality"
  - "035-screening-seam"
  - "036-mid-plan-acquisition"
  - "038-structured-extraction"
  - "039-model-backed-rank"
  - "070-extract-rules-2"
  - "080-telemetry-for-generation-records"
references:
  - { unit: { kind: file, path: "docs/decisions/00-founding-decisions.md" }, role: context }
obligations:
  - id: "I-1"
    kind: invariant
    text: "No exported span, event, attribute, log record or metric carries, from the evidence this spec projects, an extracted, accepted, corroborated or acquired value, any part of it, a digest of it, a distribution mass, a candidate id, a ranking score or a free-text detail, whatever the redaction policy allows."
    anchor: "3-8-what-is-never-exported"
  - id: "I-2"
    kind: invariant
    text: "A record that projects today projects to the same span lines, and no judgment, run record, plan or evidence byte changes."
    anchor: "3-1-rules-for-every-kind"
  - id: "R-1"
    kind: requirement
    text: "Every step kind of `rustev.definition/2` and every lowered screening step has rows, so no plan is refused for its step kinds; a kind a later spec adds is still one counted `projection_unknown` loss, never a guessed span."
    anchor: "3-1-rules-for-every-kind"
---

# 081: Telemetry for the remaining step kinds (amends 028 and 080)

Approved: ratified by the owner on 2026-12-23 (A-102), accepting every
recommendation the draft wrote; implementation is complete (see the
implementation record).
The approved texts of 028 and 080 are not edited; this spec records what it
changes in them, as 028 3.5.6 foresees ("each of those specs adds its rows to
this table").

## 1. Purpose

Spec 028 3.5.6 reserved step kinds for #76 children B1, B5, B6, B7 and C2, and
each of those specs landed without its rows. Spec 080 let the sink accept
`rustev.run/3` and added `generate`. The rest stay unknown (080 3.3), so for
a host with telemetry:

| Plan holds | Today, after 080 |
|---|---|
| `acquire`, `widen`, `extract`, `accept_model_derived`, `rank`, `select` or `corroborate` | `known_kind` refuses the plan before any span is built. |
| a `screening` section | The evidence names lowered steps (`screen:caller_text:0`) that the plan's `definition` does not hold, so `step_kind` refuses them as "not in the registered plan". Spec 035's screening metrics are lost with the projection. |

Each is one `projection_unknown` loss per decision. The decision is unchanged
when `require_telemetry` is false, and its delivery fails when it is true
(080 3.3). The second row was confirmed on
2026-12-23 by projecting `rustev-core`'s committed `screening.plan.json` with
its `screening.eval.pass.json` evidence, over 080's implementation: the
projection answers "step screen:caller_text:0 is not in the registered plan".
Increment 1 starts with that case as a failing test.

## 2. Territory

The `extends` edges:

- `integrations/rustev-otel/` (028, amending): the projection, its goldens
  and tests.
- `crates/rustev-contract/` (002, additive): the field catalogue names of 3.9,
  four event names and one span name.
- `integrations/rustev-node/` (027, additive): the Node test of 3.10.
- `Makefile` and `scripts/acceptance/` (001, additive): 081 joins
  `make verify` and the `runtime-evidence` acceptance group at completion.

Unchanged: every document, schema and identity, the `rustev.trace/1` line, the
redaction policy document, `rustev-core`, `rustev-runtime`, `accepts`, the WebAssembly
package, and every existing golden.

### 2.1 Binding principles

- **Proposals, never grants.** `accept_model_derived` and `corroborate` spans
  report what the core recorded; an exported `accepted` or a raised grade
  authorizes nothing.
- **Derivation classes and lineage.** A span carries the step's recorded
  derivation (028's `rustev.step.derivation`) and adds none.
- **Unresolved, never a default.** A failed, withheld or skipped request, tier
  or field is exported with its own reason, never as a zero or an empty
  value. A count the record does not hold is an absent attribute.
- **No silent conversion.** Ranks, scores and masses are not turned into
  numbers for a dashboard; they are not exported (3.8).

## 3. Behavior

### 3.1 Rules for every kind

1. The kinds keep 028's step span: one per step evidence row, with 028's
   `rustev.step.*` attributes, its requests' transitions and its attempts.
   This spec adds attributes and events beside them.
2. A step with several requests (a pointwise or pairwise `rank`, a list
   `screen`) has one span that holds them all, as 080 3.2 does for `generate`,
   and none of 028's request attributes, which describe one request.
3. An unresolved reason is exported as its variant name. Its detail and
   fields are not exported.
4. When the core evidence was not produced, a step with requests keeps its
   span, kind and attempts, without the attributes read from evidence.
5. A plan that is not registered leaves the kind `unknown` as today, except
   where the record's own evidence names it (`extraction`, `acceptance`,
   `acquisitions`, `screening`, and a row's `ranking`, `selection` or
   `corroboration`).
6. A record that projects today projects to the same bytes (I-2).

### 3.2 `screen`

A lowered step that the plan's `screening.steps` names has kind `screen`. The
exact helper of a list entry (`screen:<entry>:<n>:items`) has kind `exact`,
from the compiled plan's step detail. The entry, field, verdict and
consequence names are catalogue entries already (spec 035).

| Name | On | Class | Source |
|---|---|---|---|
| `rustev.screening.entry` | span | plan-metadata | `entry` |
| `rustev.screening.count.pass`, `.blocked`, `.unavailable`, `.empty` | span | number | verdicts of the step's values |
| `rustev.screening.result` event: `field`, `verdict`, `consequence` | event | plan-metadata, enum, enum | one per screened value |

The screener's `categories` and the item id are not exported (3.8). The
`rustev.screening` and `rustev.screening.units` metrics keep their definition
and now reach a host whose plan screens inputs.

### 3.3 `acquire` and `widen`

| Name | On | Class | Source |
|---|---|---|---|
| `rustev.acquisition.outcome`, `rustev.acquisition.stopped_by` | step span | enum | the evidence entry |
| `rustev.acquisition.guard` | step span | plan-metadata | the guard, when skipped |
| `rustev.acquisition.truncated`, `rustev.acquisition.items` | step span | number | `truncated`, length of `items` |
| `rustev.widen.tier` event: `tier`, `outcome`, `source`, `operation`, `relaxation`, `items_received`, `unique_items_added`, `duplicates`, `pages` | step span | plan-metadata for names, enum for `outcome`, number for the rest | one per tier, in order |

Each `rustev.run/3` acquisition record (one page request) is a child span
`rustev.acquire` of its step, from its first dispatch to its last end, with
the tier index, page, result (`page`, `failed`, `not_supplied`), cache state
and age, and number of attempts. Each attempt is an
`rustev.acquisition.attempt` event with its end, remote state, cancellation
and charged units. A record with no attempt (a cache hit) starts and ends at
the step's start.

028 3.5.6 reserved `rustev.widen.tier` as a span. A tier has no recorded
times, so this spec makes it an event rather than invent them.

### 3.4 `extract`

| Name | On | Class | Source |
|---|---|---|---|
| `rustev.extraction.request_outcome` | span | enum | `succeeded`, `failed`, `withheld`, `skipped` |
| `rustev.extraction.request_reason` | span | enum | the failure, absence or skip reason |
| `rustev.extraction.fallback` | span | enum | `none` or `bound`; not its identity digest |
| `rustev.extraction.count.extracted`, `.fallback`, `.absent` | span | number | field origins |
| `rustev.extraction.field` event: `field`, `origin`, `reason`, `derivation`, `rejected` | event | plan-metadata, enum, enum, enum, number | one per declared field; `rejected` is the count of rejected items |

An absence whose reason is a request failure exports `reason`
`request_failed`; the span's `request_reason` says which. An attempt of an
extract step has `gen_ai.operation.name` `extract`.

### 3.5 `accept_model_derived`

Every attribute is on the step span.

| Name | Class | Source |
|---|---|---|
| `rustev.acceptance.field` | plan-metadata | `field` |
| `rustev.acceptance.outcome` | enum | `accepted`, `passed_through`, `dropped`, `unresolved` |
| `rustev.acceptance.cause` | enum | the dropped cause; `absence` for any absence reason |
| `rustev.acceptance.validation` | enum | `not_applied`, `passed`, `failed`, `fault` |
| `rustev.acceptance.origin` | enum | `supplied`, `extracted`, `fallback`, `host_extracted`; never the host's producer |

### 3.6 `rank` and `select`

Every attribute is on the step span of the kind named.

| Name | Step kind | Class | Source |
|---|---|---|---|
| `rustev.ranking.mode` | rank | enum | `listwise`, `pointwise`, `pairwise` |
| `rustev.ranking.count.pool`, `.ranked`, `.unranked`, `.dropped` | rank | number | list lengths |
| `rustev.ranking.partial` | rank | enum | `partial` |
| `rustev.ranking.score_disagreements` | rank | number | as recorded |
| `rustev.ranking.comparisons`, `rustev.ranking.inconsistent_pairs`, `rustev.ranking.cyclic_triples` | rank | number | pairwise only; cyclic triples absent when `not_observable` |
| `rustev.selection.k`, `rustev.selection.shortfall` | select | number | as recorded |
| `rustev.selection.count.model`, `.backfill` | select | number | entry origins |
| `rustev.selection.model` | select | enum | `ranked`, `failed` |
| `rustev.selection.backfill` | select | enum | `none`, `not_needed`, `used`, `unresolved` |

A decision with at least one backfilled entry adds one to the
`rustev.fallbacks` counter with `kind` `backfill`, the value 028 3.6.1
reserved. An exact `rank` operation keeps today's projection.

### 3.7 `corroborate`

Every attribute is on the step span.

| Name | Class | Source |
|---|---|---|
| `rustev.corroboration.outcome` | enum | `corroborated`, `uncorroborated`, `contradicted` |
| `rustev.corroboration.grade_before`, `.grade_after` | enum | the recorded grades |
| `rustev.corroboration.count.supports`, `.contradicts`, `.no_evidence` | number | check results |

### 3.8 What is never exported

Under any policy, and with no catalogue entry that would let a policy allow
it (I-1):

1. Extraction and acceptance evidence may retain a value (spec 038, 3.12.1):
   neither it, its digest, its items, its distribution masses nor the
   provider's reported text is exported.
2. Item and page digests of an acquisition, the claim digest of a
   corroboration, and the text digest of a screening. A digest of short
   content can be found by guessing (080 3.4.1).
3. Candidate ids, positions, scores and wins of a ranking or selection, and
   the item id of a screening. Counts answer an operator's question; the
   evidence record answers the rest.
4. The free-text detail of any unresolved reason, and a screener's category
   names, which a backend writes.

Spec 035, 036 and 039 catalogued some such names (for example
`rustev.acquisition.digest` and `rustev.screening.text_digest`). They stay
in the catalogue and unused by this projection.

### 3.9 The field catalogue

The names above that are not entries become entries with the class shown.
Event attributes are catalogued as `<event>.<key>`. Events added:
`rustev.screening.result`, `rustev.widen.tier`, `rustev.acquisition.attempt`
and `rustev.extraction.field`. Span added: `rustev.acquire`. The arrays
`trace_fields::event::ALL` and `trace_fields::span::ALL` grow, so their array
types change, as in 080 3.7.3. An existing policy keeps its identity and its
effect.

### 3.10 Goldens and Node

Goldens, each under the default and an all-`allow` policy, from records the
repository already holds: `runtime.acquire-widen`, `runtime.rules-first-partial`
(`extract` and `accept_model_derived`), a listwise ranking with a backfilled
selection, the lodging corroboration, and an input-screening decision. Every
existing golden keeps its bytes. A Node test runs a plan with input screening
and `requireTelemetry: true`, and checks that delivery succeeds and that no
exported line holds the screened text.

### 3.11 Compatibility and release

1. A host whose plans were a counted loss now gets their spans; with
   `require_telemetry` its deliveries succeed. More spans are exported, so a
   host that sizes its collector by span count should expect them.
2. A new `StepBody` variant must add rows or be refused by name: the
   projection's match stays exhaustive (R-1).
3. The change is additive for `rustev-otel` and the npm package, a minor
   version before 1.0 (021 3.2). Ratification opens no release cycle.

## 4. Out of scope

The judgment outcomes `needs_input` and `unresolved_action`, which the
projection also refuses today; metrics beyond 3.2 and 3.6; exporting per
candidate or per item detail; a change to `rustev.trace/1`, the redaction
policy document or `rustev trace tail`'s code.

## 5. Observable negative cases

| Case | Expected |
|---|---|
| A plan with input screening, `require_telemetry` true | Delivery succeeds; `screen` spans; the screening metrics count. |
| A blocked screened text | `verdict` `blocked` and its consequence; no text, digest, item id or category. |
| A widening whose first tier fails | A tier event with `outcome` `failed`; no failure detail. |
| A page served from the cache | A `rustev.acquire` span with no attempt event. |
| An extract request withheld by a blocked screen | `request_outcome` `withheld`, `request_reason` `screen_blocked`; every field `absent`. |
| An extract step the rules filled | `request_outcome` `skipped`, reason `rules_filled`; no attempt span. |
| Retained extraction and acceptance values, masses and provider text set to canaries | None in any line, under an all-`allow` policy. |
| A pairwise rank with `cyclic_triples` `not_observable` | The attribute is absent, not zero. |
| A selection short of `k` | `shortfall` as recorded; no candidate id. |
| A record without core evidence | Step and attempt spans; none of the evidence attributes. |
| A record that projects today | Span lines byte-identical to today's goldens. |

## Increments

Each in its own pull request, under 1,000 changed lines with its catalogue
entries, tests and golden:

1. `screen` (3.2) and `corroborate` (3.7), with the failing test of section 1
   first and the Node test.
2. `extract` (3.4) and `accept_model_derived` (3.5).
3. `rank` and `select` (3.6).
4. `acquire` and `widen` (3.3), and closure.

## Acceptance

- Every row of section 5 has a test, and every kind a golden (I-1, I-2, R-1).
- Every existing `rustev-otel` golden and test passes unchanged, except the
  080 tests that assert a kind of this spec is refused. Those move to the
  outcome refusals that remain.
- `make code`, `make bindings`, declared verification and `make gate` pass.

## Verification

Declared for
`spec-spine verify 081-telemetry-for-the-remaining-step-kinds`; 081 is in
`make verify` and in CI's `runtime-evidence` acceptance group beside 028 and
080. The Node test of 3.10 is in
`integrations/rustev-node/test/generation.test.mjs` and runs in
`make bindings` (CI's `bindings` job).

```verify:cli
# 3.9: the catalogue entries and their classes, and a policy naming each.
cargo test -p rustev-contract --locked --test redaction
# 3.1 to 3.8 and the rows of section 5: every kind's spans, events and
# attributes, nothing 3.8 lists under any policy, and the kinds' goldens.
cargo test -p rustev-otel --locked --test step_kinds
# I-2: every earlier golden and test, 080's included.
cargo test -p rustev-otel --locked --test generation --test golden --test projection --test sink --test redaction_property
```

## Implementation record

**Increment 1, 2026-12-25 (`screen`, `corroborate`).** `rustev-otel`'s
projection gives both kinds their rows of 3.2 and 3.7, and the catalogue gains
the names those tables add, with the event `rustev.screening.result`. Of the
events of 3.9 only this one is added so far. How the text was read where it
left a choice:

- **The kind.** A registered plan's `screening.steps` name a `screen` step, and
  the helper of a list entry is `exact` only when the compiled plan holds it as
  an exact step. An id that only looks like one of them is still unknown.
  Without a registered plan the record's evidence of a screened input names the
  step; the helper has no such evidence and stays `unknown`.
- **One span for a list (3.1.2).** The evidence has one row per item. The span
  states `rustev.step.status`, its value kind, derivation and unresolved reason
  only where every row agrees; the counts by verdict say the rest. The
  `rustev.unresolved` metric still counts each row.
- **No item id (3.8.3).** An item's id is the row's instance and part of its
  attempts' ids. So a `screen` span has no `rustev.step.instance`, and an
  attempt of a list `screen` has no `rustev.attempt.id`, under any policy. A
  screen of one input keeps 028's request attributes and its attempt id.
- **No evidence, no counts.** A screen that a refusal withdrew before its
  verdict has a span without `rustev.screening.*` attributes, not zeros.
- **The corroboration golden** is the lodging package's evidence-quality
  decision. Its acquisition decision holds an `acquire` step, so it stays a
  counted loss until increment 4.

`tests/step_kinds.rs` holds the tests, and the Node test of 3.10 is in
`generation.test.mjs`. The goldens are `screening.*` and `corroboration.*`; the
all-`allow` policy of the earlier goldens keeps the names it had, as 080 did.

**Increment 2, 2026-12-25 (`extract`, `accept_model_derived`).** Both kinds have
their rows of 3.4 and 3.5, with their catalogue names and the event
`rustev.extraction.field`. The choices:

- **`request_reason`** of a request withheld because an earlier request failed
  is `request_failed`, as it is for a field.
- **The operation name `extract`** comes from the plan or, without a registered
  plan, from the record's extraction evidence.
- **What 3.4 and 3.5 do not list stays out:** a failing record subfield, the
  calibration, the backend id on the step span (it is on each attempt), and
  the detail of a validation fault.

The `extraction.*` golden is the conformance suite's
`runtime.rules-first-partial` record, and the tests also read its `skipped`
counterpart. The other cases of section 5 change the evidence of one of the
two, and each changed record is parsed again before it is projected. 080's test
of a step kind without rows now uses `rank`, since `extract` has rows.

**Increment 3, 2026-12-25 (`rank`, `select`).** Both kinds have their rows of
3.6, with their catalogue names, and the `rustev.fallbacks` counter its
`backfill` kind. The choices:

- **One span for a ranking (3.1.2).** It holds every request. It states 028's
  request attributes only when the ranking is listwise with one request; a
  pointwise or pairwise ranking has as many requests as its pool gives, so its
  span states none, also when that is one.
- **No candidate id (3.8.3).** A pointwise request's instance, and so its
  attempts' ids, hold the candidate's id: those attempts have no
  `rustev.attempt.id`, under any policy. Listwise and pairwise instances hold
  only an order or a schedule index, and keep it. No ranking span has a
  `rustev.step.instance`.
- **An unresolved ranking** has no `rustev.ranking.*` attribute, since the
  evidence holds no ranking then; its span has the status and reason.
- **`rustev.ranking.partial`** is a boolean of class `enum`, as 3.6 states and
  as 028 classes its own booleans (`rustev.timing.deadline_expired`).
- **Sampling.** 028 3.9.4 puts a backfill under the `fallback` trigger of
  `always_sample_on` when it lands, so a backfilled decision now is.
- **A proposal's parameter** that is a whole selection stays under 028's
  lineage rule: dropped by default, exported when the host names that
  parameter. 3.8 is about what the step evidence holds.

The `ranking.*` golden is the core's committed evidence of a listwise ranking
with a backfilled selection, which holds no requests; the tests of requests run
a scripted ranker. 080's test of a step kind without rows now reads the
conformance suite's widening decision.

**Increment 4, 2026-12-25 (`acquire`, `widen`).** Both kinds have their rows of
3.3, with their catalogue names, the span `rustev.acquire` and the events
`rustev.widen.tier` and `rustev.acquisition.attempt`. Every step kind now has
rows, so the projection's kind match is exhaustive and cannot fail (R-1). The
choices:

- **The page span's names** are the catalogue's of spec 036 where it has them
  (`tier_index`, `page`, `cache`, `cache.age_ms`), and `rustev.acquisition.result`
  and `.attempts` beside them. An attempt event adds `charge_kind` to the
  charged units, as 028 does for an attempt, so an estimate is not read as an
  observed charge; an unknown charge has no units.
- **The step's window** is that of its page requests' attempts. A step or a page
  request with no attempt has `rustev.timing` `not_recorded`.
- **Tier events are a `widen` step's only.** An `acquire` step's evidence holds
  one tier, whose counts its own span states.
- **A failed tier or page** states `failed` and no reason, as 3.3 lists; the
  attempts' ends say what happened, and the step's status has its reason.
- **Without evidence** the page spans stay, from the run record; without a
  registered plan as well, the kind is `unknown`.
- **028's `rustev.acquisition.duration` histogram** stays reserved: this spec
  does not name it.

The `acquisition.*` golden is the conformance suite's `runtime.acquire-widen`
record. The tests also read its retried page and expired window records; the
failed tier, cache hit, skipped step and withheld page change the evidence of
the first. 080's test of a counted loss now uses a judgment of a later
version, since no step kind lacks rows.

**Closure, 2026-12-25.** The acceptance is declared above, 081 is in
`make verify` and in the `runtime-evidence` acceptance group, and the spec moves
to `complete`. No code changes with it.

**2026-12-27, test only (no claim of this spec changes).** Rules no test
held are now tested. Each ranking count states its own number (3.6), and the
backfill, tier, cache and charge names no other test reached are stated
(3.3, 3.6).

**2026-12-27, code follows the text of 3.8.3 (no claim of this spec changes).**
Without a registered plan the request itself says that it screens an input or
ranks, and its item or candidate id is withheld as with one; the step's kind
stays `unknown` (3.1.5). Tests: `integrations/rustev-otel/tests/step_kinds.rs`.

## Decisions at ratification

The owner ratified this spec on 2026-12-23 (A-102), accepting each
recommendation below as written. No release cycle is opened.

1. **Ratify, and the release.** Recommended: ratify, and ship in the first
   minor release after its last increment. Increment 1 alone is useful, so a
   release may carry it before the others.
2. **All kinds, or screening only.** Recommended: all, in the order above.
   Input screening comes first because it needs no new step kind in a
   definition: any plan that screens an input is lost today.
3. **No ids, no digests, no categories (3.8).** Recommended: as written. The
   alternative is candidate and item ids under class `id`, which 028 exports
   for exact rankings.
4. **`needs_input` and `unresolved_action`.** Recommended: a separate small
   spec, since they change the root span and not a step. Until then such a
   decision stays one counted loss.
5. **Tiers as events (3.3).** Recommended: yes. The alternative is spans with
   times the record does not hold.
