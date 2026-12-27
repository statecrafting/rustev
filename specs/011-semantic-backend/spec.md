---
id: "011-semantic-backend"
title: "Local semantic backend: frozen embeddings and a linear head"
status: approved
implementation: complete
created: "2026-09-23"
summary: >
  The first local model backend, `backends/rustev-backend-embed-linear/`:
  an ordinary `DecisionBackend` that embeds projected text with a frozen,
  host-provisioned sentence encoder run by ONNX Runtime through `ort`, and
  answers `classify`, `proposition` and `rubric` with logits from an
  externally produced, identified task-specific linear head. One canonical
  `rustev.embed-linear/1` manifest binds checkpoint, graph, tokenizer,
  preprocessing, truncation, pooling, precision, runtime, heads, labels,
  cost and tolerance into the artifact identity. Implementation is gated by
  a staged feasibility record (`rustev.embed-feasibility/1`) that passes or
  refuses each selection of #69 against measured limits before any
  inference dependency lands. No network, no download, no training, no
  provider; repeatability is a declared tolerance, not bitwise. Optional
  `local-embed` features in the Node binding, the service and the facade,
  and an opt-in in-process embedding cache. Amends spec 001 only by adding
  a local inference runtime family and one placement rule to the boundary
  check. Ratified (A-28) under R-36, which amends R-17 for this spec;
  R-43 authorizes the feasibility stages and pins the revision that ships
  an ONNX graph; implemented and complete (2026-11-06).
amends:
  - "001-boundaries-and-authority"
establishes:
  - { kind: directory, path: "backends/rustev-backend-embed-linear/" }
extends:
  # The crate as a workspace member and its pinned dependencies (2).
  - { spec: "001-boundaries-and-authority", unit: { kind: file, path: "Cargo.toml" }, nature: additive }
  - { spec: "001-boundaries-and-authority", unit: { kind: file, path: "Cargo.lock" }, nature: additive }
  # Adds 011 to `make verify` once implemented.
  - { spec: "001-boundaries-and-authority", unit: { kind: file, path: "Makefile" }, nature: additive }
  # 011's place in the acceptance partition (the cli-repeat group).
  - { spec: "001-boundaries-and-authority", unit: { kind: directory, path: "scripts/acceptance/" }, nature: additive }
  # The local inference runtime family and placement rule (3.18).
  - { spec: "001-boundaries-and-authority", unit: { kind: directory, path: "tools/rustev-boundaries/" }, nature: additive }
  # The crate is excluded from the release set until spec 031 admits it (3.17.4).
  - { spec: "031-public-api-and-release-family", unit: { kind: directory, path: "tools/rustev-release/" }, nature: additive }
  # The Node binding's optional `local-embed` feature (3.17.1) and the shared
  # suite's local-embed cases and runner (3.17.5), increment 6.
  - { spec: "027-node-and-wasm-bindings", unit: { kind: directory, path: "integrations/rustev-node/" }, nature: additive }
  - { spec: "027-node-and-wasm-bindings", unit: { kind: directory, path: "tools/rustev-conformance/" }, nature: additive }
  # The service's optional `local-embed` feature and its transports joining
  # the local-embed case (3.17.3, 3.17.5).
  - { spec: "010-integrations", unit: { kind: directory, path: "integrations/rustev-serve/" }, nature: additive }
depends_on:
  - "001-boundaries-and-authority"
  - "002-decision-contract-and-pure-core"
  - "003-runtime-execution-and-evidence"
  - "004-evaluation-and-replay"
  - "005-reference-backends"
  - "007-support-routing-package"
  - "010-integrations"
  - "017-general-runtime-optimization"
  - "023-real-data-quality-qualification"
  - "027-node-and-wasm-bindings"
references:
  - { unit: { kind: file, path: "docs/design/001-decision-engine-architecture.md" }, role: context }
  - { unit: { kind: file, path: "docs/decisions/00-founding-decisions.md" }, role: context }
  - { unit: { kind: file, path: "docs/backlog.md" }, role: context }
obligations:
  - id: "I-1"
    kind: invariant
    text: "The backend never grants authority: it supplies logits or a classified failure only, every supplied value is model-derived, and no output, embedding, cache entry or setup result is authorization or an input fact."
    anchor: "3-1-position-authority-and-provenance"
  - id: "I-2"
    kind: invariant
    text: "Every behavior-affecting input (checkpoint, graph, tokenizer, preprocessing, truncation, pooling, precision, runtime version and settings, operators, heads, labels, text templates, limits, cost and tolerance) is in the `rustev.embed-linear/1` manifest, whose digest is the artifact identity; a mutable name, alias or path is never an identity."
    anchor: "3-5-identity"
  - id: "I-3"
    kind: invariant
    text: "The crate performs no network access and no download at build, setup or inference; it reads only host-supplied absolute paths, verifies every byte it uses against the manifest before use, and refuses a missing, oversized or mismatched artifact with a typed code."
    anchor: "3-7-setup-and-refusals"
  - id: "I-4"
    kind: invariant
    text: "The descriptor declares exactly the operations and options of the bundled heads, output `logits` only and determinism `tolerance`; no `rank`, no label outside a head's trained options, no distribution or calibration claim."
    anchor: "3-10-capabilities-and-the-descriptor"
  - id: "I-5"
    kind: invariant
    text: "Cancellation is acknowledged `stopped` only when the backend has established that the run ended; otherwise `unconfirmed`, and the worker slot stays occupied until the run ends."
    anchor: "3-12-deadlines-and-cancellation"
  - id: "I-6"
    kind: invariant
    text: "Repeatability is declared as a tolerance measured under recorded conditions; no bitwise or cross-platform claim is made beyond what the feasibility record measured."
    anchor: "3-13-numerical-repeatability"
  - id: "R-1"
    kind: requirement
    text: "No inference dependency enters the workspace until the feasibility record passes stages 1 to 3 for at least one platform; a platform is supported only when all four stages pass for it and the Node binding builds with `local-embed` on its native matrix target, and a refusal is recorded, never hidden."
    anchor: "3-2-the-feasibility-gate"
  - id: "R-2"
    kind: requirement
    text: "An embedding cache hit supplies exactly the bits a miss computed in the same process for the same artifact, principal handle and token sequence, never crosses a principal handle, and is refused on a platform without measured in-process bitwise repeatability."
    anchor: "3-14-embedding-cache"
  - id: "R-3"
    kind: requirement
    text: "Builds of the Node binding, the service and the facade without `local-embed` contain no crate of the local inference runtime family, and the boundary check refuses that family outside the backend crate except through an optional dependency on it."
    anchor: "3-18-boundary-check-extension"
---

# 011: Local semantic backend: frozen embeddings and a linear head

Ratified by the owner (A-28, under the 2026-10-16 delivery work order and
R-36) as its own reviewable change before any code (R-16); implementation
is complete (2026-11-06). It implements #76 child C4 (#69) and backlog items RUSTEV-001
to RUSTEV-003. R-36 (OD-1 of #76) amends R-17 for this spec: R-17's
prohibition of an `ort` dependency and of semantic inference is lifted for
spec 011 only, within this contract and its feasibility gate (3.2). R-01's
direction stands and is made concrete here; R-13's split from spec 005 and
R-25's condition (the spec 006 workflow is usable; spec 006 is complete)
are both satisfied. R-43 (2026-10-17) authorizes acquisition and local
inference for the feasibility record (Decision 18) and moves the pinned
revision of #69's checkpoint to one that ships an ONNX graph (Decision 2).
A-73 (2026-11-01) moves the Node binding's `local-embed` build from stage 3
to platform qualification and limits `unqualified_platform` to `onnx`
bundles (Decision 19).
Approval makes no quality, calibration, usefulness, release or
publication claim.

## 1. Purpose

Hosts need a no-network, low-latency, fixed-cost backend for high-volume
closed-set questions (classification, proposition checks, rubric levels),
and backend-swap comparisons (spec 004, #76 E2) need a model backend that
does not depend on a provider. This spec adds one: a frozen sentence
encoder plus a task-specific linear head per question, run in process,
that:

1. discloses exactly what it returns (logits over a head's trained
   options), what it costs (local quota units) and how repeatable it is
   (a measured tolerance);
2. binds every behavior-affecting input into one artifact identity, so a
   plan names exactly the model, preprocessing and head it was compiled
   against;
3. uses only host-provisioned, digest-verified local artifacts and a
   host-provisioned ONNX Runtime library, with no download at any time;
4. is admitted only after a staged feasibility record passes the measured
   limits #69 sets, platform by platform; and
5. is interchangeable with the rules backend (spec 005) and remote
   backends (specs 009, 012, 030) under the existing contracts, with no
   change to any authority path.

## 2. Territory

Nothing is claimed until the implementing change. Then this spec claims:

- `backends/rustev-backend-embed-linear/` (new crate
  `rustev-backend-embed-linear`): the manifest and head parsers, bundle
  and runtime verification, platform table, tokenization and text
  assembly, the encoder (ONNX and synthetic, 3.19), pooling and head
  arithmetic, the worker pool, the embedding cache, the `DecisionBackend`
  implementation, `check_plan`, the feasibility measurement harness
  (`examples/feasibility.rs`, 3.2), the committed feasibility records under
  `qualification/`, synthetic test bundles, and its tests.
- `Cargo.toml` and `Cargo.lock` (spec 001, additive): the crate as a
  member and its exact-pinned dependencies `ort` (no default features;
  `load-dynamic`, `std` and nothing that downloads or links) and
  `tokenizers` (no default features; no `http`), at the versions the
  feasibility record names.
- `Makefile` (spec 001, additive): `011` joins `VERIFIED_SPECS` with the
  implementation.
- `tools/rustev-boundaries/` (spec 001, additive): 3.18.
- `integrations/rustev-node/` (spec 027), `integrations/rustev-serve/`
  (spec 010) and the facade `integrations/rustev/` (spec 031): the
  optional `local-embed` features of 3.17, additive. Those directories are
  only planned today, so this spec declares no `extends` edge for them;
  the change that adds a feature, made in or after the change that writes
  the crate, declares the additive edge then. Spec 031 already lists the
  facade feature and depends on this spec.

**Amendment of spec 001.** Spec 001 3.5 says adding a forbidden family is a
change to that spec. This spec adds a local inference runtime family and
one placement rule for it (3.18). No rule is relaxed and 001's approved
text is not edited.

**What does not change.** `rustev-contract`, `rustev-core`,
`rustev-runtime`, `rustev-eval` and `rustev-cli` gain nothing: spec 002's
descriptor (`determinism: tolerance` already exists), spec 003's backend
seam and spec 005's pattern of a derived descriptor suffice. No plan
construct, document consumed by the core or operator is added.

### 2.1 Binding principles of #76

- **Proposals, never grants.** 3.1: logits or classified failures only; no
  authorization or `Permitted` type; setup success is not a grant.
- **Derivation classes and lineage.** Every supplied value is
  `model-derived` (spec 001 3.3.1); dependents are `mixed-derived` as the
  core already computes; lineage is the plan's binding (backend id,
  `ArtifactId`, `DescriptorId`) and the step's projected inputs (3.15).
- **Unresolved, never a default; no silent kind conversion.** A missing,
  null or mistyped field, an over-long input under `refuse`, a non-finite
  output or a runtime error is a failure the runtime supplies as an
  unresolved reason; logits are never turned into labels, distributions or
  calibrated probabilities by the backend (3.8, 3.9).
- **Pure core; no async runtime in contract and core.** Neither is
  touched; the backend crate itself uses std threads, no async executor
  (3.11), and 3.18 keeps the inference runtime out of their graphs.
- **New dependency classes only under `integrations/`.** The listed
  classes (HTTP, cloud SDK, Node-API, `wasm-bindgen`, telemetry
  exporters) are not used by this crate. The new local inference runtime
  class is placed by 3.18 and `make boundaries` is extended for it.
- **No dynamic plugin loading (D-06).** The ONNX Runtime library is one
  fixed native dependency of this one backend, named by digest in the
  manifest, loaded from an explicit absolute path; no discovery, search
  path, custom operator library or execution-provider plugin exists
  (3.6, Decision 6).
- **No identity, authority or knowledge store.** Bundles, runtime
  libraries and their provisioning are the host's; Rustev reads what it is
  given and keeps only bounded in-memory state.
- **Plan identities.** Plans that do not bind this backend are untouched;
  every existing plan and definition golden keeps its bytes and `PlanId`
  (3.20).

## 3. Behavior

### 3.1 Position, authority and provenance

1. `EmbedLinearBackend` is an ordinary in-process backend under spec 003's
   seam, constructed explicitly by the host. Nothing it computes
   (embedding, cache state, timing, setup verdict) is authorization,
   becomes an input fact, alters a threshold or policy parameter (R-14),
   or changes retries, fallback or budgets.
2. Each attempt yields exactly one of `RawOutput::Logits` or a classified
   failure (3.7.3), with a charge and a cancellation acknowledgement.
3. A value it supplies is evidence that this artifact produced it from
   those inputs, never independent evidence about the claim the inputs
   describe (spec 001 3.3.3), exactly as spec 005 3.14 states for rules.

### 3.2 The feasibility gate

1. **Record.** `rustev.embed-feasibility/1` is a committed JSON document
   under the crate's `qualification/` directory, identified by its
   contract digest (spec 002 3.3.2), with `deny_unknown_fields`. Members:
   `schema`, `candidate` (3.3 selections, with checkpoint revision and the
   SHA-256 of every selected file), `stages` (four, below), `platforms`
   (per platform key of 3.6: hardware, OS and C library version, CPU,
   cores, memory, each stage's verdict), `measurements`, `verdict`
   (`pass` or `refuse` per platform with reasons), `date` and
   `operator_note`. A Markdown rendering may accompany it; the JSON is
   authoritative.
2. **Stages, in order** (#69's feasibility order). A refusal stops later
   stages for that candidate or platform and is recorded with its cause.
   1. *Checkpoint and license:* the pinned revision exists; selected files
      and their SHA-256 are recorded; the license (model card metadata and
      the base model's) permits host-side use without redistribution by
      Rustev; the training data description is recorded.
   2. *ONNX graph and operators:* the pinned revision ships the graph
      `onnx/model.onnx` (Fact 1), which is used as shipped and bound by
      its SHA-256; nothing is exported or converted. The record holds the
      graph's SHA-256 (equal to the one recorded in stage 1), its inputs
      and output signature, the operator set by domain and opset, and
      reference token ids and pooled embeddings for the fixture texts
      (3.2.4) from the reference implementation (the same revision's
      `pytorch_model.bin` through Sentence Transformers). The graph's
      pooled embeddings must agree with the reference within the 3.3
      bounds, or the stage refuses. A graph that ONNX Runtime's CPU
      execution provider at the pinned version cannot load, or whose
      operators need a custom library, refuses. A refusal is recovered
      only through an amendment of this spec.
   3. *Linking per platform:* the exact `ort` and ONNX Runtime versions;
      the crate's resolved dependency graph (normal and build) with the
      chosen features, which passes `make boundaries` and contains no HTTP
      family, `hf-hub` or download feature; the runtime library's SHA-256
      per platform; dynamic loading from an absolute path works and the
      library reports the pinned version. The Node binding's build with
      `local-embed` is not part of this stage: it needs the backend that
      the inference dependencies make possible, so it counts toward
      qualifying a platform (3.2.3, 3.6.3) instead.
   4. *Performance and numerics:* the limits of 3.3 measured per platform
      with the protocol of 3.13.
3. **Gate.** No change that adds the inference dependencies merges
   before stages 1 to 3 pass for at least one platform. A platform is
   listed as qualified (3.6.3) only when all four stages pass for it and
   the Node binding (spec 027 3.13) builds with `local-embed` on that
   platform's native matrix target (3.17). A failed
   runtime selects another runtime through an amendment of this spec
   without reopening R-01 (R-01: "subject to a later bounded check").
   Thresholds are never relaxed after measurement; a threshold change is a
   spec amendment.
4. **Fixture texts.** Synthetic only (R-04): the support-routing synthetic
   dataset's texts, a generated set covering empty-after-trim refusal,
   Unicode (accents, CJK, emoji), punctuation runs and exactly
   `max_tokens` and `max_tokens + 1` tokens. No real-user data.
5. **What this spec authorizes.** Under R-43, producing the record may
   download the pinned public checkpoint files and an ONNX Runtime
   library and run local CPU inference on the synthetic fixture texts of
   3.2.4 (Decision 18). Nothing in this spec authorizes a provider call or
   spend, real-user data, or publication or redistribution of any
   downloaded byte, and no checkpoint, graph, tokenizer, head or runtime
   byte is committed to the repository except the synthetic test bundles
   of 3.19.

### 3.3 Selections

These are #69's decisions, with the revision moved by R-43 (Decision 2),
each subject to the measured pass or refusal of 3.2.

| Question | Selection |
|---|---|
| Checkpoint | `sentence-transformers/all-MiniLM-L6-v2` at revision `1110a243fdf4706b3f48f1d95db1a4f5529b4d41` (R-43; #69 named `f5610b47471b118dafc55f4c387822dbfc8413ae`, whose weights, configuration and tokenizer are byte-identical, Fact 1); selected files bound by SHA-256 |
| Graph | the revision's `onnx/model.onnx` (f32), used as shipped and bound by SHA-256; the revision's optimized (`model_O1` to `model_O4`), quantized and OpenVINO files are not selected |
| Redistribution | none: the host provisions immutable artifacts verified by digest; no first-run download; Rustev publishes no checkpoint, graph, tokenizer, head or runtime |
| Runtime | `ort` with ONNX Runtime, exact versions pinned in the record; dynamic loading from a verified absolute path |
| Platforms | `linux-x86_64-gnu`, `linux-aarch64-gnu`, `macos-aarch64`, CPU only, each qualified independently |
| Artifact size | bundle (graph, tokenizer, heads, manifest) at most 150 MiB |
| Cold setup | at most 2 000 ms from `open` to ready, runtime library already on disk |
| Peak RSS | at most 512 MiB for setup plus 1 000 warm requests with one worker |
| Warm latency | one worker, `max_tokens` inputs, 1 000 requests after 50 warm-up: p95 at most 100 ms, p99 at most 200 ms |
| Numerics | per logit, `abs(a - b) <= 0.00001` or `abs(a - b) <= 0.0001 * max(abs(a), abs(b))`; every output finite |
| Decisions | no label, ordering or judgment change except where the deciding quantity lies within 0.001 of a threshold or tie |
| Linear head | produced outside Rustev, identified by digest, with its training-data description recorded; Rustev never trains |
| Order | checkpoint and license, graph and operators, linking per platform, then performance |

### 3.4 The bundle and manifest

1. **Bundle.** A host-provisioned directory holding `manifest.json`
   (`rustev.embed-linear/1`) and the files it names. Every file is named by
   a relative path without `..`, symbolic links are refused, and each
   file's byte length and SHA-256 are declared. The bundle is at most
   150 MiB.
2. **Manifest members**, all required, parsed with the contract's bounded
   parser and `deny_unknown_fields`; numbers that are not counts are
   canonical decimal strings:

| Member | Content |
|---|---|
| `schema` | `rustev.embed-linear/1` |
| `backend_id` | 1 to 64 bytes of `[a-z0-9._-]` |
| `checkpoint` | `{repository, revision (40 hex), files: [{name, sha256}], license, base_model}`; provenance, `synthetic` for test bundles |
| `encoder` | `{kind: onnx or synthetic, graph: {file, bytes, sha256, source}, inputs: [names], output, hidden_size, precision: f32}`; `source` is the graph's path in the checkpoint revision (`onnx/model.onnx`), or `synthetic` |
| `tokenizer` | `{file, bytes, sha256, implementation: "tokenizers@<exact version>", max_tokens, truncation: refuse or truncate_end}` |
| `pooling` | `{mode: mean_masked, normalize: l2 or none}` |
| `runtime` | `{onnxruntime: <exact version>, ort: <exact version>, execution_provider: cpu, graph_optimization: disabled, basic, extended or all, intra_op_threads, inter_op_threads, libraries: [{platform, sha256}]}` |
| `heads` | 1 to 32 `{operation, task, question, options, text, weights: {file, bytes, sha256}, interpretation, provenance}` (3.9) |
| `limits` | `{max_projection_bytes, max_text_bytes}` |
| `cost` | `{units_per_call, units_per_token}` |
| `tolerance` | `{abs_logit, rel_logit, decision_margin, feasibility_record}`: the 3.3 bounds and the digest of the record that measured them, or `none` for a synthetic bundle |

3. Construction refuses an incomplete or inconsistent manifest (for
   example a head whose options are not unique, a proposition whose
   options are not exactly `["false", "true"]`, `intra_op_threads` of 0,
   `max_tokens` above the graph's position limit, or, for `kind: onnx`, a
   graph whose `source` is not among `checkpoint.files` with the same
   SHA-256) and sends nothing to the runtime.

### 3.5 Identity

1. The artifact identity is the contract digest (spec 002 3.3.2) of the
   manifest's canonical bytes under `rustev.embed-linear/1`. Since the
   manifest names every file by SHA-256, the identity transitively covers
   checkpoint provenance, graph and its source, tokenizer, preprocessing,
   truncation, pooling, precision, runtime version and settings, the
   accepted runtime library per platform, operators (through the graph),
   head weights and biases, ordered labels, text templates,
   interpretations, limits, cost and tolerance.
2. Repository names, revisions without digests, model aliases, file paths
   and the runtime path are never identity. The runtime path, worker
   count, queue bound and embedding cache configuration are configuration
   (3.7.1): they do not affect a supplied output (3.11, 3.14).
3. The descriptor is derived from the manifest alone (3.10), so a changed
   byte in any bundle file changes the `ArtifactId`, the `DescriptorId` and
   the `PlanId` of every plan compiled against it, and invalidates any
   calibration bound to the old artifact (spec 002 category 10). The
   runtime's `prepare` refuses a descriptor mismatch (spec 003 3.6.5).
4. The evaluation semantics (text assembly, tokenizer use, pooling, head
   arithmetic, conversion) are fixed by the schema version; changing them
   is `rustev.embed-linear/2`. The crate version is not identity; the
   tokenizer implementation version is, because it can change token ids.
5. Platforms share one identity: a plan compiled against a manifest is the
   same plan on every qualified platform. The cross-platform difference is
   bounded by the declared tolerance (3.13), not hidden.

### 3.6 Runtime loading and platforms

1. **Explicit path.** The host passes an absolute path to the ONNX Runtime
   shared library. The backend refuses a relative path, never consults
   `ORT_DYLIB_PATH`, `LD_LIBRARY_PATH`, `DYLD_*` or any search path, reads
   the file, verifies its SHA-256 against the manifest entry for the
   current platform, then loads it through `ort`'s dynamic loading and
   checks the version the library reports.
2. **One runtime per process.** ONNX Runtime is process-global. A second
   backend in the same process whose verified library digest differs is
   refused `runtime_conflict`; an equal digest reuses the loaded runtime.
3. **Platforms.** A platform key is the target's architecture, OS and C
   library: `linux-x86_64-gnu`, `linux-aarch64-gnu`, `macos-aarch64`. The
   crate compiles a table of the platforms qualified under 3.2.3 by the
   committed feasibility record. Constructing a backend whose bundle has
   `encoder.kind: onnx` on any other target, including musl, Windows and
   `darwin-x64`, is refused `unqualified_platform`; a synthetic bundle
   (3.19) needs no runtime and constructs on any target. The crate still
   compiles everywhere (3.17).
4. **Session.** CPU execution provider only, the manifest's graph
   optimization level and thread counts, no profiling, no custom operator
   library, no execution-provider plugin, no external initializer file. The
   graph is loaded from verified in-memory bytes, so the file is not reread
   after verification.
5. **Limitation stated.** Digest verification protects against a wrong or
   corrupted library, not against a party that can write to the path
   between verification and load; the host keeps the directory immutable
   and owned (Decision 7).

### 3.7 Setup and refusals

1. **Open.** `EmbedLinearBackend::open(EmbedConfig)` with
   `{bundle_dir, runtime_path, expected_artifact, workers (1 to 16),
   max_queued (0 to 1 024), embedding_cache}`. It reads the manifest,
   verifies every file's length and digest, checks that the computed
   `ArtifactId` equals `expected_artifact`, verifies the platform and the
   runtime, creates the session, checks the graph's input and output
   names, element types and hidden size against the manifest, parses the
   heads and starts the workers. Setup is the backend's only file I/O. It
   performs no network access and spawns no process.
2. **Setup refusals** (`EmbedSetupError`, each naming the item):

| Code | When |
|---|---|
| `bundle_missing` | the directory, manifest or a named file is absent or a symbolic link |
| `bundle_too_large` | the bundle or a file exceeds its declared or fixed limit |
| `manifest_invalid` | parse, limit or consistency failure (3.4.3) |
| `digest_mismatch` | a file's length or SHA-256 differs from the manifest |
| `artifact_mismatch` | the computed `ArtifactId` differs from `expected_artifact` |
| `unqualified_platform` | an `onnx` bundle on a target not in the qualified table |
| `runtime_missing` | the path is relative, absent or unreadable |
| `runtime_digest_mismatch` | the library's SHA-256 is not the manifest's entry for this platform |
| `runtime_version_mismatch` | the loaded library reports another version |
| `runtime_conflict` | another library digest is already loaded in the process |
| `graph_rejected` | the session cannot be created (including unsupported operators) |
| `graph_signature_mismatch` | inputs, output, element type or hidden size differ from the manifest |
| `head_invalid` | wrong weights length, non-finite weight or bias |
| `cache_not_equivalent` | an embedding cache is configured on a platform without measured in-process bitwise repeatability (3.14) |
| `feature_disabled` | a binding built without `local-embed` (3.17) |

3. **Request failures** (`AdapterFailure` class, detail
   `embed:<code>:<item>` within 256 bytes; the runtime supplies them as
   `backend_unavailable`, spec 003 3.6.4):

| Code | Class | When |
|---|---|---|
| `projection_too_large` | permanent | projection over `max_projection_bytes` |
| `task_not_found` | permanent | no head with the projection's operation, task, question and options |
| `field_missing`, `field_type` | permanent | a declared text field absent, null or not a string |
| `text_empty`, `text_too_long` | permanent | assembled text empty after trimming, or over `max_text_bytes` |
| `too_many_tokens` | permanent | over `max_tokens` with `truncation: refuse` |
| `queue_full` | overloaded | no worker and `max_queued` reached |
| `runtime_error` | permanent | the session run failed |
| `non_finite` | permanent | a non-finite embedding or logit |
| `cancelled` | (cancellation) | 3.12 |

### 3.8 Text, tokenization and truncation

1. **Text template.** Each head's `text` is `{fields: [{label, ref}],
   separator}` with 1 to 8 fields; `ref` is `input:<name>` or
   `bind:<name>` with an optional `/<member>`, read from the projection's
   `values` exactly as spec 005 3.4 reads fields. Every field must be a
   string; nothing is coerced. The text is the fields in order, each as
   `label` + `": "` + value when `label` is nonempty, joined by
   `separator`. No other normalization is applied before the tokenizer.
2. **Task matching.** The head is the one whose operation, task, question
   and options (in order) equal the projection's, as spec 005 3.5 matches.
3. **Tokenizer.** The bundle's `tokenizer.json` is loaded from verified
   bytes with the pinned `tokenizers` crate (no `http` feature, never
   `from_pretrained`), encoding one sequence with special tokens. The
   feasibility record's stage 2 fixes reference token ids for the fixture
   texts; the implementation must reproduce them exactly.
4. **Truncation.** `refuse` fails a sequence over `max_tokens`;
   `truncate_end` keeps the first `max_tokens` tokens including special
   tokens. Either is declared in the manifest and therefore in the
   identity; neither is silent. The selected checkpoint's sentence
   configuration uses 256 (Fact 2); a manifest above the graph's position
   limit (512) is refused.

### 3.9 Encoder, pooling and the linear head

1. **Encoder.** One session run per request with `input_ids`,
   `attention_mask` and, when the graph declares it, `token_type_ids` of
   zeros; the declared output is the last hidden state, f32.
2. **Pooling.** `mean_masked`: the mean of token vectors weighted by the
   attention mask, summed in token order in f32; then, with `normalize:
   l2`, division by the L2 norm (a zero norm is `non_finite`). This is the
   selected checkpoint's configured pooling (Fact 2).
3. **Head.** A weights file holds `options x hidden_size` little-endian
   f32 values, row per option in declared option order, followed by
   `options` biases. The logit for option `i` is `b_i + sum_j W_ij e_j`,
   computed in f64 over f32 inputs converted exactly, summed in index
   order. The result is `RawOutput::Logits` keyed by every option, values
   as computed; ties are returned equal (the core breaks ties).
4. **Provenance.** Each head's `provenance` is `{producer, method,
   training_data_description, training_data_sha256 or none, synthetic}`.
   Rustev never fits a head (R-01, #76 out of scope "model training"). A
   head is never represented as supporting labels other than its options.
5. **Interpretation.** Each head's `interpretation` (1 to 1 024 bytes)
   states what its logits mean. They are linear scores, not
   log-probabilities. The core's softmax and any calibration artifact
   (spec 002 3.6) establish only which transformation was applied;
   calibration claims need spec 023's admitted data.

### 3.10 Capabilities and the descriptor

1. Derived from the manifest: `backend_id`; `artifact` is the identity of
   3.5; one operation entry per operation with at least one head, in the
   order `classify`, `proposition`, `rubric`, each with output `logits`
   and `max_options` the largest option count among its heads;
   `input_limit` is `max_projection_bytes` with `on_excess: refuse`;
   `determinism` is `tolerance`.
2. `rank` and `scores` are not offered (Decision 4); `label`,
   `distribution` and calibrated outputs are never returned. A plan step
   requiring `bitwise` determinism or another output kind is refused at
   compilation by spec 002's capability matching (`no_capable_backend`)
   or uses its declared fallback.
3. `cost_model` is `bounded`; `cost_bound` is `bounded{max_units:
   units_per_call + units_per_token * max_tokens}`.
4. `check_plan(plan)` reports every semantic step bound to this backend
   (primary or fallback) without a matching head, and every template
   field whose `ref` is not in the step's `project` list or is not a text
   or enum input; the runtime does not call it (as spec 005 3.11.4).
5. No batch capability is declared (spec 017 3.3); adding one is a later
   change measured under spec 017.

### 3.11 Resources: workers, queue, memory and cost

1. **Workers.** `workers` std threads share one session; each runs one
   request at a time. A dispatched attempt is tokenized on the caller's
   poll, then handed to a free worker or to a FIFO queue of at most
   `max_queued`; a full queue fails `queue_full` at once with
   `observed{0}`. The attempt future completes through a one-shot channel;
   the crate depends on no async executor.
2. **Bounded work per call:** one bounded projection parse, at most 8
   fields, `max_text_bytes` of text, `max_tokens` tokens, one session run
   and one head product.
3. **Memory.** Bounded by the session, `workers` input buffers of
   `max_tokens`, the queue and the cache's byte bound; the measured peak
   for one worker is a 3.3 limit. No other allocation grows with traffic.
4. **Cost units.** Local quota units, not money: no provider is called and
   no external charge exists. A call handed to a worker is charged
   `observed{units_per_call + units_per_token * tokens}` whatever its end
   (output, failure or cancellation after handoff), a call that ends
   before handoff `observed{0}`, and an embedding cache hit
   `observed{units_per_call}`. The charge never exceeds the bound, so the
   reservation always covers it.

### 3.12 Deadlines and cancellation

1. **Before handoff.** The signal is checked after tokenization and while
   queued; when raised the request leaves the queue, fails `cancelled`,
   acknowledges `stopped` and is charged `observed{0}`. A dispatch with
   `remaining_ms` of 0 is refused the same way.
2. **After handoff.** When the signal is raised the backend requests
   termination of the run through the pinned `ort` run options. If the
   worker reports that the run ended (terminated or completed) by the
   runtime's one further poll (spec 003 3.7.2), the report is `cancelled`
   or the completed output, acknowledged `stopped`. Otherwise it reports
   `cancelled`, `unconfirmed`, `possibly_continuing` (spec 013) with the
   observed charge of 3.11.4: work handed to a thread may still finish.
3. **Slot accounting.** A worker running a run whose attempt was
   abandoned stays occupied until the run ends; new attempts queue or
   fail `queue_full`, so abandoned work cannot accumulate beyond
   `workers`. Its late result is discarded and never cached.
4. **Deadlines.** The runtime raises the attempt's signal at the decision
   deadline and the attempt timeout (spec 003 3.7.1); there is no separate
   backend timer. A completed run with no observed signal reports
   `not_requested`.

### 3.13 Numerical repeatability

1. **Declared, not bitwise.** The descriptor declares `tolerance`; the
   manifest carries the bounds of 3.3 and the digest of the record that
   measured them.
2. **Protocol.** For each platform: the reference implementation's pooled
   embeddings (stage 2) versus the backend's, by cosine and per-component
   difference; the backend's logits on each platform versus
   `linux-x86_64-gnu` as reference platform for the same bundle; and run
   to run in one process with fixed settings (which decides 3.14). Each
   measurement names the bundle identity, platform, hardware, runtime
   version, thread counts and fixture set.
3. **Decisions.** The support-routing package's plans are run on each
   platform with the same synthetic bundle; any label, ordering or
   judgment change is a refusal unless its deciding quantity lies within
   `decision_margin` of a threshold or tie, and each such case is listed.
4. **Claims.** Only measured platforms and conditions are claimed. A
   change of thread counts, optimization level or runtime version changes
   the identity and needs a new measurement.

### 3.14 Embedding cache

1. **Off by default.** `embedding_cache: {max_entries, max_bytes}` enables
   an in-process memory cache of pooled embeddings. It is never
   persistent and never shared between processes.
2. **Key.** The `ArtifactId`, a domain-separated SHA-256 of the call's
   principal handle (spec 003 `CallContext`), and the SHA-256 of the token
   ids and attention mask after truncation. Heads are applied after the
   lookup, so heads of one bundle share entries for the same text and
   principal; entries never cross principal handles (spec 017 I-1).
3. **Equivalence.** A hit supplies exactly the embedding bits a miss
   computed in this process, so its logits equal those of that miss.
   Enabling the cache is refused `cache_not_equivalent` on a platform
   whose feasibility record does not show bitwise run-to-run repeatability
   in one process for the manifest's settings; there the cache would make
   a supplied value depend on history.
4. **Admission and eviction.** Only finite embeddings from completed,
   non-cancelled runs are admitted. Eviction is least recently used,
   deterministic for an observation order, bounded by entries and bytes.
5. **Invalidation.** `clear()` and `erase_principal(handle)` increment a
   generation; a run that started under an earlier generation is not
   stored. Erasure removes every entry for that handle before returning.
6. **Disclosure.** Hits are visible in the charge (3.11.4) and in counters
   (`hits`, `misses`, `admitted`, `evicted`, `bytes`, `invalidations`)
   read through `cache_stats()`. This is a backend-internal memo below the
   attempt: the attempt is still dispatched, recorded and charged, and
   spec 017's runtime caches are unaffected.

### 3.15 Evidence, replay and evaluation

1. **Run records** are spec 003's; the backend adds no document. Steps it
   answers are `model-derived` with their projected inputs as lineage and
   the plan's binding naming the artifact.
2. **Replay.** Offline replay (spec 004) consumes captured logits and
   never loads the bundle or the runtime.
3. **Evaluation.** Spec 004 reports compare this backend with the rules
   backend on the support-routing package (spec 007) under the same
   dataset, split and evaluator configuration; with spec 029, repeat runs
   and diffs apply unchanged. On synthetic data and synthetic heads these
   reports are mechanics evidence only (R-04, R-37). Any quality,
   calibration or usefulness claim needs spec 023's admitted data, kept
   outside this repository, and a head whose provenance that admission
   covers.
4. **Swap.** A test runs the package's synthetic cases through the runtime
   with the rules backend and with this backend (synthetic encoder and
   synthetic heads), captures both, evaluates both, records the gate
   verdict as mechanics, and asserts that the compiled plans' policy
   sections and output declarations are identical, as spec 007 3.4 does.

### 3.16 Relationship to remote backends

This backend is one more implementation of spec 003's seam. It does not
impersonate Jev or any provider, exposes no remote wire, claims no Jev
compatibility (R-05), and changes nothing in specs 009, 012, 013, 020, 022
or 030: their served-model identity, cost, retry, timeout and remote-state
rules stay as written. A plan may bind it as primary or fallback beside a
remote backend; each keeps its own descriptor and identity.

### 3.17 Optional features in bindings, service and facade

1. **Node binding (spec 027).** `rustev-node` gains a Cargo feature
   `local-embed`, off by default, that adds an optional dependency on this
   crate and a `LocalEmbedBackend.open(config)` call taking the 3.7.1
   configuration; the result registers like the rules backend (a Rust
   backend, not a host-implemented seam). Without the feature the call
   rejects with a typed error carrying `feature_disabled`, and
   `features().localEmbed` is false. The prebuilt platform packages of
   spec 027 3.13 are built without the feature (Decision 10); a host
   enables it by building the binding from source with the feature.
   Because the runtime is loaded dynamically, the binding with the feature
   compiles and links on every native matrix target with no ONNX Runtime
   present; construction on an unqualified platform is refused (3.6.3).
2. **WebAssembly.** `rustev-wasm` has no such feature; local inference is
   not offered there.
3. **Service (spec 010 3.7).** `rustev-serve` gains `local-embed`, off by
   default: the host registers local backends from configuration at
   startup (bundle directory, runtime path, expected `ArtifactId`); a
   request can never name a bundle, path or runtime. It lands with or
   after the service's implementing change (#76 A2).
4. **Facade (spec 031 3.4).** The `local-embed` feature re-exports this
   crate as `rustev::local_embed` when the crate is admitted to the
   release family; admission and publication are spec 031's acts, not
   this spec's.
5. **Parity.** The shared conformance suite (spec 027 3.12) gains
   local-embed cases with the synthetic encoder: the Rust API, the native
   binding and, once it exists, each service transport produce
   byte-identical judgments and run records.

### 3.18 Boundary check extension

1. `tools/rustev-boundaries` gains a local inference runtime family
   matched by package name: `ort`, `ort-sys`, `onnxruntime`,
   `onnxruntime-sys`, `tokenizers`, `tract-*`, `candle-*`, `tch`,
   `torch-sys`; and `hf-hub` as a model hub client.
2. **Rules.** (a) The family is refused anywhere in the normal and build
   graph of `rustev-contract` and `rustev-core` (3.4.1). (b) Only
   `backends/rustev-backend-embed-linear/` may depend on a family member
   directly; any other workspace crate reaches one only through an
   optional dependency on that crate (new rule 3.4.6 of spec 001). (c)
   `hf-hub` and `ort`'s download features (`download-binaries`,
   `copy-dylibs`, `fetch-models`) are refused everywhere.
3. Unit tests over synthetic metadata include a violating case for each
   rule and a passing case for an optional dependency of the Node binding
   on the backend crate.

### 3.19 Synthetic encoder and test bundles

1. `encoder.kind: synthetic` is a deterministic, dependency-free encoder
   (token ids hashed into `hidden_size` buckets with fixed f32 weights,
   mean-pooled) compiled only with the crate's `synthetic` feature. Its
   manifests set `checkpoint.repository: synthetic`, `tolerance` bounds
   with `feasibility_record: none`, and `SYNTHETIC` in every head's
   interpretation. It needs no ONNX Runtime and is bitwise repeatable.
2. Synthetic heads for the support-routing tasks are generated by a
   documented formula from a fixed seed, not fitted to data, and are
   committed under `tests/fixtures/` with their manifests. They prove
   mechanics only.
3. Default tests and CI use only synthetic bundles and need no network,
   checkpoint or runtime library. Tests against the real bundle and
   runtime run by hand on qualified hosts with `RUSTEV_EMBED_BUNDLE` and
   `RUSTEV_EMBED_RUNTIME` set, and their results enter a feasibility or
   qualification record, never declared verification.

### 3.20 Compatibility

1. No contract, core, runtime, eval or CLI change; no document consumed by
   the core is added or changed; every existing plan, definition,
   descriptor and evaluation golden keeps its bytes and `PlanId`, which the
   implementing change asserts with a golden.
2. The workspace, the Node binding, the service and the facade build and
   pass their tests without `local-embed`, and their resolved graphs then
   contain no crate of the 3.18 family (spec 001 3.7; spec 031 3.5).
3. Removing this crate leaves every other crate building.

## 4. Out of scope

Training or fine-tuning (encoder or head); redistribution of any model or
runtime artifact; a download, hub client or first-run fetch; GPU and other
execution providers; quantized or reduced-precision graphs; Windows, musl,
`darwin-x64` and WebAssembly inference; `rank`, `scores`, `generate` and
`extract`; batch capability; a persistent or cross-process embedding cache;
the second local backend (spec 024); quality, calibration and usefulness
claims (R-04, R-37); release and publication (spec 021, 031).

## 5. Observable negative cases

| Case | Expected |
|---|---|
| One byte of the graph, tokenizer or a head changed | `digest_mismatch` at setup; with a re-written manifest, a different `ArtifactId`, `DescriptorId` and `PlanId`. |
| `expected_artifact` differs from the bundle's | `artifact_mismatch`; no descriptor. |
| A plan compiled against an old manifest, backend opened with a new one | `prepare` refuses `DescriptorMismatch`. |
| Relative runtime path, or `ORT_DYLIB_PATH` set and no path | `runtime_missing`; the environment is not read. |
| Runtime library of another version or digest | `runtime_digest_mismatch` or `runtime_version_mismatch`. |
| Second backend with another runtime digest in one process | `runtime_conflict`. |
| An `onnx` bundle opened on `x86_64-unknown-linux-musl` or Windows | `unqualified_platform`; a synthetic bundle opens there. |
| A symbolic link or `..` in the bundle | `bundle_missing` or `manifest_invalid`. |
| Graph needing a custom operator | `graph_rejected`. |
| Hidden size in manifest differs from the graph | `graph_signature_mismatch`. |
| Head weights one value short, or a NaN bias | `head_invalid`. |
| Plan step requires `rank` or `bitwise` determinism | Refused at compilation (`no_capable_backend`) or declared fallback. |
| Projection whose options differ from every head | `task_not_found`, supplied `backend_unavailable`. |
| Template field null or an integer | `field_missing` or `field_type`; the step is unresolved. |
| 257 tokens with `max_tokens: 256`, `truncation: refuse` | `too_many_tokens`. |
| Queue full | `queue_full`, `overloaded`, `observed{0}`. |
| Signal raised while queued | `cancelled`, `stopped`, `observed{0}`. |
| Signal raised during a run that does not end by the next poll | `cancelled`, `unconfirmed`, `possibly_continuing`; slot held until it ends; result discarded. |
| Cache enabled where in-process bitwise repeatability was not measured | `cache_not_equivalent`. |
| Two principals, same text | Two cache misses; no shared entry. |
| `erase_principal` while that principal's run is in flight | Its result is not stored. |
| Node binding built without `local-embed` | `LocalEmbedBackend.open` rejects `feature_disabled`; graph has no `ort`. |
| `rustev-runtime` adds `ort` directly | `make boundaries` fails naming rule 3.4.6. |
| Any crate depends on `hf-hub` or enables `ort/download-binaries` | `make boundaries` fails. |

## Facts relied on

Read on 2026-10-17 from the sources named, metadata only (file listings
and Git and LFS object ids through the Hugging Face API; no checkpoint
byte was downloaded); re-confirmed in stage 1.

| # | Fact | Source |
|---|---|---|
| 1 | Revision `1110a243fdf4706b3f48f1d95db1a4f5529b4d41` (head of `main`, last modified 2026-06-01; card license `apache-2.0`, base model `nreimers/MiniLM-L6-H384-uncased`) lists `onnx/model.onnx` (90 405 214 bytes, LFS SHA-256 `6fd5d72fe4589f189f8ebc006442dbb529bb7ce38f8082112682524616046452`), added on 2024-10-10 by Sentence Transformers' `push_to_hub` with an ONNX backend (discussion #83, by its maintainer). Its `pytorch_model.bin` (LFS SHA-256 `c3a85f238711653950f6a79ece63eb0ea93d76f6a6284be04019c53733baf256`), `tf_model.h5`, `rust_model.ot`, `config.json`, `modules.json`, `1_Pooling/config.json`, `sentence_bert_config.json`, `tokenizer.json`, `tokenizer_config.json`, `special_tokens_map.json` and `vocab.txt` have the same Git and LFS object ids as at #69's revision `f5610b47471b118dafc55f4c387822dbfc8413ae` (2022-11-07), which lists no `onnx/` file and is not an ancestor of `main` (it only adds a two-byte file `212`). | https://huggingface.co/api/models/sentence-transformers/all-MiniLM-L6-v2/tree/1110a243fdf4706b3f48f1d95db1a4f5529b4d41?recursive=true, the same for `f5610b47471b118dafc55f4c387822dbfc8413ae`, https://huggingface.co/api/models/sentence-transformers/all-MiniLM-L6-v2/commits/main, https://huggingface.co/sentence-transformers/all-MiniLM-L6-v2/discussions/83 |
| 2 | At both revisions: `max_seq_length` 256; mean token pooling over 384 dimensions; modules Transformer, Pooling, Normalize; a BERT model with 6 layers, 12 heads, hidden size 384, 512 positions, vocabulary 30 522, base `nreimers/MiniLM-L6-H384-uncased`. | the revisions' identical `sentence_bert_config.json`, `1_Pooling/config.json`, `modules.json`, `config.json` |
| 3 | `ort` (latest on docs.rs: 2.0.0-rc.14, for ONNX Runtime 1.31) has default features including `download-binaries` and `copy-dylibs`; `load-dynamic` enables `disable-linking` and `preload-dylibs` (`libloading`); `fetch-models` adds `ureq`. | https://docs.rs/crate/ort/latest/features |

## Acceptance

- The feasibility record exists, parses as `rustev.embed-feasibility/1`,
  covers the four stages in order, and qualifies each platform in the
  crate's table; refusals are recorded.
- Manifest validation: each refusal of 3.4.3 and each limit at and one
  past its bound; every setup code of 3.7.2 has a test (runtime codes with
  a synthetic non-library file and with no runtime).
- Identity: changing any manifest member or any byte of a named file
  changes `ArtifactId`, `DescriptorId` and `PlanId`; runtime path,
  workers, queue and cache configuration do not.
- Capability matching: the descriptor advertises exactly the heads'
  operations with `logits` and `tolerance`; `rank`, `bitwise` and other
  output kinds are refused at compilation; `check_plan` reports each
  mismatch kind.
- Text, tokenization and truncation: templates, field failures, both
  truncation modes; the reference token ids of stage 2 reproduced by the
  pinned tokenizer (by hand on the real bundle).
- Resources: `queue_full` at the bound; charges equal 3.11.4 for output,
  failure, cancellation before and after handoff, and cache hits; a hard
  budget below the bound refuses dispatch.
- Cancellation: before handoff `stopped`; after handoff `stopped` when the
  run ends by the next poll and `unconfirmed` otherwise (with a blocking
  synthetic encoder); slot held; late result discarded.
- Tolerance: the synthetic encoder is bitwise repeatable; the real
  bundle's measurements are in the record, not in default tests.
- Embedding cache: equivalence, principal isolation, eviction bounds,
  `clear`, `erase_principal` racing an in-flight run, refusal where not
  equivalent.
- Evidence and replay: steps are `model-derived` with projected-input
  lineage; a captured run reproduces offline without the bundle.
- Swap: the support-routing synthetic cases through rules and this
  backend; identical policy sections and output declarations.
- Offline: the crate's resolved graph contains no HTTP family, `hf-hub`
  or download feature, and tests assert no network access.
- Partial adoption: workspace, Node binding, service and facade build
  without `local-embed` with no family crate in their graphs; the binding
  builds with `local-embed` on every spec 027 native matrix target.
- Binding parity: conformance cases with the synthetic encoder are
  byte-identical through the Rust API and the native binding, and through
  the service transports once they exist.
- `make boundaries` unit tests for 3.18; existing plan goldens unchanged.
- `make code`, declared verification and `make gate` pass.

## Verification

Deterministic and offline, over synthetic bundles: no network, checkpoint
or runtime library. The feasibility record and the hand-run real-bundle
results are evidence, not declared verification (3.19.3).

```verify:cli
# 3.2, 3.6.3, 3.14.3: the committed feasibility record, its evidence files
# and contract digest, and the crate's qualified-platform and in-process
# repeatability tables against it.
cargo test -p rustev-backend-embed-linear --locked --test feasibility_record
# 3.4 to 3.15, 3.17.5, 3.19, 3.20: manifest checks and limits, every setup
# code, identity, the descriptor and check_plan, text and truncation,
# resources, charges and cancellation, the embedding cache and its
# equivalence decision, runtime loading with no library and with a
# synthetic non-library file, evidence, replay, swap, plan goldens and the
# local-embed conformance case through the Rust API.
cargo test -p rustev-backend-embed-linear --locked --test bundle
cargo test -p rustev-backend-embed-linear --locked --lib
# Offline: no source file of the crate names a network API, and its
# manifest declares no network client, model hub or download feature.
cargo test -p rustev-backend-embed-linear --locked --test offline
# 3.17.3, 3.17.5: the service's local-embed feature, its configuration and
# the local-embed case through the service transports.
cargo test -p rustev-serve --locked --features local-embed --lib local_embed
cargo clippy -p rustev-serve --locked --all-targets --features local-embed -- -D warnings
# 3.18: the boundary check's rule unit tests, then the real workspace (no
# local inference family outside this crate, no hf-hub or download feature).
cargo test -p rustev-boundaries --locked
cargo run -p rustev-boundaries --locked --quiet
```

## Implementation record

Delivered in increments, each its own pull request; nothing here claims an
acceptance item before the increment that satisfies it.

**Gate status (2026-10-31).** The feasibility gate (3.2) has not passed for
any platform: an unreviewed attempt on `macos-aarch64` measured a warm p95
above the 100 ms limit of 3.3, did not run the stage 3 Node `local-embed`
linking check, and measured no Linux platform. Under 3.2.3 no `ort`,
ONNX Runtime or `tokenizers` dependency enters the workspace, and the
ONNX encoder waits on the gate. Under Decision 18 the parts that need no
real artifact proceed now, in this order:

1. The crate, the `rustev.embed-linear/1` manifest and its checks (3.4),
   bundle verification and the setup codes it can reach (3.7), identity
   (3.5), the derived descriptor and cost bound (3.10.1 to 3.10.3),
   pooling and head arithmetic (3.9), and the synthetic encoder and head
   formula behind the `synthetic` feature (3.19.1).
2. The boundary check extension (3.18) with its unit tests.
3. Text assembly and task matching (3.8.1, 3.8.2), `check_plan` (3.10.4)
   and the `DecisionBackend` over the synthetic encoder: workers, queue,
   charges, cancellation and slot accounting (3.11, 3.12). Token ids come
   from the bundle's tokenizer (3.8.3), whose crate is gated, so this
   increment needs the tokenizer question settled first.
4. The embedding cache (3.14).
5. The committed synthetic support-routing heads (3.19.2), and the
   evidence, replay, swap and plan-golden tests (3.15, 3.20).
6. The Node binding's `local-embed` feature and synthetic conformance
   parity (3.17.1, 3.17.5).

After stages 1 to 3 pass for a platform: the pinned `ort` and `tokenizers`
dependencies, runtime loading and the qualified platform table (3.6), the
ONNX encoder, tokenization and truncation (3.8.3, 3.8.4), the committed
feasibility record, and `011` in `make verify`.

**Increment 1 (2026-10-31): the crate, the manifest and the synthetic
encoder.** `backends/rustev-backend-embed-linear` is established
(`publish = false`, with a release-set exclusion until spec 031 admits
it) and depends only on `rustev-contract`, `serde`, `serde_json` and
`sha2`. `manifest` defines `rustev.embed-linear/1` with every member of
3.4.2 and `deny_unknown_fields`, and `check` refuses each 3.4.3 case
(duplicate or wrong proposition options, zero threads, `max_tokens` above
512, an ONNX graph whose `source` is not a checkpoint file with its
SHA-256), path, size and syntax bounds, and tolerance bounds other than
those of 3.3. `verify_bundle` reads an absolute bundle directory, refuses
symbolic links on every path component, bounds every read by its
declared length, checks lengths and SHA-256 before use, the 150 MiB
bundle bound and the expected `ArtifactId`, and parses the head weights
(`bundle_missing`, `bundle_too_large`, `manifest_invalid`,
`digest_mismatch`, `artifact_mismatch`, `head_invalid`). The descriptor
declares `logits`, `tolerance` and no `rank`. `head` holds `mean_masked`
pooling with optional L2 normalization and the f64 head product;
`synthetic` holds the SplitMix64 encoder and head formula of 3.19.
Tests: `backends/rustev-backend-embed-linear/tests/bundle.rs`, over
synthetic bundles written to a temporary directory.

**Increment 2 (2026-11-01): the boundary check extension (3.18).**
`tools/rustev-boundaries` gains the local inference runtime family, matched
by package name (`ort`, `ort-sys`, `onnxruntime`, `onnxruntime-sys`,
`tokenizers`, `tract-*`, `candle-*`, `tch`, `torch-sys`) and `hf-hub` as a
model hub client. The family is refused in the normal and build graphs of
`rustev-contract` and `rustev-core` under 001 3.4.1's existing message. A
workspace crate outside `backends/rustev-backend-embed-linear/` that
reaches a family member is refused (001 3.4.6), including through a helper
crate, and a dependency on `rustev-backend-embed-linear` without
`optional = true` is refused (001 3.4.6). `hf-hub` and `ort`'s
`download-binaries`, `copy-dylibs` and `fetch-models` features, declared or
resolved, are refused everywhere (3.18.2(c)), the backend included. No
crate depends on the family yet, so the workspace run reports no
violation. Unit tests in `tools/rustev-boundaries/src/lib.rs` over
synthetic metadata: a violating case for each rule and download feature,
and a passing optional dependency of `rustev-node` on the backend.

**Increment 2 follow-up (2026-11-01).** Only a direct edge from
`rustev-contract` or `rustev-core` to a local inference family member
stands without own-graph confirmation; every other direct family path
(for example `rustev-core` to `tokio`) is confirmed against the crate's
own graph, as before increment 2. A direct dev dependency on the family
produces no violation, because neither the dependency loop nor the
resolved graph carries dev edges. Tests in
`tools/rustev-boundaries/src/lib.rs`.

**Increment 4 (2026-11-01): the embedding cache (3.14), before increment 3.**
`src/cache.rs` is the backend-internal memo the backend of increment 3
will call; nothing constructs it yet. It is off unless
`embedding_cache: {max_entries, max_bytes}` is given and lives in process
memory only. Its key is the `ArtifactId`, a domain-separated SHA-256 of
the principal handle and the SHA-256 of the token ids and attention mask
after truncation, so entries never cross principal handles (spec 017's
principal isolation). Enabling it is refused `cache_not_equivalent`
unless the repeatability evidence for the platform, artifact and manifest
settings shows bitwise run-to-run repeatability in one process: the
synthetic encoder has it (3.19.1); an `onnx` encoder needs a passing
feasibility record, which no platform has. Only finite embeddings of the
manifest's dimension from completed, non-cancelled runs are admitted;
eviction is least recently used, bounded by entries and by bytes
(counted as the embedding payload, the key and entry metadata, without
allocator overhead). `clear()` and `erase_principal(handle)` advance a
generation, so a run started under an earlier one is not stored, and
erasure removes every entry of the handle before returning.
`cache_stats()` reports `hits`, `misses`, `admitted`, `evicted`, `bytes`
and `invalidations`. Tests in `tests/bundle.rs` (`cache_tests`).

**Increment 4 wiring (2026-11-03): the embedding cache in the backend
(3.14, 3.7.1).** `EmbedConfig` gains `embedding_cache`, off when absent;
the backend constructs the cache of increment 4 at setup, with the
synthetic encoder's repeatability evidence for a synthetic bundle and none
otherwise, so an `onnx` bundle with a cache configured would be refused
`cache_not_equivalent` (it is refused `unqualified_platform` first today).
Each prepared request is looked up on the caller by its principal handle
and post-truncation token ids and mask, before any handoff; a hit applies
the head to the stored embedding on the caller, reaches no worker and is
charged `observed{units_per_call}` (3.11.4); a miss carries its ticket to
the worker, which admits the embedding only for a run that completed and
whose attempt was neither cancelled nor abandoned, so a late result is
never cached (3.12.3, 3.14.4). `cache_stats()`, `clear_cache()` and
`erase_principal(handle)` are methods of `EmbedLinearBackend`; with the
cache off the counters stay zero. No file under `src/cache.rs` changed.
Tests in `tests/backend/cache.rs`: off by default, a hit's logits bitwise
equal to the miss's and to an uncached backend's, principal isolation,
eviction by entries and by bytes, `clear_cache` and `erase_principal`,
`erase_principal` racing an in-flight run, cancelled, failed and abandoned
runs not admitted, and the configuration leaving the descriptor and cost
bound unchanged (3.5.2).

**After the gate, part 1 (2026-11-02): the feasibility record and the
inference dependencies (3.2).** Decision 4 of the owner's 2026-11-01
answers commits the record. `backends/rustev-backend-embed-linear/qualification/`
holds `feasibility.json` (`rustev.embed-feasibility/1`, contract digest
`sha256:6a85fb28eba4222e75d1efde7cbd25c1869eda60403d695a6d137c12d09899e5`
in `feasibility.sha256`) and its evidence, each bound by SHA-256 in the
record: the reference implementation's output, the probe's output, resource
usage, stderr, the dependency tree and the scripts. The record was measured
on 2026-10-22 and re-recorded on 2026-11-02 under A-73 by `rerecord.py`,
with no new measurement. On `macos-aarch64`, stages 1 and 2 pass; stage 3
passes under the amended 3.2.2 (the native probe loads the digest-verified
runtime from an absolute path and reads version 1.31.0; the resolved graph
with the pinned `ort` and `tokenizers` passes `make boundaries` with the
3.18 rules and holds no HTTP family, `hf-hub` or download feature); stage 4
refuses (encoder p95 105.4 ms against 100 ms, and the complete-backend items
of 3.13 were not measured). Both Linux platforms are not measured. No
platform is qualified; every verdict is `refuse`. Because stages 1 to 3 pass
for one platform, the crate now depends on `ort` `=2.0.0-rc.15` (no default
features; `std`, `load-dynamic`, `api-31`) and `tokenizers` `=1.0.0-rc.3`
(no default features; `serialize`, `normalizers`, `wordpiece`, `regex`)
(3.2.3). `tests/feasibility_record.rs` checks the record's closed
envelope, canonical encoding and contract digest, every evidence file's
length and SHA-256, and that stages 1 to 3 pass on `macos-aarch64` with no
platform qualified. `examples/feasibility.rs`, the
probe as measured, is kept byte-identical and not built: it reads the
runtime version through `dlopen`, which the workspace's
`unsafe_code = "forbid"` refuses.

**Stage 4 on `linux-aarch64-gnu` (2026-11-02, 3.2).** The encoder was
measured on `linux-aarch64-gnu` with the 3.13 protocol of the
`macos-aarch64` measurement: one process, one request at a time, 256-token
inputs, 50 warm-ups, 1,000 timed requests, CPU provider, one intra-op and
one inter-op thread. The host is a Docker Desktop Linux virtual machine on
an Apple M5 Pro (Debian 12, glibc 2.36, kernel 7.0.14-linuxkit, 18
virtual CPUs), not a dedicated Linux server; the record says so. The
runtime is `libonnxruntime.so.1.31.0` from the official release tarball,
verified against its published digest. Cold setup 383.9 ms, peak RSS
282,726,400 bytes, p95 59.6 ms and p99 60.3 ms: every encoder limit of 3.3
is met. All 19 inferred fixtures agree with the reference, bitwise
repeatable in process, with exact token ids. Stages 1 to 3 pass there
(stage 3's `make boundaries` with the 3.18 rules at `4c8edd61`); stage 4
still refuses, for the complete-backend items of 3.13 that were not
measured, and the platform is not qualified (the Node `local-embed` build
has not run). To run on Linux, `examples/feasibility.rs` reads the runtime
version through `dlopen` on any Unix and checks a per-platform runtime
digest, and `measure.py` names its outputs by the platform key and
converts Linux's KiB; the record binds their new bytes and keeps the
digests `macos-aarch64` was measured with. `rerecord_linux.py` adds the
platform to the A-73 record; the contract digest is now
`sha256:5213cc048ef44c8452ae6d03d4b87c6252b0de9db08e47aa2e7a15e6f74cc464`.
`tests/feasibility_record.rs` checks stages 1 to 3 on both measured
platforms, every encoder limit on `linux-aarch64-gnu`, and that
`linux-x86_64-gnu` is still not measured: no native x86_64 Linux host was
available, and an emulated measurement would not be one.

**After the gate, part 2 (2026-11-03): runtime loading, the platform
table and the ONNX encoder (3.6, 3.8.3, 3.8.4, 3.9.1).** `src/runtime.rs`
holds the platform key of the compilation target (3.6.3) and the
qualified-platform table, which is the committed record's `pass` verdicts
and therefore empty; `tests/feasibility_record.rs` checks that the two
agree. An `onnx` bundle is refused `unqualified_platform` before its
runtime path is read. Loading (3.6.1) refuses a missing or relative path
(`runtime_missing`), reads and hashes the file and compares it with the
manifest's entry for the platform (`runtime_digest_mismatch`), and refuses
a second digest in the process (`runtime_conflict`, 3.6.2); an equal
digest reuses the loaded runtime. The reported version is read through
`ort::util::probe`, which returns the minor number of a 1.x library: the
patch number cannot be read without `unsafe`, which the workspace forbids,
so the digest binds the exact bytes whose full version the record
observed, and a library reporting no or another version is refused
`runtime_version_mismatch`. A manifest naming another `ort` than the
pinned one is `manifest_invalid`. `src/onnx.rs` creates one session from
the verified graph bytes, which are then released: CPU only, no
environment execution providers, the manifest's optimization level
(`all` is ONNX Runtime's `ORT_ENABLE_ALL`) and thread counts. It checks
the graph's inputs, their int64 type, the output's name, float type and
hidden size (`graph_rejected`, `graph_signature_mismatch`). A run feeds
`input_ids`, `attention_mask` and, when declared, `token_type_ids` of
zeros (3.9.1). The workers share the session and their runs on it are
serialized, since `ort` runs need exclusive access. A raised attempt
signal requests termination through the run's options (3.12.2).
Tokenization and truncation were part a's; with this part they run on the
real tokenizer. Default tests (`tests/runtime/mod.rs`) reach every runtime
code but `runtime_conflict` with no library and with a synthetic
non-library file; the conflict decision has a unit test. The hand test
`tests/runtime/hand.rs` (ignored; `RUSTEV_EMBED_CHECKPOINT` and
`RUSTEV_EMBED_RUNTIME`) assembles an `onnx` bundle from the pinned graph
and tokenizer with one generated head. On 2026-11-03 on `macos-aarch64`
(the record's library, `2a50a63e...`, from the release tarball whose
digest the record holds) it passed: all 21 reference token-id sequences
reproduced (19 inferred, one `text_empty`, one `too_many_tokens`); every
pooled embedding within the 3.3 bounds of the reference (largest
component difference 0.00000028312206268310547, the probe's), and bitwise
repeatable in process; `runtime_version_mismatch`, `runtime_conflict`,
`graph_rejected` and `graph_signature_mismatch` with the real library; a
raised signal ending a 256-token run after 2.9 ms against 78.6 ms
uncancelled; and the backend still refusing the platform. That run is
evidence for a later record entry, not a stage 4 measurement and not
declared verification.

**Increment 3 part a (2026-11-02): text, tasks, tokenization and
`check_plan`.** `src/request.rs` prepares a request on the caller before
any handoff: the projection's byte bound, task matching on operation,
task, question and options in order (3.8.2), text assembly from the head's
template with `input:` and `bind:` references and an optional member,
strings only and nothing coerced (3.8.1), and one sequence with special
tokens from the bundle's verified `tokenizer.json` through the pinned
`tokenizers` crate, loaded once and never from a hub (3.8.3). The
tokenizer file's own truncation and padding are overridden off, so only
the manifest's `refuse` or `truncate_end` applies (3.8.4). Refusals are
typed (`projection_too_large`, `task_not_found`, `field_missing`,
`field_type`, `text_empty`, `text_too_long`, `too_many_tokens`) and incur
no charge. `src/check.rs` implements `check_plan` (3.10.4), reporting each
mismatch kind, covering fallbacks and ignoring steps bound to other
backends. Tests in `tests/requests/mod.rs` over synthetic bundles with a
generated WordPiece tokenizer. The `DecisionBackend` itself (workers,
queue, charges, cancellation) is part b.

**Increment 3 part b (2026-11-02): the `DecisionBackend` over the
synthetic encoder.** `src/backend.rs` implements `rustev-core`'s
`DecisionBackend` for synthetic bundles: setup from the 3.7.1
configuration needs no runtime path, and a synthetic bundle constructs on
any target, while an `onnx` bundle is refused `unqualified_platform`
before any runtime is loaded, since the committed record qualifies no
platform (3.6.3). Requests are prepared on the caller (part a), then run
on a bounded pool of worker threads behind a FIFO queue of the configured
capacity (`queue_full` at the bound, 3.11). Charges follow 3.11.4: a
refusal before handoff and a cancellation of queued work cost nothing;
work handed to a worker is charged for the tokens it received, on output,
failure and cancellation alike. Cancellation follows 3.12: queued work is
removed and acknowledged `stopped`; after handoff, `stopped` only when the
run's end is observed by the next poll, otherwise `unconfirmed`, with the
worker slot held until the run ends and its late result discarded. Tests
in `tests/backend/mod.rs`, with a blocking synthetic encoder for the
cancellation cases.

**Increment 5 (2026-11-03): the synthetic support-routing heads and the
evidence, replay, swap and plan-golden tests.** One synthetic bundle under
`tests/fixtures/support-routing/` (hidden size 8, about 6 KB) carries the
three support-routing heads (`support.topic` classify, `support.frustration`
rubric, `support.deadline` proposition), generated by
`synthetic::head_weights` from fixed seeds 11, 12 and 13, with `SYNTHETIC`
interpretations and the formula in its README (3.19.2). A test regenerates
every fixture byte and the file list and compares them; re-blessing is an
ignored test run by hand. The tests run the package's synthetic cases
through `rustev-runtime` with this backend: the answered steps are
`model-derived`, bound to the bundle's `ArtifactId`, with `ticket.message`
as their only projected input (3.15.1); each capture reproduces offline
after the bundle directory is deleted (3.15.2). The swap (3.15.4) runs the
cases through the rules backend and this backend, evaluates both under the
same dataset, split and evaluator configuration, records the gate verdict
as mechanics (separately captured runs are baseline-role reports, so the
verdict is `unknown`, as in spec 007's Jev swap), and asserts identical
policy sections and output declarations. The topic step's calibration is
the package's SYNTHETIC temperature calibration rebound to the bundle's
artifact, as the package's own tests rebind it to the rules backend;
mechanics only. Goldens pin the bundle's descriptor and the compiled plan
(3.20.1), and the rules plan's `PlanId` stays the package's committed one.
The crate gains dev-dependencies on `rustev-runtime`, `rustev-eval`,
`rustev-backend-rules` and `rustev-pkg-support-routing`; its normal graph
is unchanged. Tests: `tests/support_routing/` (included by
`tests/bundle.rs`).

**Increment 6 (2026-11-03): the Node binding's `local-embed` feature and
synthetic conformance parity (3.17.1, 3.17.5).** `rustev-node` gains the
Cargo feature `local-embed`, off by default, an optional dependency on this
crate with its `synthetic` feature, since a synthetic bundle constructs on
any target (3.6.3, A-73); an `onnx` bundle is still refused
`unqualified_platform`. The package exports `LocalEmbedBackend.open(config)`
with the 3.7.1 members the backend takes today (`bundleDir`, `runtimePath`,
`expectedArtifact`, `workers`, `maxQueued`), verifying the bundle off the
JavaScript thread, and `features()`; an opened backend registers on
`Engine.create` through `localEmbedBackends`, like the rules backend, as a
Rust backend and not a host seam. A setup refusal is `ConfigRefused` whose
code is the 3.7.2 code and whose detail names the item; without the feature
`open` rejects `feature_disabled` and `features().localEmbed` is false. An
unknown member is refused, never ignored, so `embeddingCache` is refused
until the backend's configuration takes the cache (3.14). The prebuilt
platform packages stay without the feature (Decision 10). The shared suite
gains the case `local-embed.support-routing`: the committed synthetic
support-routing bundle of increment 5, opened at its repository path, four
package cases and one blank message (`text_empty`, supplied as
`backend_unavailable`), each decided on a manual clock, with judgment and
run record compared byte for byte on the Rust API and the native binding.
The suite's runner (`tools/rustev-conformance/src/local_embed.rs`) takes the
opened backend as a seam, so the suite never depends on this crate; the
Rust API side runs in this crate's tests
(`tests/support_routing/conformance.rs`, which also blesses the case), and
`make conformance` runs it. `make bindings` builds the binding with the
feature last, runs `test/local-embed.test.mjs` and the case
(`run.mjs native --local-embed`); a build without the feature must refuse
the case `feature_disabled`, which every native matrix target checks.

**The service's `local-embed` feature and the service transports in the
local-embed case (2026-11-06, 3.17.3, 3.17.5).** `rustev-serve` gains the
Cargo feature `local-embed`, off by default, an optional dependency on this
crate with its `synthetic` feature, as the Node binding has; the crate gets
a workspace dependency entry with its exact version and stays outside the
release family (3.17.4). The host registers local backends from
configuration at startup: `rustev-serve --config FILE --local-embed FILE`,
whose second file maps a binding name to the 3.7.1 members the backend
takes today (`bundle_dir`, `runtime_path`, `expected_artifact`, `workers`,
`max_queued`; unknown members refused, so `embedding_cache` is refused
until the configuration takes the cache). Each name must be a
`backend_bindings` entry of `rustev.serve-config/1` whose backend is the
compiled feature `local-embed`, every such binding must be configured, and
the service checks the opened backend's descriptor against the binding's
expected `DescriptorId` as for any compiled backend. Every bundle is
verified on a blocking thread before any listener starts; a setup refusal
stops startup naming the binding with its 3.7.2 code and item. Hosts
embedding the crate call `local_embed::open_all` and pass the result to
`sinks::standalone_with_backends`. A request never names a bundle, path or
runtime: registration binds a plan's backend id to a binding name, and the
service documents refuse unknown members. Without the feature a configured
local backend is refused `feature_disabled`, and the service's resolved
graph holds no crate of the 3.18 family (3.20.2); the image is built
without it. The case `local-embed.support-routing` now names `serve-http`
and `serve-grpc`; the service's conformance runner opens the committed
bundle through the same `local_embed::open`, binds it under the compiled
feature, registers the plan with its calibration, decides the five
requests one after another on the manual clock over the mutual-TLS TCP
listener and the Unix socket, and compares each result, judgment and
delivered run record byte for byte with the case's (the bytes the Rust API
and the native binding produce); per listener the HTTP and gRPC answers
are byte-identical. Without the feature the runner checks the case's
backend is refused `feature_disabled`. `make conformance` runs the
service's tests with the feature (`cargo test -p rustev-serve --locked
--features local-embed --lib local_embed`). Tests:
`integrations/rustev-serve/src/local_embed.rs` and
`tests/conformance/local_embed.rs`. This closes the service half of 3.17.5
and 3.17.3.

**Stage 4 of the complete backend on native Linux; `linux-x86_64-gnu`
qualified (2026-11-06, 3.2, 3.6.3, 3.13).** Both Linux keys were measured
on GitHub-hosted runners by a measurement workflow run from a branch and
never merged (run 42139954158; the workflow's bytes are kept under
`qualification/gha-2026-11-06/`). An earlier run of the same harness,
whose bundle named only its runner's library and so was another artifact,
drew an AMD EPYC 9V45 for `linux-x86_64-gnu` (complete-backend p95
29.1 ms) and a Neoverse-N2 (142.4 ms); it is not recorded. Each runner is a
Hyper-V virtual machine on shared Azure hardware, not a dedicated server,
and the record says so: `ubuntu-24.04` drew an Intel Xeon Platinum 8370C
(4 vCPUs, 16 GB, Ubuntu 24.04.5, glibc 2.39), `ubuntu-24.04-arm` an Arm
Neoverse-N2 (4 vCPUs, 16 GB, same OS). Each downloaded the pinned
checkpoint files (every length and SHA-256 equal to the record's) and the
official ONNX Runtime 1.31.0 tarball, verified against the release's
published digest. Per platform: the encoder probe through `measure.py`
with the 3.13 protocol; the complete backend through
`EmbedLinearBackend::open` and `DecisionBackend::infer`
(`tests/runtime/hand.rs`, `hand_complete_backend`) on one `onnx` bundle of
the pinned graph and tokenizer with one generated head, whose manifest
accepts both Linux libraries so both platforms ran the same artifact,
built with the platform in the qualified table (the measurement build's
only difference, recorded as a diff): one process, one worker, one request
at a time, the 256-token fixture, 50 warm-ups, 1,000 timed requests, CPU
provider, one intra-op and one inter-op thread, peak RSS collected by the
parent; the 19 inferred fixtures' logits twice each against the head over
the stage 2 reference embedding; the support-routing plans with the
synthetic bundle (3.13.3); and the Node binding built with `local-embed` in
the native matrix target's image, its tests and the local-embed case.
`linux-x86_64-gnu`: encoder cold setup 381.3 ms, p95 54.8 ms, p99 56.3 ms,
peak RSS 278,925,312 bytes; complete backend bundle 90,876,712 bytes, cold
setup 428.6 ms, p95 55.0 ms, p99 56.0 ms, peak RSS 267,022,336 bytes;
logits within the 3.3 bounds of the reference head (largest difference
0.0000014), bitwise repeatable in process across the fixtures and the
1,000 warm requests; plan decisions and the conformance case unchanged;
Node `local-embed` build and case pass. Every stage passes and it is the
3.13.2 reference platform, so its verdict is `pass` and
`QUALIFIED_PLATFORMS` is `[linux-x86_64-gnu]`. `linux-aarch64-gnu`:
stages 1 to 3 pass, logits agree with `linux-x86_64-gnu` (largest
difference 0.00000069, no decision change), plan decisions and the Node
build pass, but encoder p95 140.0 ms and complete-backend p95 140.3 ms
exceed 100 ms, so stage 4 and the platform refuse on this hardware; the
2026-11-02 Docker VM measurement is kept as superseded with its evidence.
`macos-aarch64` is unchanged (p95 105.4 ms). `rerecord_stage4.py` writes
the record from the uploaded evidence; the contract digest is now
`sha256:1ea76927c627c5ebfa8f39836f362f197dfd76c9fb40331dfab72691f792f4cd`.
The probe gained the x86_64 runtime digest; the record keeps the digest of
the bytes `linux-aarch64-gnu` was measured with on 2026-11-02, and of the
harness as run. `tests/feasibility_record.rs` checks the qualification,
every limit on `linux-x86_64-gnu` and the refusals elsewhere; the default
tests expect an `onnx` bundle to reach the runtime-path check on the
qualified target and `unqualified_platform` elsewhere. No limit changed.

**An `onnx` bundle's cache evidence, and declared verification
(2026-11-06, 3.13.2, 3.14.3).** `src/runtime.rs` gains
`IN_PROCESS_REPEATABILITY`, the settings under which the committed record
measured bitwise run-to-run repeatability in one process on a qualified
platform: one entry, `linux-x86_64-gnu`, with the graph's SHA-256, ONNX
Runtime 1.31.0 and the platform library's SHA-256, `ort` `2.0.0-rc.15`, the
CPU provider, optimization level `all`, one intra-op and one inter-op
thread, `f32`, and `mean_masked` pooling with `l2` normalization; and
`FEASIBILITY_RECORD`, the record's contract digest. An `onnx` bundle's
setup decides the cache after the platform check and before the runtime
path is read: `repeatability_evidence` issues `Measured` evidence bound to
the bundle's artifact only when the platform is qualified, the manifest
names the committed record and every one of those settings equals the
entry's; anywhere else, including `linux-aarch64-gnu` (whose measurements
are bitwise repeatable but whose platform is not qualified) and
`macos-aarch64`, enabling the cache stays `cache_not_equivalent`. Heads,
labels, cost and the tokenizer are not compared, since the cache key is the
post-truncation token sequence and they do not change its pooled
embedding bits. `tests/feasibility_record.rs` checks that the table holds
exactly the record's passing platforms with bitwise in-process
repeatability, that each entry's settings are the record's (probe and
complete backend), and that `FEASIBILITY_RECORD` is
`feasibility.sha256`. `tests/runtime/mod.rs` checks the decision offline
with no real graph or library: allowed for the measured settings on
`linux-x86_64-gnu` (also with other heads and cost), refused on the other
two keys and for each changed setting; through setup, an `onnx` bundle
with a cache and unmeasured settings is `cache_not_equivalent` with no
runtime on the qualified target and `unqualified_platform` elsewhere; and
this target's own decision follows the record. A real bundle with the
cache on was not run. `tests/offline.rs` asserts the Offline item's
absence of network access: no source file under `src/` names a network
API or client (`std::net`, its socket types, `tokio::net`, `hyper`,
`reqwest`, `ureq`, `curl`, `hf_hub`, or a URL), and the crate's
`Cargo.toml` declares no network client, `tokio`, `hf-hub` or download
feature, with `ort` loading dynamically; `make boundaries` still checks
the resolved graph. `## Verification` now declares the crate's default
tests, the offline test and the boundary check, and `011` is in
`make verify`.

**Closing (2026-11-06): `local-embed` on every native target, and
`implementation: complete`.** The `native` job of `.github/workflows/bindings.yml`
now also builds `rustev-node` with `--features local-embed` on each of the
seven platforms of spec 027 3.13.1, in the platform's own build environment
(the Debian bookworm image for the GNU legs, the Alpine image for the musl
legs, the runner for darwin and win32), after the prebuilt addon is
uploaded, so the published addon stays without the feature (Decision 10).
The build is compile and link only: ONNX Runtime is loaded dynamically and
is absent there. Run 42283606100 built it on `linux-x64-gnu`,
`linux-arm64-gnu`, `linux-x64-musl`, `linux-arm64-musl`, `darwin-arm64`,
`darwin-x64` and `win32-x64-msvc`. With #533 (an `onnx` bundle's cache
evidence, the offline test and `011` in `make verify`), #534 and #535 (the
service's `local-embed` feature and the service transports in the
local-embed case, 3.17.3 and 3.17.5) and this change, every Acceptance item
is met: Partial adoption (the binding builds with `local-embed` on every
native matrix target), Binding parity (the Rust API, the native binding and
both service transports byte-identical on the case) and Offline, the items
earlier paragraphs left open. `## Verification` gains the service's
`local-embed` tests and its clippy run. The facade's `rustev::local_embed`
re-export (3.17.4) is spec 031's act on admitting the crate to the release
family, not this spec's, and is not claimed here; neither is a real bundle
with the cache on, which no default test needs (3.19.3).

**2026-12-27, test only (no claim of this spec changes).** Rules no test
held are now tested. A cache entry answers each head that reads the same
text with that head's own logits, whichever asked first (3.14.2); the pooled
vector is the masked mean before normalization (3.9.2); and each manifest
bound is accepted at its limit and refused past it by its member's name
(3.4.3).

## Decisions at approval

The owner ratified in advance every spec implementing a #76 child
faithfully and completely, with "ratification of drafts 011, 022 and 023
with the decisions recorded in #68, #69 and #76" (A-21's quotation of the
work order). #69 settles the selections of 3.3; the points below were left
open and are decided by the implementer within this spec, as written.

1. **Crate and schema names.** `backends/rustev-backend-embed-linear` and
   `rustev.embed-linear/1`, as RUSTEV-003 proposed; it is a backend, not an
   integration, because it uses none of the integration-only classes.
2. **ONNX graph provenance (settled by R-43).** #69's revision has no ONNX
   file; a later revision of the same model ships an official graph with
   byte-identical weights, configuration and tokenizer (Fact 1). Under the
   owner's direction (R-43) the pinned revision moves to it, and its
   shipped `onnx/model.onnx` is bound by SHA-256 in place of an export made
   outside Rustev (3.2.2). #69's model selection is unchanged; stage 2
   still measures the graph against the reference implementation.
3. **Numerical criterion.** #69's absolute and relative limits are combined
   as "either holds", the usual closeness test; requiring both would fail
   any logit near zero on rounding alone.
4. **No `rank`.** The backend offers `classify`, `proposition` and
   `rubric` only (RUSTEV-003, R-28's composed `rank`); C2 (#67) may later
   name it as a pointwise scorer through its own spec.
5. **Linux arm64.** #69 adds `linux-aarch64-gnu` to RUSTEV-002's two
   platforms; it is qualified independently like the others.
6. **Dynamic loading is not plugin loading.** One runtime library, fixed
   by digest in the identity, at a host-given absolute path, with no
   discovery or extension point, is an explicit native dependency of one
   backend; D-06 forbids loading extension code, which nothing here does.
7. **Verification before load.** The library and every bundle file are
   hashed before use and the graph is loaded from memory; the residual
   race on the library path is stated (3.6.5), not hidden.
8. **Tokenizer.** The pinned `tokenizers` crate, without `http`, loading
   the bundle's `tokenizer.json`; its version is identity. A hand-written
   WordPiece would add an unverified reimplementation.
9. **Truncation** is declared per manifest (`refuse` or `truncate_end`),
   never silent, matching spec 002's existing input-excess vocabulary.
10. **Prebuilt Node packages without the feature.** "Hosts that do not want
    ONNX Runtime do not pay for it" (#69); the default packages stay as
    spec 027 defines them, and the feature is a source build until a
    later change adds feature-bearing packages under spec 031.
11. **Embedding cache placement.** Inside the backend, keyed by artifact,
    principal and input digest (#69's "keyed by artifact identity and
    input digest", plus the principal because spec 017 I-1 forbids
    crossing scopes), and gated on measured bitwise equivalence so it
    cannot change a supplied value.
12. **Charges.** Local quota units per call and per token, observed at
    handoff; a cache hit is charged the per-call part only.
13. **Cancellation through termination.** The pinned `ort` run
    termination is requested; `stopped` only when the run is seen to end.
14. **One session shared by workers**, which keeps memory within the 3.3
    bound; thread counts are identity because they can change numerics.
15. **Reference platform** for cross-platform comparison is
    `linux-x86_64-gnu`.
16. **Head arithmetic in f64** over exact f32 conversions in index order,
    so the head adds no platform variation beyond the embedding.
17. **No batch capability** now; spec 017 governs adding one.
18. **Acquisition and local inference for the feasibility record (settled
    by R-43).** The owner authorized it on 2026-10-17: "for spec 011 I
    authorize downloading the pinned public checkpoint and an ONNX Runtime
    library, and running local CPU inference on synthetic texts with no
    spend". Feasibility stages 1 to 4 may download the pinned public
    checkpoint files and an ONNX Runtime library and run local CPU
    inference on synthetic texts (3.2.4). No spend, no provider call, no
    real-user data, and no publication or redistribution of any
    downloaded byte. Everything that needs no real artifact (manifest,
    verification, synthetic encoder, cache, bindings, boundaries) may
    proceed independently.
19. **The gate amendment (A-73).** The owner decided on 2026-11-01 that
    the Node binding's `local-embed` build counts toward qualifying a
    platform (3.2.3, 3.6.3) rather than toward stage 3 and the dependency
    gate: the build needs the backend, the backend needs the inference
    dependencies, and the gate admitted them only after the build, so no
    platform could ever pass. Stage 3 keeps every other linking check. The
    same decision limits `unqualified_platform` to `onnx` bundles (3.6.3):
    a synthetic bundle loads no runtime, so the platform table says
    nothing about it. The 100 ms p95 threshold of stage 4 is unchanged.
