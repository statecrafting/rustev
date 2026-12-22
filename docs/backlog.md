# Rustev backlog

This file is the canonical inventory of unfinished Rustev product work. It
contains only tasks. Completed implementation and historical evidence stay in
their owning specs, decision records, reports, and retained evidence stores.

The current roadmap is tracking issue
[#76](https://github.com/statecrafting/rustev/issues/76). Its child issues
(#56 to #75) supersede or carry several items below. An item that is done,
now owned by an approved spec, or carried by a #76 child keeps its entry
with a State line that points there; the owning spec and the issue are
authoritative. Reconciled on 2026-10-16 (RUSTEV-004).

## Immediate sequence

### RUSTEV-001: Decide spec 011

- Type: feature contract and owner decision.
- State: done. Spec `011` is approved (A-28, under R-36), with the #69
  selections in its section 3.3 and implementation pending; carried by
  [#69](https://github.com/statecrafting/rustev/issues/69). The
  ratification-readiness draft named below was not landed; its points are
  covered by the approved text.
- Input: clean signed draft commit
  `303446c7cdf8a4b40124920ffe112705a27ad26f` on
  `spec/011-semantic-backend-readiness`.
- Task: review section 7 of `011-semantic-backend`, revise it if needed, then
  personally ratify it or continue its deferral.
- Decisions: checkpoint, redistribution posture, `ort` and ONNX Runtime
  versions and linking, supported platforms, benchmark hosts and thresholds,
  artifact delivery, feasibility ordering, and linear-head provenance.
- Done when: the exact draft is either approved in the repository's governed
  record or explicitly returned for revision or deferral.
- Boundary: an agent may prepare evidence but may not ratify the spec.

### RUSTEV-002: Produce the local-backend feasibility record

- Type: feature feasibility and supply-chain qualification.
- State: owned by spec `011` section 3.2 (the `rustev.embed-feasibility/1`
  record), approved (A-28); carried by
  [#69](https://github.com/statecrafting/rustev/issues/69). The owner
  authorized acquiring the pinned checkpoint and an ONNX Runtime library
  and running local CPU inference on synthetic texts for it (R-43; spec
  `011`, Decision 18).
- Task: evaluate the selected immutable checkpoint, tokenizer,
  preprocessing, ONNX export and operators, pinned `ort` and ONNX Runtime,
  platform and linking matrix, packaging, offline acquisition, licenses,
  redistribution, memory, latency, numerical tolerance, and pass-or-refuse
  thresholds.
- Candidate to evaluate if retained by the owner:
  `sentence-transformers/all-MiniLM-L6-v2` at repository revision
  `1110a243fdf4706b3f48f1d95db1a4f5529b4d41` (moved by R-43 from
  `f5610b47471b118dafc55f4c387822dbfc8413ae`; same weights and tokenizer,
  plus a shipped `onnx/model.onnx`), with selected bytes bound by SHA-256.
- Proposed initial posture: host-provisioned immutable artifacts, no
  redistributed checkpoint or runtime, verified absolute runtime path, Linux
  x86_64 CPU and macOS arm64 CPU qualified independently, and no first-run
  download.
- Proposed limits to measure, not assume: artifact at most 150 MiB, cold setup
  at most 2,000 ms, peak RSS at most 512 MiB, one-worker warm maximum-token p95
  at most 100 ms and p99 at most 200 ms, finite outputs, absolute logit
  difference at most 0.00001, relative difference at most 0.0001, and no label
  or judgment change outside a 0.001 threshold margin.
- Done when: an immutable local record gives a supported pass or explicit
  refusal for every selected platform without adding an inference dependency
  to the repository.
- Boundary: no fabricated measurements, network-at-runtime claim, provider
  call, paid inference, or real-user data.

### RUSTEV-003: Implement the first local semantic backend

- Type: feature.
- State: owned by spec `011`, approved (A-28), with implementation
  pending and its inference dependencies gated on RUSTEV-002; carried by
  [#69](https://github.com/statecrafting/rustev/issues/69).
- Task: add `backends/rustev-backend-embed-linear` as an ordinary
  `DecisionBackend` using frozen embeddings and an externally produced,
  identified task-specific linear head.
- Required behavior: canonical `rustev.embed-linear/1` artifact identity;
  declared `classify`, `proposition`, and `rubric` capabilities returning
  logits; no native `rank`; verified offline artifacts; bounded tokenization,
  projection, workers, queue, memory, and local quota units; honest deadline
  and cancellation behavior; typed refusal for missing or mismatched artifacts;
  `model-derived` lineage; tolerance-based repeatability; capture, replay, and
  evaluation compatibility; backend interchangeability with Jev without a Jev
  compatibility claim.
- Acceptance: compile-time boundaries, no implicit network, artifact identity
  and mismatch tests, resource refusal, capability matching, cancellation,
  numerical tolerance, evidence identity, replay/evaluation, backend swap, and
  partial-adoption builds all pass under the approved spec.
- Done when: the approved spec is implementation-complete with its declared
  verification and review evidence. Release and production qualification are
  separate tasks.

### RUSTEV-004: Reconcile stale public documentation

- Type: fix.
- State: done by the change that reconciled `README.md`, the design document
  and this file with the governed specs and #76 (2026-10-16), recorded in
  spec `001`'s decision history.
- Task: update `README.md` and
  `docs/design/001-decision-engine-architecture.md` to reflect the implemented
  generalized engine, completed specs 007 and 009 and 012 through 016,
  adapter-scoped batching versus deferred general batching, the delivered
  remote adapter choice, current packages, and the true status of specs and
  increments.
- Preserve: the design remains proposed where it is not normative, and no
  deferred work is relabeled as delivered.
- Done when: every lifecycle and capability statement agrees with governed
  specs and current source, with an owning documentation/spec unit and passing
  repository gates.

## Optimization and runtime work

### RUSTEV-005: Qualify adapter-scoped batching

- Type: enhancement and external qualification.
- State: implemented but disabled by default (R-28); evidence required
  before use. Carried by
  [#75](https://github.com/statecrafting/rustev/issues/75) (F1, item 5) under
  spec `017`.
- Task: qualify specs 009 and 012 shared-state same-decision batching for the
  intended adapter, including batch bounds, member attribution, partial-member
  liability, cancellation, deadlines, cost settlement, and failure behavior.
- Done when: retained adapter evidence supports an explicit deployment posture
  and enabling the feature does not broaden plan capabilities or erase unknown
  charge.
- Boundary: the closed unbatched stage-3 qualification must not be rerun or
  relabeled as batched evidence.

### RUSTEV-006: Specify general runtime optimization

- Type: enhancement contract.
- State: done. Spec `017` (general runtime batching, duplicate suppression,
  and caches) is approved (A-16, R-34); the decision-result cache that #75
  proposes is a further amendment of `017`.
- Task: draft one separately reviewable spec covering runtime-planned batching,
  cross-request duplicate suppression, reusable inference caches, and
  persistent caches. Treat adapter-scoped batching as an existing special case.
- Required contract: equivalence, tenant and principal isolation, artifact and
  input identity, invalidation, expiry, erasure races, byte budgets, admission,
  cancellation, deadlines, cost attribution, evidence, and failure semantics.
- Done when: the owner has reviewed and ratified a contract with executable
  negative cases and no implementation bundled into the approval change.

### RUSTEV-007: Implement general runtime optimization

- Type: enhancement.
- State: in progress under spec `017`. Increment 1 (runtime-planned
  batching, bounded memory cache and invalidation) is implemented; increment
  2 (concurrent duplicate suppression, persistent caches) and the benchmarks
  are carried by [#75](https://github.com/statecrafting/rustev/issues/75).
- Task: implement only the ratified batching, duplicate-suppression, and cache
  contract, preserving bounded admission, deterministic core semantics,
  request isolation, explicit unresolved outcomes, and honest evidence.
- Done when: the owning spec is implementation-complete and benchmarked for
  cold and warm p50, p95, and p99 behavior under declared resource limits.

### RUSTEV-008: Add live re-execution

- Type: feature.
- State: owned by spec `026` (live re-execution), approved (A-17), with
  implementation pending; superseded by
  [#74](https://github.com/statecrafting/rustev/issues/74) (E3), which
  implements `026` and extends it to dataset scale.
- Task: specify and implement fresh re-execution separately from spec 004's
  offline historical reproduction. Define authorization inputs, new
  observations, backend dispatch, cost, retention, divergence, cancellation,
  and evidence without rewriting historical records.
- Done when: live work is unmistakable from offline replay and cannot silently
  contact a provider or widen authority.

### RUSTEV-009: Add dynamic questions as a narrow class

- Type: feature.
- State: owned by spec `019` (dynamic questions as a narrow evaluated
  class), approved (A-18), with implementation pending. #76 lists it as a
  basis for future multi-turn work, not as a child issue.
- Task: define dynamic questions as a separately evaluated class with narrower
  claims, bounded labels and context, capability disclosure, abstention,
  injection-resistant data handling, cost limits, and dedicated evaluation.
- Done when: dynamic questions cannot silently broaden registered-plan
  capability or manufacture calibration, probability, or authority.

## Backend, evidence, and quality work

### RUSTEV-010: Qualify a production remote transport and served identity

- Type: fix and production qualification.
- State: owned by spec `022` (amends `012`), approved (A-21), with
  implementation pending; superseded by
  [#68](https://github.com/statecrafting/rustev/issues/68) (C3). Live
  stages still need external evidence within R-29's testing cap.
- Task: qualify TypeSafe's direct API with a pinned version, or prove and record
  equivalent Gateway pinning. Bind request and response shapes, transport,
  endpoint, served model identity, privacy posture, retries, timeouts, TLS,
  connection behavior, and cost reconciliation.
- Done when: production runs no longer report an unobservable mutable served
  model and the transport passes a separately approved spec 012 amendment.
- Boundary: current Gateway evidence with `served: unknown` is development
  evidence only.

### RUSTEV-011: Produce real labeled quality and calibration evidence

- Type: quality enhancement and external qualification.
- State: owned by spec `023`, approved (A-22, R-36, R-37), with
  implementation pending; still dependent on external evidence, since no
  dataset is admitted yet. Scheduled in wave 4 of #76.
- Task: identify an appropriately licensed public dataset or independently
  human-labeled dataset, record provenance, labeling method, splits and
  limitations, bind the dataset and evaluator configuration, then measure
  quality, calibration, abstention, and regression against exact and rules
  baselines.
- Done when: claims are scoped to the evaluated population and task, held-out
  evidence is retained, and synthetic fixtures are not presented as
  independent semantic-quality evidence.

### RUSTEV-012: Add a second local semantic backend

- Type: feature.
- State: intentionally deferred; reserved by draft spec `024` (deferred,
  not offered as work). #76 lists it as later, not as a child issue.
- Task: add a second local backend only after the first backend and evaluation
  path expose a concrete comparative need. Declare actual capabilities,
  artifact identity, resource use, numerical behavior, and swap evidence.
- Done when: comparable reports show the backend swap changes no authority
  path and requires no core contract change unless separately approved.

### RUSTEV-013: Admit wire-witness exchanges as replay-corpus input

- Type: integration enhancement.
- State: retired on 2026-12-22 (A-100) with draft spec `025`; a named
  consumer reopens it, in a new spec. #76 lists it as later, not as a child
  issue.
- Depends on: wire-witness exchange normalization and Rustev semantic backend
  availability.
- Task: define how redacted, attempt-bound wire-witness exchange records map to
  Rustev remote-exchange and replay inputs while preserving requested versus
  served identity, explicit unknowns, retention, privacy, cost provenance, and
  host-owned authorization.
- Done when: a versioned adapter or importer validates the record shape and
  produces bounded replay input without treating captured coding-agent traffic
  as a Rustev decision or granting authority.

## Packages, integrations, and distribution

### RUSTEV-014: Deliver the lodging reference package

- Type: feature.
- State: done. Spec `008` is approved (A-14) and implementation-complete;
  `packages/rustev-pkg-lodging` exists. Real-quality evidence for the
  package remains spec `023`'s concern (RUSTEV-011).
- Task: implement `rustev-pkg-lodging` with bounded candidate fan-out,
  deterministic eligibility, trusted-context handling, semantic budgets,
  explicit abstention, plan identities, synthetic mechanics fixtures, and
  separately governed real-quality evidence.
- Done when: the second domain package builds without core changes and passes
  partial-adoption, replay, evaluation, and backend-swap acceptance.

### RUSTEV-015: Deliver optional ecosystem integrations and hosting

- Type: feature.
- State: owned by spec `010`, approved (A-15), with implementation pending.
  The owner approved the three binding records and confirmed their
  written text (R-44, A-45). The
  `rustev-rahi` and `rustev-aicortex` records pass and both crates are
  implemented; the `rustev-aicortex` record passes since spec `021` 3.4's
  source rule covers the release closure (R-49). The
  `rustev-serve` record refuses until spec `042`'s contract documents exist
  and its Sigstore crate is assessed.
  The service part is carried by
  [#57](https://github.com/statecrafting/rustev/issues/57) (A2).
- Task: specify and implement only evidenced needs for `rustev-aicortex`,
  `rustev-rahi`, and `rustev-serve` under `integrations/`.
- Required boundaries: Aicortex supplies attributed context and receives only
  proposals; Rahi may host storage and evidence sinks but does not own domain
  judgment; the HTTP service grants no authority; standalone library builds
  remain valid without any integration crate.
- Done when: each integration is independently optional, versioned, bounded,
  qualified, and removable without changing core decisions.

### RUSTEV-016: Refine the remote protocol and transport

- Type: enhancement.
- State: owned by spec `020` (remote protocol and evidence refinements),
  approved (A-19), with implementation pending. #76 children A2, C1 and F1
  depend on it.
- Task: evaluate and separately specify `rustev.run/2` structured remote
  evidence, runtime-planned batch dispatch, per-phase timeouts, connection
  reuse, and a principal option for host-operated remote endpoints.
- Done when: each adopted refinement has a compatibility and migration story,
  explicit identity effects, failure semantics, and negative acceptance tests.

### RUSTEV-017: Define packaging and publish the first release

- Type: release feature.
- State: owned by spec `021`, approved (A-20), with candidate
  implementation pending; approval authorizes no publication, tag or
  release. Its extension to the facade crate, new integrations, npm packages
  and the service image is carried by
  [#58](https://github.com/statecrafting/rustev/issues/58) (A3, OD-6).
- Task: define crate boundaries and publishability, version policy, registry
  contents, feature policy, dependency and license audit, reproducible package
  checks, signed tag and release artifacts, release notes, and registry-only
  consumer qualification.
- Done when: the governed release spec is approved and complete, published
  crates resolve without path or Git overrides, the signed release identity is
  verified, and a fresh consumer proves the public surface.
- Boundary: current `0.1.0`, `publish = false` manifests and immutable Git
  consumption are not a release.

## Deferred research and non-default directions

### RUSTEV-018: Evaluate an optional action facade

- Type: research and optional feature.
- State: intentionally deferred pending evidence of need.
- Task: evaluate `rustev-act` only as a generic facade over application-owned
  authorization. Rustev must never construct, infer, or widen permission.
- Done when: a demonstrated consumer need justifies a separate contract and
  the facade can be removed without weakening the authority boundary.

### RUSTEV-019: Evaluate custom training or distillation

- Type: research.
- State: intentionally deferred.
- Task: define data rights, provenance, privacy, reproducibility, evaluation,
  compute budgets, artifact identity, supply chain, and model-update policy
  before any training or distillation work.
- Done when: the owner authorizes a bounded research spec and its evidence can
  support only the claims actually measured.

### RUSTEV-020: Evaluate distributed execution and replicated storage

- Type: research.
- State: intentionally deferred.
- Task: establish a concrete scale or durability need, then specify failure
  domains, consistency, replay, idempotency, admission, cancellation, budget
  accounting, evidence durability, recovery, and authority boundaries.
- Done when: measured need justifies complexity beyond the current host-owned
  evidence-sink and local-runtime seams.

### RUSTEV-021: Evaluate extension mechanisms without dynamic plugin loading

- Type: research.
- State: not schedulable under D-06 without an explicit amendment. Related:
  OD-5 of #76 would clarify D-06 so that seams implemented in a host language
  through a Node binding, or across a remote protocol, count as explicit
  composition rather than dynamic plugin loading. OD-5 is not yet recorded
  in the decisions record and does not resolve this item.
- Task: if static Rust traits and versioned remote adapters prove insufficient,
  produce evidence and compare sandboxed extensions against current explicit
  composition. Do not introduce dynamic plugin loading or a marketplace by
  default.
- Done when: an owner-approved amendment defines isolation, provenance,
  signing, capability limits, resource limits, compatibility, and revocation.

### RUSTEV-022: Evaluate a Jev-compatible HTTP surface

- Type: research.
- State: not schedulable under R-05 and R-26 without an explicit amendment.
- Task: require a demonstrated interoperability need and assess whether a
  compatibility surface can exist without impersonating Jev, obscuring served
  identity, or weakening Rustev's typed contracts.
- Done when: the owner either rejects the direction or approves a bounded
  compatibility contract with conformance evidence and trademark-safe naming.
