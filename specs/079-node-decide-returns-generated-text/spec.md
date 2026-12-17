---
id: "079-node-decide-returns-generated-text"
title: "The Node binding's decide returns the text result (amends 027 and 063)"
status: approved
implementation: complete
created: "2026-12-16"
summary: >
  Ratified by the owner on 2026-12-16 (A-97) for release 0.9.0, for
  issue #640 gap 2: returns a decision's generated text
  through the Node binding. The runtime's `Decided` carries
  `text_result: Option<TextResult>` (spec 037 3.12.6), the verified
  `rustev.text-result/1` with every item's final field values and per-field
  origin (`generated`, `repaired`, `backstop{reason}`, `absent{reason}`,
  with `screen_blocked` among the reasons), but the Node `DecideResult`
  (027 3.3.3, 063 3.8) carries only the judgment, the run record, the
  delivery and an optional capture, and drops it. A Node host can compile a
  generate step (spec 073) and run it, and never sees the text. This spec
  adds `text` (the parsed document, or `null`) and `raw.text` (its record
  canonical bytes, or `null`) to `DecideResult`. A plan without generate
  steps returns `text: null`, and no other member changes. The generated
  TypeScript type `RustevTextResult1` already exists. The WebAssembly
  package has no `decide` and is unchanged.
amends:
  - "027-node-and-wasm-bindings"
  - "063-node-binding-parity"
extends:
  # The native `DecideResult` member, the wrapper in `index.js`, `index.d.ts`
  # and the Node tests (3.1 to 3.4).
  - { spec: "027-node-and-wasm-bindings", unit: { kind: directory, path: "integrations/rustev-node/" }, nature: amending }
  # A native conformance case for 3.2.
  - { spec: "027-node-and-wasm-bindings", unit: { kind: directory, path: "tools/rustev-conformance/" }, nature: additive }
  # Adds 079 to `make verify` and a CI acceptance group at completion.
  - { spec: "001-boundaries-and-authority", unit: { kind: file, path: "Makefile" }, nature: additive }
  - { spec: "001-boundaries-and-authority", unit: { kind: directory, path: "scripts/acceptance/" }, nature: additive }
depends_on:
  - "021-packaging-and-first-release"
  - "027-node-and-wasm-bindings"
  - "037-generation-steps"
  - "063-node-binding-parity"
  - "073-compile-extraction-documents-from-hosts"
references:
  - { unit: { kind: file, path: "docs/decisions/00-founding-decisions.md" }, role: context }
obligations:
  - id: "I-1"
    kind: invariant
    text: "`raw.text` from the Node binding's `decide` is byte-identical to the record canonical bytes of the `text_result` that `rustev_runtime` returns for the same plan, request, backends and clock, and `text` is those bytes parsed."
    anchor: "3-2-mapping"
  - id: "I-2"
    kind: invariant
    text: "For a plan without generate steps, and for a cancelled decision, `text` and `raw.text` are `null`, and every other member of the result keeps its bytes and value."
    anchor: "3-3-absence"
  - id: "R-1"
    kind: requirement
    text: "The text result reaches the host only after the runtime's final verification (037 3.9.3) and only in the decide result: never in the sink's evidence, telemetry, gauges, an error's `detail` or a capture bundle beyond what 063 3.8 already captures."
    anchor: "3-4-where-the-text-goes"
---

# 079: The Node binding's decide returns the text result (amends 027 and 063)

Approved: ratified by the owner on 2026-12-16 (A-97) for release 0.9.0,
accepting every recommendation the draft wrote; implemented in one
increment (see the implementation record).
The approved texts
of 027 and 063 are not edited; this spec records what it adds to them.

## 1. Purpose

Spec 037 returns generated text beside the judgment, never in it: the
runtime's `Decided` holds `text_result`, a `rustev.text-result/1` with, per
generate step and item, each declared field's final value and its origin.
The Node binding's `decide` converts `Decided` into `DecideResult`
(`integrations/rustev-node/src/lib.rs`, `decided`) and copies the judgment,
the run record and the delivery, but not `text_result`. Since spec 073 a
Node host can compile a generate step with its prompt template, and its
host backends can answer the generate requests, so the binding runs the
whole stage and then discards its result. Issue #640 needs that text in the
host: a host that screens its copy (spec 078) must serve the final text and
see which fields fell back and why.

## 2. Territory

The `extends` edges, added at ratification:

- `integrations/rustev-node/` (027, amending): the native `DecideResult`
  member, the JavaScript wrapper in `index.js`, the hand-written
  declaration in `index.d.ts`, and tests.
- `tools/rustev-conformance/` (027, additive): a native case for 3.2.
- `Makefile` and `scripts/acceptance/` (001, additive): at completion, 079
  joins `make verify` and CI's acceptance group beside 027.

Unchanged: `rustev-runtime`, `rustev-core` and `rustev-contract`, every
document and JSON Schema, and the generated `types/` (the type
`RustevTextResult1` is already generated); the WebAssembly package (3.5);
the service's response (spec 042); `liveRun` (spec 067).

### 2.1 Binding principles

- **Proposals, never grants.** Generated text is presentation beside a
  proposal (037 2.1); returning it authorizes nothing.
- **Derivation classes and lineage.** Each field keeps the origin and
  lineage 037 3.10 gives it; the binding adds, drops or reorders nothing.
- **Unresolved, never a default.** A field without a value is listed with
  its `absent{reason}` origin, never as an empty string; a plan without
  generate steps has `text: null`, never an empty document.
- **No silent conversion.** `text` is the canonical bytes parsed as JSON;
  values are not coerced.

## 3. Behavior

### 3.1 The members

```ts
// DecideResult gains:
/** The decision's `rustev.text-result/1`, parsed; null when the plan has
 * no generate step or the decision was cancelled (spec 079). */
text: import('./types/rustev-documents').RustevTextResult1.RustevTextResult1 | null;
// DecideResult.raw gains:
text: Uint8Array | null;   // the text result's record canonical bytes
```

### 3.2 Mapping

1. When the runtime returns `text_result: Some(t)`, the native layer sets
   `raw.text` to `t.record_canonical()` and the wrapper sets `text` to those
   bytes parsed as JSON, as it does for the judgment and run record (027
   3.3.3).
2. The host reads per item and field the final value and the origin:
   `text.steps[*].items[*].generated[<field>]` holds `value` (absent when
   the origin is `absent`) and `origin`. The binding does not flatten or
   rename these; the document is the contract.
3. A decision served from spec 044's decision cache returns the text result
   the runtime returns for it, with each slot's `source` as 037 3.14 and
   044 3.6.6 state.

### 3.3 Absence

`text` and `raw.text` are `null` exactly when the runtime returns no text
result: a plan without generate steps, or a cancelled decision. 037
3.12.6 states both: the text result member is omitted for plans without
generate steps, and a cancelled decision returns no judgment and no text
result. A plan with generate steps whose steps were all skipped still
returns the document, with each step `skipped{reason}`.

### 3.4 Where the text goes

1. The native layer serializes the text result inside the same call that
   converts the judgment, after the runtime's final verification (037
   3.9.3, 3.12.7). No host code runs between the runtime's verification
   and the serialization, so the binding's conversion is the verified bytes
   and needs no second verification of its own.
2. The text reaches only the decide result. The evidence sink, telemetry,
   gauges, error `detail` and `SinkFailure` gain nothing; a capture bundle
   holds what 063 3.8.2 already captures (the generation outputs), no more.
3. `GenerationFailed` stays an error (037 increment 5, part 1) and carries
   no text.

### 3.5 WebAssembly

The WebAssembly package exposes `check`, `compile`, `show`, `replay`,
`eval` and the other commands, and no `decide`; issue #640's mention of a
WebAssembly `DecideResult` has no counterpart. It is unchanged.

### 3.6 Compatibility and release

1. Plans without generate steps return the same members with the same
   values; the two new members are `null`.
2. The npm package gains two members on a result type, an additive change
   for TypeScript consumers. `rustev-node` is not published to crates.io.
   Spec 021 3.2 assigns a consumer-contract addition to the minor version
   before 1.0, so the target is 0.9.0, with spec 078, as the owner
   decided (A-97).

## 4. Out of scope

Streaming of generated fields to a Node host (037 3.13); the text result in
the decision service's response (spec 042) or in `liveRun` (spec 067);
`engine.replay` reporting a text result; a flattened per-field convenience
view; any change to the text result document.

## 5. Observable negative cases

| Case | Expected |
|---|---|
| A plan without generate steps | `text: null`, `raw.text: null`; every other member unchanged. |
| A cancelled decision | `completion: 'cancelled'`, `text: null`. |
| A generate step whose `when` does not match | `text` present, the step `skipped{outcome_not_matched}`. |
| A field whose backend output was invalid, with a backstop | `origin` `backstop{invalid_output}` with the backstop's value. |
| A field blocked by an output screener (spec 078 or a host screener) | `origin` `backstop{screen_blocked}`. |
| An optional field with no backstop that failed | Listed with origin `absent{reason}` and no value. |
| `raw.text` compared with the Rust runtime's bytes for the same inputs | Byte-identical. |
| The sink's received record and telemetry | No generated text. |
| `GenerationFailed` | Thrown as today; no `text`. |

## Increments

One pull request of well under 1,000 changed lines: the native member, the
wrapper, `index.d.ts`, Node tests for every row of section 5 with scripted
host backends (a generate step and a host screener), the conformance case,
and closure (079 joins `make verify` and CI's acceptance group).

## Acceptance

- `raw.text` equals the Rust runtime's record canonical bytes for the same
  plan, request, scripted backends and manual clock, and `text` parses
  them (I-1).
- Every row of section 5 has a Node test (I-2, R-1).
- Every existing Node test and conformance case passes unchanged;
  `gen-types --check` passes with no regenerated file.
- `make code`, `make bindings`, declared verification and `make gate` pass.

## Verification

Declared for `spec-spine verify 079-node-decide-returns-generated-text`;
079 is in `make verify` and in CI's `runtime-evidence` acceptance group
beside 027 and 063. The Node test
`integrations/rustev-node/test/generation.test.mjs` and the native
conformance runner run in `make bindings` (CI's `bindings` job); the
native conversion's test runs with the `rustev-node` crate tests in
`make code`.

```verify:cli
# 3.2 and I-1: the Rust runner's text result bytes for
# `runtime.text-result`; every other runtime case keeps its bytes (I-2).
cargo test -p rustev-conformance --locked --test runtime --test manifest
```

## Implementation record

- **The single increment.** `integrations/rustev-node`: the native
  `DecideResult` gains `text`, the text result's record canonical bytes,
  serialized in `decided` in the call that converts the judgment, and
  absent for a plan without generate steps, a cancelled decision and a
  captured sink failure (3.2.1, 3.4.1). `index.js` returns `text` (those
  bytes parsed) and `raw.text` (the bytes, or `null`); `index.d.ts`
  declares both with the generated `RustevTextResult1`, and no generated
  type changed (3.1). `test/generation.test.mjs` runs the conformance
  suite's generation plan, recompiled from its definition with the prompt
  template, against scripted host backends: a decision with text, and
  section 5's rows 1 to 8 (row 5 through a host output screener on the
  same backend). Row 9 (`GenerationFailed`) is a unit test of `decided`
  in `src/lib.rs`: the runtime raises it only for an invariant failure of
  the generation stage, which no host seam can cause and no loadable plan
  carries (a plan is recompiled when loaded), so `decide` cannot reach it
  from Node. Row 8 checks the sink's record, the judgment and the gauges;
  a Node engine with telemetry refuses to prepare a plan whose records are
  `rustev.run/3` (`sink_version_unsupported`, the OpenTelemetry sink
  accepts only `rustev.run/1`), so no generation decision reaches
  telemetry today. `tools/rustev-conformance`: a runtime case may set
  `text`, and both runners then write `<decision>.text.json`; the new case
  `runtime.text-result` (surfaces `rust-api` and `native`) runs the
  capture suite's generation fixtures with `headline` and `why` generated
  and `tags` absent, and the native runner compares `raw.text` with the
  Rust bytes (3.2, I-1). No existing case, fixture or expected output
  changed. Closure: 079 joins `make verify` and `runtime-evidence`.

## Decisions at ratification

The owner ratified this spec on 2026-12-16 (A-97), accepting each
recommendation below as written, and opened the 0.9.0 cycle.

1. **Ratify, and choose the release.** Recommended: ratify as written and
   ship in 0.9.0 with spec 078. Decided: 0.9.0.
2. **The document, not a flattened view.** Recommended: return the
   contract's `rustev.text-result/1` as is, as the judgment and evidence
   are returned. A flattened `{field: {text, origin}}` map loses step,
   item, lineage, notices and counts, and would be a second shape to keep
   in step.
