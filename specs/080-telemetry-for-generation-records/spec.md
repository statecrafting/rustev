---
id: "080-telemetry-for-generation-records"
title: "Telemetry for generation run records (amends 028)"
status: approved
implementation: complete
created: "2026-12-19"
summary: >
  Ratified by the owner on 2026-12-22 (A-98), for issue #649. The OpenTelemetry sink (spec 028) keeps the core
  seam's default and accepts only `rustev.run/1`, so the runtime refuses
  to prepare any `rustev.plan/3` plan (every plan compiled from a
  `rustev.definition/2`, which includes every plan with a generate step)
  for a host that attached telemetry: `sink_version_unsupported`. A Node
  engine with telemetry therefore cannot run generation plans. This spec
  lets the sink accept `rustev.run/2` and `rustev.run/3`, and projects the
  `generate` step kind that 028 3.5.6 reserved for #76 child B5 (#63): a
  step span with the generation evidence's state, text origin, counts and
  per-field origins, and never a generated value or a digest of one. Other
  reserved step kinds stay `projection_unknown`, as 028 already states. It
  carries spec 079 section 5 row 8's telemetry half as acceptance. No
  document, schema or record byte changes; the contract's closed field
  catalogue gains the names this spec exports (amended 2026-12-22, A-99).
amends:
  - "028-opentelemetry-evidence-sink"
extends:
  # `OtelSink`'s accepted run versions, the `generate` projection, its golden
  # and tests (3.1 to 3.5).
  - { spec: "028-opentelemetry-evidence-sink", unit: { kind: directory, path: "integrations/rustev-otel/" }, nature: amending }
  # The names of 3.8 in the field catalogue, and the `rustev.text.field`
  # event name. Purely additive: no existing entry, document, identity or
  # byte changes.
  - { spec: "002-decision-contract-and-pure-core", unit: { kind: directory, path: "crates/rustev-contract/" }, nature: additive }
  # The Node test of 3.6.
  - { spec: "027-node-and-wasm-bindings", unit: { kind: directory, path: "integrations/rustev-node/" }, nature: additive }
  # Adds 080 to `make verify` and a CI acceptance group at completion.
  - { spec: "001-boundaries-and-authority", unit: { kind: file, path: "Makefile" }, nature: additive }
  - { spec: "001-boundaries-and-authority", unit: { kind: directory, path: "scripts/acceptance/" }, nature: additive }
depends_on:
  - "028-opentelemetry-evidence-sink"
  - "037-generation-steps"
  - "063-node-binding-parity"
  - "079-node-decide-returns-generated-text"
references:
  - { unit: { kind: file, path: "docs/decisions/00-founding-decisions.md" }, role: context }
obligations:
  - id: "I-1"
    kind: invariant
    text: "No exported span, event, attribute, log record or metric carries a generated field's value, any part of it, its value digest or its byte length beyond the per-field `byte_length` number this spec lists, whatever the redaction policy allows."
    anchor: "3-4-what-is-never-exported"
  - id: "I-2"
    kind: invariant
    text: "Accepting `rustev.run/2` and `rustev.run/3` changes no judgment, no run record byte, no receipt of the primary sink and no projection of a `rustev.run/1` record."
    anchor: "3-1-accepted-record-versions"
  - id: "R-1"
    kind: requirement
    text: "A record whose plan holds a step kind the projection does not know is counted under exactly one loss reason, `projection_unknown`, and never yields a guessed span."
    anchor: "3-3-other-step-kinds"
---

# 080: Telemetry for generation run records (amends 028)

Approved: ratified by the owner on 2026-12-22 (A-98), accepting every
recommendation the draft wrote, and amended on the owner's decision of the
same day (A-99): the field catalogue gains this spec's names (3.8), which
the ratified text wrongly left out. Implemented (see the implementation
record). The approved text of 028 is not edited; this spec records
what it changes in it, as 028 3.5.6 foresees ("each of those specs adds its
rows to this table").

## 1. Purpose

Spec 037 added generate steps and the `rustev.plan/3` and `rustev.run/3`
documents but did not add the `generate` rows that 028 3.5.6 reserved for
it. Spec 028's sink never overrides the core seam's `accepts`
(`crates/rustev-core/src/seams.rs`), whose default is `rustev.run/1`
alone. The runtime's `prepare` (`crates/rustev-runtime/src/lib.rs`)
refuses a plan 3 when its sink does not accept `rustev.run/3`, and
`TeeSink::accepts` requires both the host's primary sink and the
telemetry sink to accept it. So any host that tees its evidence to
telemetry, and every Node engine configured with `telemetry` (spec 063),
is refused every plan compiled from a `rustev.definition/2`, generation
or not. Spec 079 could therefore test its section 5 row 8 ("the sink's
received record and telemetry: no generated text") only for the sink,
the judgment and the gauges, and recorded the gap.

## 2. Territory

The `extends` edges:

- `integrations/rustev-otel/` (028, amending): `OtelSink` and `TeeSink`
  accept the run versions of 3.1; the projection's `generate` step kind,
  attributes and events (3.2); the golden span tree for a generation
  record (3.5).
- `crates/rustev-contract/` (002, additive): the field catalogue
  (`trace_fields`, spec 028 3.1) gains the names of 3.8 and the
  event name `rustev.text.field`.
- `integrations/rustev-node/` (027, additive): the Node test of 3.6.
- `Makefile` and `scripts/acceptance/` (001, additive): 080 joins
  `make verify` and CI's acceptance group at completion.

Unchanged: every document, schema and identity of `rustev-contract`, the
`rustev.trace/1` span line, the redaction policy document, every existing
catalogue entry and its class, `rustev-core`, `rustev-runtime`, the CLI's
code (`rustev trace tail` decides what to show from the catalogue, so it
shows the new names once they are in it), the WebAssembly package, and
every existing golden.

### 2.1 Binding principles

- **Proposals, never grants.** Telemetry about generated text is
  observation; it authorizes nothing.
- **Derivation classes and lineage.** A generate step span carries the
  step's state and per-field origins as the record states them; it adds
  no class.
- **Unresolved, never a default.** A field with no value is exported with
  its `absent` origin and reason, never as an empty value or a zero
  length.
- **No silent conversion.** Counts are numbers, origins and reasons enums;
  nothing is summarized into a score.

## 3. Behavior

### 3.1 Accepted record versions

1. `OtelSink::accepts` answers true for `rustev.run/1`, `rustev.run/2`
   and `rustev.run/3`, the versions the projection already parses
   (`project`, 028 increment 3 record). `OtelSink::run_schema` keeps the
   default.
2. `TeeSink::accepts` is unchanged: both sinks must accept. A primary
   sink that accepts only `rustev.run/1` keeps the refusal, as without
   telemetry.
3. A `rustev.run/1` record projects to the same span lines as before;
   every existing golden keeps its bytes (I-2).

### 3.2 The generate step kind

For each `rustev.evidence/2` `generation` entry, the projection's step
span for that step (the span that already holds the step's requests and
attempts) has `rustev.step.kind` `generate` and the attributes below. The
root gains `rustev.text_origin` (enum), reserved by 028 3.5.4: the
decision's origin, computed from the summed `counts` of every generation
entry by the contract's own rule for a text result (spec 037 3.10): `none`
when no field holds a value, `generated` when none is a backstop or absent,
`backstop` when none is generated or repaired, else `partial`. It therefore
equals the `text_origin` of the same decision's text result. A record
without generation entries has no such attribute.

| Attribute | Class | Source |
|---|---|---|
| `rustev.generation.state` | enum | `state` (`ran`, `skipped`) |
| `rustev.generation.skip_reason` | enum | the skip reason, when skipped |
| `rustev.generation.text_origin` | enum | `text_origin` |
| `rustev.generation.items` | number | length of `items` |
| `rustev.generation.count.generated`, `.repaired`, `.backstop`, `.absent` | number | `counts` |
| `rustev.generation.count.reason.<reason>` | number | `counts.reasons` |
| `rustev.generation.notices` | number | length of `notices` |

One `rustev.text.field` event per item and declared field, after the
step's transitions and within 028 3.5.5's cap of 128 events per span:

| Event attribute | Class | Source |
|---|---|---|
| `item` | id | the item's `id`, joined as 028 joins instance ids |
| `field` | plan-metadata | the field name |
| `origin` | enum | `generated`, `repaired`, `backstop`, `absent` |
| `reason` | enum | the backstop or absent reason (`screen_blocked` among them) |
| `source` | enum | `fresh`, `served_from_cache` |
| `truncated` | enum | `truncated` |
| `byte_length` | number | `byte_length`, absent when the record omits it |

A `rustev.notice` event (028 3.5.5) per generation notice carries `kind`
(enum) and the step (plan-metadata). Attempts of a generate step keep
028's attempt attributes; `gen_ai.operation.name` is `generate`
(028 3.5.4 lists the operations it knows, and this spec adds one).

### 3.3 Other step kinds

The other step kinds 028 3.5.6 reserved (`acquire`, `widen`, `extract`,
`screen`, a model-backed `rank`) and those of later specs (`select`,
`corroborate`, `accept_model_derived`) stay unknown to the projection. A
record that holds one is a projection error counted as
`projection_unknown`, never a guessed span, and the decision proceeds
under 028 3.8's tee rules: unchanged when `require_telemetry` is false,
failed delivery when it is true (R-1). Each of those kinds needs its own
spec to add its rows.

### 3.4 What is never exported

1. The generation evidence holds no generated value: only origins,
   lengths and `value_digest`. The projection exports none of the
   `value_digest` members, and no context digest (`context`), under any
   policy: a digest of a short generated or context text can be found by
   guessing, and 028's keyed digest is for catalogue content fields, not
   these (I-1).
2. The text result (`rustev.text-result/1`) never reaches a sink (079
   R-1), so the projection cannot see the values; no content event
   (028 3.5.7) is defined for generated fields.
3. An attempt's `failed.detail` stays `free-text-detail`, withheld unless
   the policy allows that class (028 3.4).

### 3.5 Golden

`integrations/rustev-otel` gains a golden span tree for a generation
record: the conformance suite's `runtime.text-result` record and its
registered plan, with one field `generated`, one `absent{invalid_output}`,
and a repair attempt.

### 3.6 Node: 079 row 8, telemetry half

A Node test configures an engine with a JSONL telemetry exporter, runs the
generation plan of 079's tests against scripted host backends, and checks:
the plan prepares; the exported lines include a `generate` step span;
and no exported line contains any generated field value from the decide
result's `text`, nor any `value_digest` from the record (I-1). The
existing test of the sink's record, the judgment and the gauges is
unchanged.

### 3.7 Compatibility and release

1. A host with telemetry that was refused a plan 3 now prepares it. No
   accepted plan, record or span line changes.
2. `rustev-otel` and the npm package change behavior additively; spec
   021 3.2 puts a consumer-contract addition in a minor version before
   1.0. Ratification opens no release cycle.
3. `rustev-contract` changes additively, except that the public constant
   `trace_fields::event::ALL` grows from five names to six, and so changes
   its array type. A consumer that wrote the length into its own code
   recompiles with the new one.

### 3.8 The field catalogue

Spec 028 3.1 makes the catalogue the closed table of exportable names: a
policy that names a field outside it is refused (028 3.4.2), and
`rustev trace tail` withholds an attribute or event outside it (028
3.11.3). The names this spec exports are therefore catalogue entries, each
with the class its table in 3.2 states:

1. `rustev.generation.skip_reason` (enum); `rustev.generation.items`,
   `rustev.generation.notices`, `rustev.generation.count.generated`,
   `.repaired`, `.backstop` and `.absent` (number); and
   `rustev.generation.count.reason.<reason>` (number), one entry per reason
   of the contract's `TextReason` (`screen_blocked`, `screen_unavailable`,
   `deadline`, `retries_exhausted`, `invalid_output`, `backend_unavailable`,
   `budget_exhausted`, `not_attempted`), never a template: the reasons are a
   closed set. `rustev.generation.state` and `rustev.generation.text_origin`
   are already entries (spec 037).
2. The event `rustev.text.field` and its attributes, catalogued as 028
   catalogues event attributes, `<event>.<key>`: `item` (id), `field`
   (plan-metadata), `origin`, `reason`, `source`, `truncated` (enum) and
   `byte_length` (number).
3. `rustev.notice.step` (plan-metadata). `rustev.notice.kind` is already an
   entry.
4. `rustev.text_origin` (enum), on the root. It is a name of its own beside
   `rustev.generation.text_origin`: a decision may have up to eight generate
   steps, each with its own origin, and a policy or a query can then address
   the decision's without matching a step's, as with `rustev.derivation` and
   `rustev.step.derivation`.

No entry is a content field, and none names a value digest or a context
digest: 3.4 is unchanged, and the entries `rustev.generation.value_digest`
and `rustev.generation.context_digest` that spec 037 added stay unused by
this projection. A policy's identity covers its own bytes only, so every
existing policy keeps its identity and its effect; a policy that names one
of these fields was refused before and is accepted now.


## 4. Out of scope

Projection of the other reserved step kinds (3.3); generated text or its
digests in telemetry under any policy; metrics for generation (counts per
origin as OpenTelemetry metrics); a change to `rustev.trace/1`, the
redaction policy document, an existing catalogue entry or the code of
`rustev trace tail`; `TeeSink::run_schema`
forwarding the primary's selection, which is a separate question (a plan
2 decision teed to telemetry records `rustev.run/1` whatever the primary
selected; this spec neither relies on nor changes that).

## 5. Observable negative cases

| Case | Expected |
|---|---|
| A plan 3 with a generate step, Node engine with telemetry | Prepares; decides; the generate step span is exported. |
| A plan 3 with an `extract` step, telemetry, `require_telemetry` false | Prepares; the decision is unchanged; `projection_unknown` counted once. |
| The same with `require_telemetry` true | Delivery fails as 028 3.8 states for a telemetry failure. |
| A primary sink accepting only `rustev.run/1`, teed | Still `sink_version_unsupported`. |
| Any exported line for a generation decision | No generated value, no `value_digest`, no context digest. |
| A field `absent{invalid_output}` | Event with `origin` `absent`, `reason` `invalid_output`, no `byte_length`. |
| A field `backstop{screen_blocked}` | Event with `origin` `backstop`, `reason` `screen_blocked`. |
| A redaction policy naming a field of 3.8 | Accepted; `rustev trace tail` shows the field when its policy allows it. |
| A skipped generate step beside one whose every field is `generated` | Root `rustev.text_origin` `generated`, as in the text result. |
| A `rustev.run/1` record | Span lines byte-identical to today's goldens. |

## Increments

First, with the amendment of 2026-12-22 (A-99): the catalogue entries of
3.8 and their contract test. Then the rest, in one pull request of well
under 1,000 changed lines: `accepts` on
`OtelSink`, the projection's generate kind, the golden, `rustev-otel`
tests for every row of section 5 except the Node row, the Node test of
3.6, and closure (080 joins `make verify` and CI's acceptance group
beside 028).

## Acceptance

- Every row of section 5 has a test (I-1, I-2, R-1).
- Every existing `rustev-otel` golden and test passes unchanged.
- The Node test of 3.6 passes in `make bindings`.
- `make code`, `make bindings`, declared verification and `make gate`
  pass.

## Verification

Declared for `spec-spine verify 080-telemetry-for-generation-records`; 080 is
in `make verify` and in CI's `runtime-evidence` acceptance group beside 028.
The Node test of 3.6 is in
`integrations/rustev-node/test/generation.test.mjs` and runs in
`make bindings` (CI's `bindings` job).

```verify:cli
# 3.8: the catalogue entries and their classes, and a policy naming each.
cargo test -p rustev-contract --locked --test redaction
# 3.1 to 3.5 and every row of section 5 but the Node row: the accepted
# versions, the generate step's span, attributes and events, the root's
# origin, no text and no digest under any policy, the unknown step kinds, and
# every golden, 028's unchanged.
cargo test -p rustev-otel --locked --test generation --test golden --test projection --test sink --test redaction_property
```

## Implementation record

- **The catalogue** (with the amendment of 2026-12-22): the entries of 3.8
  and `event::TEXT_FIELD`. The all-`allow` policy of 028's goldens names
  every catalogue field, and a policy's identity covers the names it lists,
  so the golden tests keep that policy to the names it had and pass this
  spec's names only to the generation golden: 028's goldens keep their bytes.
- **The rest.** `rustev-otel`: `OtelSink::accepts` answers from the one list
  `project` checks. The projection builds one step span per generation
  entry and puts under it every request of that step (one per item, repair
  round and screened output), where it built one span per request before; a
  decision whose evidence was not produced groups its generate requests the
  same way. Such a span has none of 028's request attributes
  (`rustev.step.result`, `.target`, `.optimization.*`, `.reused_from`),
  which describe one request. A transition is timed at its own request's
  start, field and notice events at the step's end. A generate step's kind
  comes from the record's own evidence, so it is `generate` even when the
  plan is not registered. An attempt that screens generated output carries
  no `gen_ai.operation.name`. `skip_reason` is the variant's name
  (`outcome_not_matched`, `source_unresolved`), without the unresolved
  value's detail. A registered plan that holds a step kind of 3.3 is
  refused before any span is built, whatever its record recorded of that
  step (R-1). `tests/generation.rs` covers section 5; the goldens are
  `generation.trace.jsonl` and `generation.allow.trace.jsonl`, from the
  conformance suite's `runtime.text-result` record.
- **A test race in 028's sink tests**, met while running this spec's
  verification. `shutdown_counts_what_it_could_not_flush` queued three trees
  and expected the exporter to hold exactly one, but the worker may batch two.
  It now queues the others once the first is in the exporter. No sink code
  changed for it.
- **Node.** No binding code changed: the engine's tee accepts
  `rustev.run/3` once the sink does. The new test in
  `generation.test.mjs` is 079 section 5 row 8's telemetry half.

**Screened output (2026-12-23, 3.2).** The record above says one span holds
a generate step's screened output, but a request that screens a generated
field names its own step, `screen-output:<step>:<field>`, which the
projection did not resolve: with the plan registered the whole decision was
lost as `projection_unknown`, and required telemetry failed its delivery;
without the plan each such request was a step of kind `unknown`. A request
now belongs to the step the record's generation entries say it screens, or,
where the record has no evidence, the step whose plan binding names it,
never a prefix alone. The sink also drew one span id too few for a generate
step that made no request, so its last id came from the system and not from
the host's id source. `tests/generation.rs` covers both, and the event bound
of 028 3.5.5 over a generate step's field events.

**2026-12-27, test only (no claim of this spec changes).** Rules no test
held are now tested. A field event of a per-item step names its item, and a
step skipped because its outcome condition did not match says so (3.2).

## Decisions at ratification

The owner ratified this spec on 2026-12-22 (A-98), accepting each
recommendation below as written. No release cycle is opened.

1. **Ratify, and the release.** Recommended: ratify as written; ship in
   the next minor release, which the owner names when opening its cycle.
   Decided: as recommended; the release is not named yet.
2. **Accept `rustev.run/3` while most later step kinds stay unknown.**
   Recommended: yes. 028 3.5.6 already defines the answer for a record
   variant the projection does not know (`projection_unknown`, counted,
   never guessed), and refusing every definition/2 plan for a telemetry
   host is a larger loss than counted telemetry loss. The alternative is
   a plan-aware refusal at `prepare`, which needs a core seam change.
3. **Per-field events, not only counts.** Recommended: export one
   `rustev.text.field` event per item and field (origin, reason, length),
   since `screen_blocked` and `invalid_output` per field are what an
   operator needs; counts alone hide which field failed. The alternative
   is counts only.
4. **No digests.** Recommended: never export `value_digest` or context
   digests (3.4.1). The alternative is exporting them through 028's keyed
   digest under `content-digest`.

## Amendments

1. **2026-12-22 (A-99): the field catalogue.** The ratified text said
   `rustev-contract` is unchanged while naming fields outside the closed
   catalogue. Decided by the owner: the catalogue gains this spec's names
   (3.8), and section 2 is corrected.
2. **2026-12-22 (A-99): two text origin names.** `rustev.text_origin` on
   the root and `rustev.generation.text_origin` per step (3.8), not one
   name on both.
3. **2026-12-22 (A-99): the root's value.** The ratified 3.2 said: the one
   value when all entries agree, else `partial`. A skipped step (`none`)
   beside a fully generated one was then `partial` on the root and
   `generated` in the text result. Decided by the owner: the contract's own
   rule over all fields (3.2).
