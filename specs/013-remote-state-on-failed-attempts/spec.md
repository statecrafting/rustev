---
id: "013-remote-state-on-failed-attempts"
title: "Remote state on attempts that end without a stop (amends 003)"
status: approved
implementation: complete
created: "2026-09-24"
summary: >
  A separately reviewable amendment of approved spec 003 (R-16), chosen by
  the owner in R-28 for the gap spec 009 5.1 records: the runtime derives
  `possibly_continuing` only from cancellation, so an attempt whose request
  left the process and whose connection then failed is recorded as
  `finished` although remote work and charges may continue. This adds one
  field to the attempt report through which an adapter states that remote
  work may continue, and one derivation rule in the runtime. The
  `rustev.run/1` schema and every existing record's bytes are unchanged.
  Approved (A-07) and implemented.
amends:
  - "003-runtime-execution-and-evidence"
extends:
  # The attempt report of the backend seam gains one field (spec 003, 3.2.6).
  - { spec: "002-decision-contract-and-pure-core", unit: { kind: directory, path: "crates/rustev-core/" }, nature: amending }
  # The runtime's remote-state derivation (spec 003, 3.7.3).
  - { spec: "003-runtime-execution-and-evidence", unit: { kind: directory, path: "crates/rustev-runtime/" }, nature: amending }
  # The rules backend and the eval test fixtures fill the new field with the
  # value that keeps their behavior; no behavior of theirs changes.
  - { spec: "005-reference-backends", unit: { kind: directory, path: "backends/rustev-backend-rules/" }, nature: additive }
  - { spec: "004-evaluation-and-replay", unit: { kind: directory, path: "crates/rustev-eval/" }, nature: additive }
  # Adds 013 to `make verify`.
  - { spec: "001-boundaries-and-authority", unit: { kind: file, path: "Makefile" }, nature: additive }
depends_on:
  - "003-runtime-execution-and-evidence"
  - "009-remote-adapter-protocol"
references:
  - { unit: { kind: file, path: "docs/decisions/00-founding-decisions.md" }, role: context }
obligations:
  - id: "I-1"
    kind: invariant
    text: "An attempt whose adapter reports that remote work may continue is recorded `possibly_continuing` and its charge is settled as unknown liability, never as finished or refunded."
    anchor: "3-2-runtime-derivation"
  - id: "I-2"
    kind: invariant
    text: "Every existing backend reports `finished`, so every run record it produces is byte-identical to the one produced before this amendment."
    anchor: "3-3-compatibility"
---

# 013: Remote state on attempts that end without a stop (amends 003)

Approved (A-07, 2026-09-24) and implemented; see the implementation
record. An amendment, reviewed and
approved on its own before any code, as R-16 requires for a substantive
change to approved behavior. The owner
chose it over accepting the limitation (R-28, item 4). Spec 003's approved
text is not edited; this spec records the change.

## 1. Purpose

Spec 003 3.7.3 promises that dropping a future is never recorded as
stopping remote work. It does not cover a remote adapter that returns a
failure of its own accord after its request left the process and before any
answer came back (spec 009, `transport_interrupted`). The runtime records
such an attempt as `finished`. Its charge is already honest, because the
adapter reports `unknown` and the reservation stays liability, but the
remote-state field claims more than anyone knows. This amendment lets the
adapter say so.

## 2. Territory

When approved and delivered: `AttemptReport` in `crates/rustev-core/src/seams.rs`,
the remote-state derivation in `crates/rustev-runtime/`, and the mechanical
updates to every place that constructs an `AttemptReport` (the rules
backend and the runtime and eval test fixtures).

## 3. Behavior

### 3.1 The attempt report

`AttemptReport` gains `remote: RemoteEnd`, where `RemoteEnd` is `Finished`
(the remote work, if any, is over as far as the adapter can establish) or
`PossiblyContinuing` (request bytes left the process and nothing establishes
that the remote side stopped). An in-process backend reports `Finished`,
with one exception: a cancelled run that it handed to a worker thread and
whose end it did not observe is `PossiblyContinuing`, as spec 011 3.12.2
requires of the embedding backend. A remote adapter reports
`PossiblyContinuing` exactly when spec 009 3.6 prescribes charge `unknown`
because the request was sent and no complete answer arrived.

### 3.2 Runtime derivation

For a report returned of the adapter's own accord (spec 003, 3.3.4):

1. `remote: Finished` is recorded as today: `finished`, with the reported
   charge.
2. `remote: PossiblyContinuing` is recorded `possibly_continuing`, and the
   charge is settled as `unknown` whatever the report says, so the
   reservation stays liability (spec 003, 3.5.4) until the host reconciles
   it (spec 003, 3.5.5).

The cancellation path (a report obtained after the runtime raised the
signal) is unchanged: `CancelAck` decides as spec 003 3.7.3 says, and the
new field is ignored there, because an unconfirmed acknowledgement already
records `possibly_continuing`.

### 3.3 Compatibility

- `rustev.run/1` is unchanged: `possibly_continuing` is an existing value.
  Only the rule that selects it changes, for reports that carry the new
  value. Spec 004 5.8's promise of unchanged wire schemas holds.
- Every existing backend and fixture sets `Finished`, so its records are
  byte-identical, and every existing runtime, eval and rules-backend test
  passes unchanged apart from constructing the field.
- The failure class is unchanged: the attempt still ends `transient` (or as
  the adapter classed it), and retries and fallback still follow the
  execution policy (spec 003, 3.6). A retry after a possibly-continuing
  attempt is a new attempt id, as before; this amendment does not make the
  runtime wait for, or deduplicate against, the earlier one.

## 4. Out of scope

Any other run-record member, a `rustev.run/2` (deferred by R-28), and any
change to cancellation acknowledgements.

## 5. Observable negative cases

| Case | Expected |
|---|---|
| A scripted adapter returns `transient` with `remote: PossiblyContinuing` and charge `observed{5}` | Recorded `possibly_continuing`, charge settled `unknown`, reservation kept as liability. |
| The rules backend runs both reference plans | Run records byte-identical to those before the amendment. |
| A report with `remote: PossiblyContinuing` arrives after the runtime raised the signal | Derived from `CancelAck` exactly as before. |

## Acceptance

- Runtime tests cover each row of section 5 with scripted backends.
- The existing runtime, eval, rules-backend and CLI suites pass, and a
  recorded golden run record for each reference plan is byte-identical.

## Implementation record

- `RemoteEnd` and `AttemptReport::remote` in `crates/rustev-core/src/seams.rs`.
- `crates/rustev-runtime/src/driver.rs`: a report returned of the adapter's
  own accord with `PossiblyContinuing`, while the attempt's signal is not
  raised, is recorded `possibly_continuing` with charge `unknown`. A report
  that raced a raised signal keeps the approved derivation (`Finished`, the
  reported charge); an adapter-cancelled report is derived from `CancelAck`.
- Every existing constructor (rules backend, runtime and eval scripted
  backends) sets `Finished`. The scripted runtime backend gained
  `with_remote` for the tests.
- Section 5, one test per row: `crates/rustev-runtime/tests/remote_state.rs`
  (liability kept and reconcilable; `Finished` unchanged; the cancellation
  path decides by acknowledgement). Byte identity: the existing CLI goldens
  for both reference plans (`crates/rustev-cli/tests/`) and every existing
  runtime, eval and rules-backend test pass unchanged apart from
  constructing the field.

**2026-12-26, test only (no claim of this spec changes).** Tests now hold that
a batch whose adapter says the work may continue keeps every member's
reservation as liability (3.2.2), that a report obtained after the signal was
raised is derived from its acknowledgement for a deadline and a cancellation,
alone and batched (3.2, section 5), and that every report of the rules and
screen backends is `Finished` (3.1).

**2026-12-26, code (no requirement of this spec changes).** A report that
answers a raised signal with its own result keeps that result, and its
acknowledgement decides the remote state (3.2): `Unconfirmed` with
`PossiblyContinuing` is recorded `possibly_continuing`, with the charge kept as
liability, alone, batched and for a dynamic question (spec 019). Any other
acknowledgement is `Finished` with the reported charge. This replaces the
sentence above on a report that raced a raised signal. Tests:
`crates/rustev-runtime/tests/optimization.rs` and
`crates/rustev-runtime/tests/dynamic.rs`.

**2026-12-26, amended in place (A-107).** 3.1 names the exception spec 011
makes for a run on a worker thread. The text changes; no behavior does.

## Verification

```verify:cli
cargo test -p rustev-core --locked
cargo test -p rustev-runtime --locked
cargo test -p rustev-backend-rules --locked
cargo test -p rustev-eval --locked
cargo test -p rustev-cli --locked
```
