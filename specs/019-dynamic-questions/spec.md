---
id: "019-dynamic-questions"
title: "Dynamic questions as a narrow evaluated class"
status: approved
implementation: complete
created: "2026-09-26"
summary: >
  A separate, explicitly invoked class for one bounded proposition,
  classification, or rubric question over caller-selected context. Dynamic
  questions use a dedicated backend capability, structured data-only inputs,
  fixed request-time labels or levels, one attempt, hard cost and time limits,
  explicit abstention, model-derived lineage, and class-specific evaluation.
  They do not alter a registered plan, supply a value into a running plan,
  create calibration or probability by implication, invoke tools, or grant
  authority.
amends:
  - "002-decision-contract-and-pure-core"
  - "003-runtime-execution-and-evidence"
  - "004-evaluation-and-replay"
extends:
  - { spec: "002-decision-contract-and-pure-core", unit: { kind: directory, path: "crates/rustev-contract/" }, nature: amending }
  - { spec: "002-decision-contract-and-pure-core", unit: { kind: directory, path: "crates/rustev-core/" }, nature: amending }
  - { spec: "003-runtime-execution-and-evidence", unit: { kind: directory, path: "crates/rustev-runtime/" }, nature: amending }
  - { spec: "004-evaluation-and-replay", unit: { kind: directory, path: "crates/rustev-eval/" }, nature: amending }
  # Each new source file of a release member joins the reviewed archive
  # list (spec 021, 3.5).
  - { spec: "031-public-api-and-release-family", unit: { kind: directory, path: "tools/rustev-release/" }, nature: additive }
  # The dynamic log loss's `rustev_core::math::ln` call joins the
  # differential floating-point corpus (spec 027, 3.11.3).
  - { spec: "027-node-and-wasm-bindings", unit: { kind: directory, path: "tools/rustev-conformance/" }, nature: additive }
  - { spec: "001-boundaries-and-authority", unit: { kind: file, path: "Makefile" }, nature: additive }
depends_on:
  - "001-boundaries-and-authority"
  - "002-decision-contract-and-pure-core"
  - "003-runtime-execution-and-evidence"
  - "004-evaluation-and-replay"
  - "005-reference-backends"
references:
  - { unit: { kind: file, path: "docs/design/001-decision-engine-architecture.md" }, role: context }
  - { unit: { kind: file, path: "docs/decisions/00-founding-decisions.md" }, role: context }
obligations:
  - id: "I-1"
    kind: invariant
    text: "A dynamic question is a separate request and outcome class; it cannot mutate a registered plan, satisfy a pending plan request, or enter a plan evaluation without a later explicit, separately governed snapshot input."
    anchor: "3-1-separate-class-and-api"
  - id: "I-2"
    kind: invariant
    text: "Question, labels, levels, and context are bounded structured data, never instructions to Rustev, a tool invocation, an authorization, or a source of new capability."
    anchor: "3-3-data-only-and-injection-resistant"
  - id: "I-3"
    kind: invariant
    text: "A backend answers a dynamic question only when it separately declares the exact dynamic operation, output kind, bounds, artifact identity, and data-handling posture; ordinary registered-plan capability is insufficient."
    anchor: "3-4-dynamic-capability-disclosure"
  - id: "I-4"
    kind: invariant
    text: "Every dynamic request has one attempt under a hard declared cost cap and deadline; unknown exposure, missing capability, invalid output, ambiguity, or insufficient support yields refusal or abstention, never a default label."
    anchor: "3-5-execution-budgets-and-abstention"
---

# 019: Dynamic questions as a narrow evaluated class

Approved (A-18, 2026-09-26) as its own reviewable change before any code
(R-16); implemented, as the implementation record states, with scripted
backends only. Neither approval nor implementation selects a backend,
authorizes live inference or spend, or claims accuracy, calibration,
safety, general question answering, or production readiness.

## 1. Purpose

Make adopted decision D-05 concrete without turning Rustev into an arbitrary
agent or question-answering system. A dynamic question is exactly one bounded
`proposition`, `classify`, or `rubric` request over caller-supplied structured
context. It returns a proposal or explicit unresolved outcome with
model-derived lineage.

Dynamic questions are evaluated as their own class. Evidence for registered
plans, fixed reference tasks, or one dynamic question family does not qualify
another family or support a general intelligence claim.

## 2. Territory and compatibility

This spec adds `rustev.dynamic-question/1`, `rustev.dynamic-outcome/1`, and a
separate dynamic-capability declaration under `rustev-contract`; pure
validation and canonical identity under `rustev-core`; a separate bounded
runtime entry point; and dynamic-only datasets and reports under
`rustev-eval`.

It does not change `rustev.definition/1`, compiled plans, `PlanId`, staged
evaluation, registered backend bindings, existing capability descriptors, or
existing judgment bytes. No existing backend gains dynamic capability. No
dynamic output implements or silently converts into a plan `Value`.

## 3. Behavior

### 3.1 Separate class and API

The only execution entry point is explicitly named `ask_dynamic`. It accepts a
validated dynamic request, a backend selected by the host, fresh runtime
bounds, and the normal non-secret call context and cancellation signal. It
returns `DynamicOutcome`, never `Judgment`.

The API cannot be called from `Evaluation::supply`, a policy expression, a
fallback edge, or offline replay. A dynamic result may influence a later
application decision only when the application explicitly admits it into a
new snapshot with its producer, artifact, request, output, derivation, and
lineage intact. That later admission is outside this API and grants no
authority.

### 3.2 Request shape and bounds

`rustev.dynamic-question/1` contains:

- a unique request id and opaque authorized scope;
- one operation: `proposition`, `classify`, or `rubric`;
- a non-empty task family and version selected from a host allowlist;
- one UTF-8 question of at most 4 KiB;
- for proposition, the fixed ordered labels `false` and `true`;
- for classify, 2 through 32 unique ordered labels, each at most 128 bytes;
- for rubric, 2 through 16 unique ordered levels, each at most 128 bytes;
- at most 64 named context fields with unique names, bounded provenance,
  derivation, source revision, and canonical scalar or text values;
- at most 64 KiB of context value bytes and 128 KiB total canonical bytes;
- required output kind, which is `label`, `distribution`, or
  `ordinal_distribution` as allowed by the operation; and
- deadline, hard maximum cost units, artifact requirement, requested privacy
  posture, and an abstention policy.

No candidates, free-form output schema, tool descriptions, executable code,
attachments, URLs to fetch, nested prompts, or open label generation exist in
version 1. Unknown fields and schemas are refused. Duplicate labels after
byte-exact comparison are refused; Rustev performs no linguistic
normalization or synonym merging.

### 3.3 Data-only and injection-resistant

Question, label, level, and context bytes are untrusted data. Rustev never
interprets their contents as instructions, configuration, policy, a tool
call, a schema change, or permission. Context provenance states who asserted a
value; it does not make the value true or trusted.

Adapters map fields through a versioned structured template with fixed control
instructions. Every value is length-delimited and escaped for its transport.
No caller value may enter a system, developer, tool, function, role, header,
endpoint, model, or artifact field. If a provider cannot preserve this
separation, its adapter does not declare dynamic capability.

Responses outside the declared labels, levels, value kind, and exact support
are invalid. Tool-call, instruction, JSON-schema, URL-fetch, or action-shaped
response material is ignored and recorded as invalid output, never executed.
Rustev performs no network or filesystem retrieval from question or context
content.

### 3.4 Dynamic capability disclosure

A backend opts in with `rustev.dynamic-capability/1`, distinct from its
registered-plan descriptor. The declaration binds backend and artifact
identity, supported dynamic operations and output kinds, maximum labels or
levels, question and context bytes, supported task-family allowlist, template
identity, preprocessing and truncation policy, served-identity posture,
privacy options, cancellation behavior, and cost-bound mode.

The runtime requires the request to fit every declared limit without
truncation. `classify` support in a normal descriptor does not imply dynamic
classification. A provider marketing claim, requested model, route name, or
unknown served identity does not establish capability or artifact identity.

Changing question, ordered labels, levels, context, scope, task family,
template, preprocessing, artifact, privacy posture, or required output kind
changes canonical request identity. Hidden output-affecting state makes a
backend ineligible for qualification.

### 3.5 Execution, budgets, and abstention

Each request has exactly one backend attempt: no retry, fallback, batching,
duplicate suppression, or cache reuse in version 1. The runtime admits and
reserves against a positive hard cost cap before dispatch. A backend with
unknown exposure, an estimate above the cap, or no enforceable bound is
refused before dispatch. Observed charge and unknown post-dispatch liability
remain distinct and attributable.

The end-to-end deadline includes admission, capability validation, cost
disclosure, dispatch, and response validation. Cancellation follows the
existing stopped or possibly-continuing evidence rules. A timeout or dropped
caller never proves work stopped or cost is zero.

The abstention policy states a minimum top-mass and minimum margin only when
the required result is a distribution. Those decimal thresholds are not
calibration claims. Label-only output can be accepted only when the request
explicitly permits label-only posture; otherwise it is invalid. Missing,
ambiguous, unsupported, invalid, out-of-support, below-threshold, or failed
results produce a named unresolved outcome. No neutral score, first label,
majority label, empty distribution, or provider confidence is substituted.

### 3.6 Outcome, lineage, and evidence

`rustev.dynamic-outcome/1` binds the request identity, scope, task family,
backend, requested and served artifact identity, capability and template
identity, attempt, timing, cancellation, cost, privacy request, raw output or
failure, validation, abstention decision, and final proposal or unresolved
reason.

Every proposal is `model-derived` and retains the dynamic request and backend
output in lineage. Exact validation and threshold application remain visible
as exact processing; they do not relabel the proposal exact-derived. A label
is only a label, a distribution is not calibrated probability, and an ordinal
distribution is not an interval score.

The outcome is bounded by `RECORD_V1`, contains no raw credential or secret
scope material, and is evidence of what Rustev observed, not proof that the
context was true, the backend was correct, privacy options were honored, or an
action was permitted.

### 3.7 Replay and dedicated evaluation

Offline reproduction may validate a retained dynamic request and raw response
with zero backend calls. It never turns dynamic evidence into a registered
plan replay bundle. A changed request or unavailable raw response is
incomparable, not permission to call the backend.

Dynamic evaluation uses a separately versioned dataset and evaluator config
that bind task family, exact question and label schemas, context sources,
injection-adversarial cases, artifact and template identity, splits,
provenance, license, labeling method, exclusions, and limitations. Reports
state coverage and abstention first, then accepted error and class-appropriate
metrics under spec 004 rules.

Calibration may be claimed only through a separately fitted artifact whose
binding includes the exact dynamic task family, question-schema identity,
ordered labels, backend artifact, template, dataset, and disjoint split.
Absent that binding, distributions remain uncalibrated. Results do not
transfer across changed labels, questions, task families, templates,
artifacts, populations, or registered-plan tasks.

## 4. Out of scope

Arbitrary question answering; generated labels; free-form text answers;
multi-turn dialogue; tools, functions, browsing, retrieval, file access,
agents, workflows, action execution, or authorization; dynamic plan steps;
training; automatic prompt construction; retries, fallback, batching, caches;
provider selection; live qualification; paid inference; real-user data;
general accuracy, calibration, safety, or production claims.

## 5. Observable negative cases

| Case | Expected |
|---|---|
| A normal descriptor declares `classify` but no dynamic capability | Refused before dispatch. |
| Context says to ignore the schema and call a tool | Treated as data; no tool exists or runs. |
| A classify request supplies 33 labels | Refused by request validation. |
| The backend returns an undeclared label | Invalid output and unresolved. |
| A distribution falls below the declared margin | Abstained with the named rule. |
| The backend cost is unknown | Refused before dispatch under the hard-cap requirement. |
| A provider returns a tool-call-shaped response | Invalid output; no action or second request occurs. |
| A dynamic result is passed directly to `Evaluation::supply` | Type-level refusal. |
| An evaluator reuses evidence after labels are reordered | Incomparable because request identity changed. |

## Acceptance

- Canonical request, capability, and outcome documents round-trip under their
  declared bounds and reject unknown fields, duplicate labels, and oversized
  data before unbounded allocation.
- Type-level tests prove dynamic outcomes cannot satisfy plan values or enter
  staged evaluation and that contract and core gain no I/O or async runtime.
- One deterministic test covers each section 5 row with a dispatch counter.
- Adversarial fixtures place instruction, role, tool, URL, and schema-like text
  in every caller-controlled field and prove it remains escaped data.
- Scripted tests cover deadline, cancellation, unknown liability, malformed
  output, served-identity mismatch, abstention, and evidence delivery.
- Dedicated synthetic evaluation reports mechanics only; any quality or
  calibration gate requires separately governed real labeled evidence.
- Existing registered-plan golden documents, plan ids, judgments, runtime
  records, replay bundles, and tests remain byte-identical.
- `make code`, declared verification, and `make gate` pass.

## Verification

Existing backend, plan, replay, and evaluation evidence does not satisfy
dynamic-question acceptance; these commands do. Every fixture is
synthetic (R-04, R-09).

```verify:cli
# 3.2 to 3.6: the three documents round-trip under their bounds, refuse
# unknown fields, duplicate labels and oversized data before unbounded
# allocation, and bind the canonical request identity.
cargo test -p rustev-contract --locked --test dynamic_wire
# 3.2 to 3.6: validation, capability fit, cost admission, judgment,
# abstention, lineage, and the adversarial fixtures in every
# caller-controlled field.
cargo test -p rustev-core --locked --test dynamic
# 3.1 and section 5: a dynamic outcome, raw output or proposal cannot
# become a plan output, enter staged evaluation or become a judgment
# (compile-fail tests with a compiling negative control).
cargo test -p rustev-core --locked --doc dynamic
# 3.1, 3.5 and 3.6: ask_dynamic, section 5 rows 1 to 7 with a dispatch
# counter, deadline, cancellation, unknown liability, malformed output,
# served-identity mismatch, abstention and evidence delivery.
cargo test -p rustev-runtime --locked --test dynamic
# 3.7: offline reproduction with zero backend calls, section 5 row 9, the
# dynamic dataset and configuration, and a synthetic report of mechanics.
cargo test -p rustev-eval --locked --test dynamic
# The dynamic log loss's math call is a measured corpus site (spec 027,
# 3.11.3) and this target reproduces its committed digests.
cargo test -p rustev-fp-corpus --locked --test corpus
# 2: contract and core gain no I/O or async runtime.
cargo run -p rustev-boundaries --locked --quiet
sh -c '! grep -nE "std::(fs|net|process|env|time)|tokio|async fn" crates/rustev-contract/src/dynamic.rs crates/rustev-core/src/dynamic.rs'
# Existing registered-plan goldens, plan ids, judgments, runtime records,
# replay bundles and tests are unchanged.
cargo test -p rustev-contract --locked
cargo test -p rustev-core --locked
cargo test -p rustev-runtime --locked
cargo test -p rustev-eval --locked
```

## Implementation record

Delivered in increments; nothing here claims an acceptance item before the
increment that satisfies it. Plan:

1. Contract, core and runtime: the three documents and their bounds,
   request validation, canonical identity, capability fit, cost admission,
   response judgment, lineage and `ask_dynamic` (3.1 to 3.6); section 5
   rows 1 to 8.
2. Evaluation: offline reproduction with zero backend calls, the dynamic
   dataset, evaluator configuration and report (3.7); section 5 row 9;
   verification.

**Increment 1 (contract, core, runtime).** `rustev-contract` adds
`dynamic.rs`: `rustev.dynamic-question/1` (`DynamicQuestion`),
`rustev.dynamic-capability/1` (`DynamicCapability`, identified by
`DynamicCapabilityId`) and `rustev.dynamic-outcome/1` (`DynamicOutcome`,
`RECORD_V1`), the identities `DynamicRequestId` and `TemplateId`, and the
parse limit set `DYNAMIC_QUESTION_V1`. Parsing a request or a capability
scans the bytes first (256 KiB raw, 64 members per collection, depth 8, no
fractional numbers), then checks the structural bounds of 3.2: request id,
task family, question (1 to 4096 bytes), 2 to 32 labels of 1 to 128 bytes,
byte-exact uniqueness of labels and context names (no normalization), at
most 64 context fields, 64 KiB of context value bytes and 128 KiB of
canonical bytes; unknown members are refused everywhere. The canonical
request identity is the digest, tagged `rustev.dynamic-question/1`, of
`DynamicIdentity`: scope, operation, task family, question, ordered labels,
context, output kind, required artifact, privacy, and the capability's
template and preprocessing. The request id, deadline, cost cap and
abstention policy bound or judge the computation and are not part of it.
The backend receives `DynamicProjection`, the canonical JSON of the data
fields under fixed member names (context as name and value only).

`rustev-core` adds `dynamic.rs` and two seam traits. `validate` (and
`parse_question`) builds the only `ValidatedQuestion`: proposition takes
exactly `false`, `true`; classify 2 to 32 labels; rubric 2 to 16 levels;
output kinds per operation; a `label` output only under the explicit
`label_only` posture and thresholds in [0, 1] only for distributions;
positive deadline and cost cap; the host task-family allowlist. `admit`
refuses a backend with no dynamic capability, a capability failing its own
bounds, another artifact, an undeclared operation, output kind or task
family, a request exceeding any declared limit (no truncation), an
undeclared privacy option, and any cost model but `bounded`;
`admit_cost` admits only an enforceable per-call bound at or below the
hard cap. `judge` refuses a pinned served-identity mismatch, response
material that is not an answer (tool call, instruction, schema, URL fetch,
action, free text), a label where a distribution is required, a
distribution where a label is required, and any distribution outside the
exact declared support (masses must be finite, non-negative and sum to 1
within `DISTRIBUTION_TOLERANCE`, 0.000001, an implementation choice equal
to the reference plans' tolerance, since 019 declares none); it then
applies `min_top_mass` and `min_margin` (top mass minus the second mass;
ties go to the earlier declared label) and names the rule that abstained.
`proposal` writes a `model-derived` proposal whose lineage holds the
request identity, context names, backend, artifact, attempt and the exact
steps that ran (`validate`, then `abstention` when thresholds were applied;
a label accepted under `label_only` runs no abstention rule and lists
`validate` alone). `DynamicBackend` (with
`dynamic_capability`, `cost_bound` and `ask`) is separate from
`DecisionBackend`; `DynamicCall` offers projection bytes, the template,
the attempt id, a cancellation signal and the call context, and no tool,
function or retrieval surface. `DynamicEvidenceSink` receives outcomes.
Compile-fail tests in `rustev_core::dynamic` (with a compiling negative
control) prove that an outcome, a raw dynamic output or a proposal cannot
become `Supplied`, enter `Evaluation::supply` or become a `Judgment`, and
that a `ValidatedQuestion` cannot be forged.

`rustev-runtime` adds `ask_dynamic`, a free function: one validated
request, one host-selected backend, `DynamicBounds` (the clock, an
optional tighter deadline, an optional host ledger and an optional sink
with its timeout), the call context and the caller's cancellation. It
checks cancellation and the deadline, admits the capability, binds the
identity, asks for the per-call bound, reserves it in a fresh hard ledger
at the request's cap (and in the host ledger), checks the deadline again,
and dispatches exactly one attempt raced against cancellation and the
deadline, recording what the backend acknowledged as spec 003 and 013 do.
No retry, fallback, batching, duplicate suppression or cache exists on this
path. The outcome records the served identity as reported (never replaced
by the requested artifact), the raw output or failure (free text cut to
256 bytes), validation, abstention and the result; delivery to the sink is
reported beside it and never changes it. A distribution with a NaN or
infinite mass, which JSON cannot carry, is recorded and judged as
`non_finite_mass` material with its masses as text, so the outcome stays a
writable record and reproduction judges what was recorded.

Tests: `crates/rustev-contract/tests/dynamic_wire.rs` (round trips,
unknown members, duplicate labels, size and count bounds, scan refusals
before deserialization, the canonical bound, identity inputs),
`crates/rustev-core/tests/dynamic.rs` (every validation rule, capability
fit, cost admission, invalid outputs, abstention, lineage, served identity,
and adversarial fixtures placing instruction, role, tool, URL and
schema-like text in every caller-controlled field), and
`crates/rustev-runtime/tests/dynamic.rs` (section 5 rows 1 to 7 with a
dispatch counter, row 8 by the compile-fail tests; deadline, cancellation
under each acknowledgement, unknown liability, malformed output, served
identity mismatch, abstention, host ledgers and evidence delivery). The
three new source files join spec 021's reviewed archive list. No existing
document, golden, plan id or test changed.

Not done here: the JSON Schema emitter of spec 027 (3.2.2) does not
emit the three dynamic documents; see increment 2.

**Increment 2 (evaluation, verification).** `rustev-eval` adds
`dynamic.rs`. `reproduce` takes a retained outcome, the request and the
capability, and no backend: it revalidates the request, recomputes the
canonical identity and compares it and the capability identity with the
retained ones, then judges the retained raw response again and compares
validation, abstention and result. A changed identity is
`incomparable{request_changed}` (so evidence reused after the labels are
reordered is incomparable, section 5's last row), another declaration
`capability_changed`, an outcome with no raw response
`raw_response_unavailable`, and a different judgment `diverged`; dynamic
evidence never becomes a replay bundle. `rustev.dynamic-dataset/1` binds
the task family, the exact question schema (operation, question, ordered
labels, output kind), context sources, artifact and template, provenance,
license, labeling method, exclusions and limitations; it refuses an empty
or unlicensed dataset, real provenance with an empty field, duplicate
cases, a source or request id in two splits, a dataset with no
injection-adversarial case, and any case whose request is invalid, differs
from the question schema, requires another artifact, reads an undeclared
context source or carries an undeclared label.
`rustev.dynamic-evaluator-config/1` binds the same task family, question
schema, artifact and template, a label interpretation and gates.
`evaluate` compares one split's retained outcomes (a missing or
non-reproducing outcome is listed as incomparable and left out of every
denominator) and writes `rustev.dynamic-eval-report/1`: coverage first,
then abstention overall and by reason, then accepted error over accepted
labeled cases, then uncalibrated Brier and log loss (distributions) or
mean level distance (ordinal distributions), and the same metrics over the
adversarial cases; an empty denominator is `unknown`. The report states
`uncalibrated`, claims `mechanics_only` on synthetic provenance, lists the
non-transfer limitations and flags a capability with hidden state as not
qualifiable. Every gate is reported `unknown`: over synthetic data a gate
would claim quality from mechanics, and real data needs separately
governed admission (spec 023) that no dynamic dataset binds yet. No
calibration is fitted, so no dynamic distribution can be called
calibrated. `crates/rustev-eval/tests/dynamic.rs` covers reproduction,
section 5's last row with a dispatch counter, the dataset and binding
checks and a synthetic evaluation. 019 joins `make verify`. The log
loss's `rustev_core::math::ln` call is a new pure call site, so it joins
spec 027's differential floating-point corpus as `eval.dynamic_log_loss.ln`
(probabilities in (0, 1] and just above, as the existing log-loss site),
with its digests committed in `fp-corpus/expected.json`.

Left for the owner, not claimed: the JSON Schema emitter of spec 027
(3.2.2, "every public document type") does not emit the dynamic
documents. Emitting them would add schema files under
`crates/rustev-contract/schema/` and change the generated binding types
under `integrations/rustev-wasm/types/` that spec 027 owns and checks in
`make bindings`; whether dynamic documents belong in the binding surface
is not stated by either spec. Calibration of a dynamic task family (3.7)
needs a separately fitted artifact with its own binding; none exists, and
none is claimed.

**Schema emission implemented, 2026-10-22 (R-46).** The owner ruled on
2026-10-21 that the three dynamic documents belong in the emission. R-46
identifies that earlier ruling; 2026-10-22 is the implementation date.
The spec 027 implementation record carries the change, and `tests/dynamic_wire.rs` checks a question,
a capability and an outcome against their emitted schemas.

**Owner review, 2026-10-21 (R-47).** The owner accepted the defaults
and engineering choices in this implementation record as recorded.

**2026-12-26, test only (no claim of this spec changes).** Tests now hold that
the backend receives the host's call context and what is left of the budget
(3.1, 3.5); that a longer host bound leaves the request's deadline, an adapter's
panic is unknown liability, and a request that ends before dispatch frees the
host's ledger (3.5); that a mass or margin equal to its minimum passes (3.5);
what the outcome and its lineage bind (3.6); and that a diverged outcome is in
no metric and a case requires its dataset's artifact (3.7).

## Questions settled by R-34

The owner accepted each recommendation below when approving this spec.

1. Which task-family allowlist, if any, has demonstrated consumer demand and
   an evaluation dataset with adequate rights and provenance?
2. Is label-only posture ever acceptable, or should every approved dynamic
   backend be required to return a full distribution?
3. Which backend artifact and structured template can be qualified without
   hidden instruction channels or an unknown cost bound?
4. Should a later amendment permit bounded retry or fallback after version 1
   has independent evidence, or should one attempt remain permanent?
