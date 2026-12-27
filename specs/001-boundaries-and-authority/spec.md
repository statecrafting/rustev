---
id: "001-boundaries-and-authority"
title: "Ecosystem boundaries, proposals versus authority, and product principles"
status: approved
implementation: complete
created: "2026-09-23"
summary: >
  What Rustev owns and refuses to own within the ecosystem (spec-spine,
  Aicortex, Rahi, statecraft-cli, applications), the rule that Rustev produces
  proposals and never grants, the provenance classes of Rustev outputs, the
  dependency layout that keeps contracts transport-neutral and the core free of
  integrations, and the product principles that are the constitution's
  principles VI onward. Owns the workspace manifest, the Makefile and the
  boundary check that enforces the dependency rules.
establishes:
  - "docs/design/001-decision-engine-architecture.md"
  - { kind: section, file: "standards/spec/constitution.md", anchor: "vi-onward-the-principles-of-the-system-you-are-specifying" }
  - "Cargo.toml"
  - "Cargo.lock"
  - "Makefile"
  - { kind: directory, path: "scripts/acceptance/" }
  - { kind: directory, path: "scripts/landing/" }
  - { kind: directory, path: "tools/rustev-boundaries/" }
depends_on:
  - "000-bootstrap"
---

# 001: Ecosystem boundaries, proposals versus authority, and product principles

Rationale: `docs/design/001-decision-engine-architecture.md` sections 1 to 5,
12 to 15. This spec is the normative subset; the design and the discussion
archive are not.

## 1. Purpose

Fix Rustev's responsibilities and non-responsibilities so every later spec can
be judged against them; fix the rule that makes a decision engine safe to
embed; and make the dependency rules mechanically checked rather than
remembered.

## 2. Territory

- The constitution section `VI onward`, whose principles are section 3.6.
- The design document it normalizes.
- The workspace manifest `Cargo.toml` and its lockfile `Cargo.lock`, the
  `Makefile`, and the boundary check `tools/rustev-boundaries/` (a
  `publish = false` workspace member).
- The delivery tooling `scripts/acceptance/` (the CI acceptance partition) and
  `scripts/landing/` (the read-only landing report). Neither is product code. A spec that adds a crate directory
  extends `Cargo.toml` and `Makefile` with an `extends` edge and claims its
  own directory.

## 3. Behavior

### 3.1 Responsibilities

| Component | Owns |
|---|---|
| spec-spine | Governance semantics and contract identity. |
| Rustev | Decision computation and selection policy: validated inputs, exact computation, semantic steps behind capability contracts, selection policy, bounded execution, evidence emission, evaluation machinery. |
| Aicortex | Attributed knowledge and its lifecycle. |
| Rahi | Optional operational infrastructure and enforcement. |
| statecraft-cli | Development governance and independent acceptance. |
| Applications | Authorization, action execution, and domain-specific policy. |

Rustev does not own a knowledge store, authentication or identity, authority
policy, action execution, arbitrary agent workflows, or hosting. Rustev is
usable without any of the other ecosystem projects.

### 3.2 Proposals, never grants

1. A Rustev output is a proposal or an unresolved outcome. No Rustev crate
   defines an authorization type (`Permitted`, `Grant` or an equivalent) or
   presents any output as authorization. What an application's executor
   accepts is the application's decision (4 below).
2. Before any effect, the application validates the requested action, resource,
   parameters, principal, scope and current revision against its own authority
   policy. Rustev supplies none of these as trusted facts.
3. Model output cannot create or broaden permissions. A judgment may cause the
   application to choose a narrower disposition (act, confirm, escalate,
   refuse) within what its authority policy permits; no judgment value,
   however confident, enlarges it.
4. Limitation, stated rather than hidden: keeping `Judgment` out of an
   authority function's signature is a design restriction on Rustev-supplied
   interfaces. It does not prove that a model-derived value was not copied
   into another input the application treats as a trusted fact. Rustev's
   mitigation is provenance: every input carries a provenance class and every
   step value and judgment a derivation class (3.3), so an application can
   refuse model-derived values as authority inputs. Enforcing that refusal is
   the application's obligation.
5. An optional executor interface, if ever supplied, is generic over an
   authorization type the application owns (`ActionExecutor<A, Auth>`), and
   Rustev never constructs an `Auth`. It is not part of increment 1.

### 3.3 Provenance of Rustev outputs

1. Every step value and every judgment carries a derivation class:
   - `exact-derived`: computed only by exact operators from inputs none of
     whose provenance class is `model-derived`;
   - `model-derived`: produced by a semantic backend;
   - `mixed-derived`: computed from at least one model-derived value and at
     least one exact-derived value, or by an exact operator over a
     model-derived input.
2. Every step value and judgment retains its lineage: the input fields and
   steps it was computed from.
3. A decision Rustev produced is evidence that the system produced that
   decision, under the recorded plan and inputs. It is not independent evidence
   that an underlying preference or factual claim is true, and no Rustev
   component admits it as such.

### 3.4 Dependency layout

1. `rustev-contract` and `rustev-core` depend on no crate of Aicortex, Rahi or
   statecraft-cli, no HTTP client or server stack, and no async runtime
   executor, directly or transitively.
2. Only crates under `integrations/` may depend on Aicortex, Rahi,
   statecraft-cli or an HTTP stack. HTTP clients and servers, including the
   future remote adapter's, live under `integrations/`.
3. Transport-neutral backend contracts (the seam traits in `rustev-core`, the
   remote protocol messages in `rustev-contract`) are separate from any
   network implementation of them.
4. No crate depends on a crate under `integrations/`.
5. `rustev-contract` depends on no other workspace crate; `rustev-core`
   depends on no workspace crate other than `rustev-contract`. An outside
   project reads every Rustev record and report by depending on
   `rustev-contract` alone.

### 3.5 The boundary check

`tools/rustev-boundaries` reads `cargo metadata` for the workspace and exits
non-zero naming each violation of 3.4.1, 3.4.2, 3.4.4 and 3.4.5. Rule 3.4.3
(contracts kept apart from network code) is not visible in dependency metadata
beyond 3.4.2 and is held in review. `make boundaries` runs it and `make
code` includes it. Its rules are unit-tested against synthetic metadata,
including one violating case per rule.

`cargo metadata` resolves features once for the whole workspace, so one
member's dependencies can switch on an optional edge of a shared crate
that another member's own build never takes. A transitive violation (3.4.1
reached through a dependency, and spec 027 3.14.3 for the WebAssembly
binding) therefore stands only when the crate's own resolution confirms
it: `cargo tree -p <crate> -e normal,build --locked`, for every target
(`--target all`), or for `wasm32-unknown-unknown` for the WebAssembly
binding, also lists a package the violated rule forbids. The check prints
how many paths it dismissed this way. It fails closed: when the crate's
own graph cannot be read (`cargo tree` cannot run or exits non-zero), the
violation stands. A violation of a declared edge (3.4.1 direct, 3.4.2,
3.4.4, 3.4.5) needs no confirmation. The confirmation rule is unit-tested
with its negative control (R-45).

Forbidden families are matched by package name: `aicortex*`, `rahi*`,
`statecraft*`, `spec-spine*`; HTTP stacks `hyper`, `reqwest`, `axum`,
`actix-web`, `warp`, `tonic`, `ureq`, `isahc`, `surf`, `h2`, `http`; async
executors `tokio`, `async-std`, `smol`, `futures-executor`, `async-executor`.
The list is a conservative denylist, not a proof of absence of I/O; adding a
family is a change to this spec.

### 3.6 Product principles (constitution VI onward)

The constitution carries the text. In summary:

- VI. Proposals, never grants.
- VII. Values carry their semantics.
- VIII. Unresolved is an answer.
- IX. Capabilities are disclosed, not assumed.
- X. Every decision is identified, attributed and evidenced.
- XI. Measured, not asserted.
- XII. Partial adoption.
- XIII. Determinism is scoped.

### 3.7 Partial adoption obligations

Each row of the design's section 3.3 table becomes a build that passes without
the omitted crates, owned by the spec of the increment that first makes it
possible. Increment 1 makes one row possible: `rustev-contract` builds and is
usable with no other workspace crate (3.4.5). The boundary check enforces the
rule here; the build of the crate alone is spec `002`'s acceptance, because
002 creates the crate.

## 4. Out of scope

Crate-level behavior (spec `002` onward). The choice of semantic backend.
Aicortex's, Rahi's and statecraft-cli's own contracts, and any claim about
their readiness.

## 5. Observable negative cases

| Case | Expected |
|---|---|
| A crate outside `integrations/` gains a dependency on an `aicortex*`, `rahi*` or `statecraft*` package | The boundary check exits non-zero naming the edge. |
| `rustev-core` or `rustev-contract` gains `tokio` or `reqwest`, even transitively | The boundary check exits non-zero naming the path. |
| Any crate depends on a crate under `integrations/` | The boundary check exits non-zero. |
| `rustev-contract` depends on `rustev-core` | The boundary check exits non-zero. |
| A Rustev crate defines a `Permitted` authorization type | Refused in review; no such type exists (checked by `grep` in acceptance). |
| A judgment is written as a user-preference claim | Refused in review; only observations carrying their derivation class are proposed. |

## Acceptance

- The boundary check passes on the workspace, and each rule has a unit test
  with a violating synthetic workspace that fails (negative control).
- No source file under `crates/` or `tools/` declares a type named
  `Permitted` or `Grant`.
- `make gate` passes.

## Verification

```verify:cli
# 3.4, 3.5: rule unit tests, each with a violating fixture.
cargo test -p rustev-boundaries --locked
# 3.4 on the real workspace.
cargo run -p rustev-boundaries --locked --quiet
# 3.2.1: no Rustev-owned authorization type in any Rust source that exists.
sh -c 'for d in crates tools; do [ -d "$d" ] || continue; if grep -rnE "(struct|enum|trait|type)[[:space:]]+(Permitted|Grant)([^A-Za-z0-9_]|$)" "$d"; then exit 1; fi; done'
```

## Implementation record

- 2026-10-27: `make landing-status` caps stack depth per chain. A PR's
  depth is the number of unmerged PRs beneath it; the cap is 1 by default
  and 2 for the 037, 038 and 039 chains (the owner's 2026-10-26 choice), and
  the report prints both. The single cap of 2 it replaces let every chain
  run two PRs above its base. Over the 217 PRs merged from 2026-10-19 to
  2026-10-27, a stacked PR landed about 1.2 hours after its base at depth 1
  or 2 alike, while AI reviews per PR rose from 5.8 at depth 1 to 7.8 at
  depth 2 and 10.7 at depth 3 or more.
- 2026-10-24: `make landing-status` orders each action class by cost of
  delay (1, plus the specs a spec unblocks, plus its place in the owner's
  release order: 031 4, 034 3, 035 and 036 2), then by age. It lists the
  approved specs being built with their open PRs, most costly first, and
  marks one in progress with no open PR as stalled. It caps speculative work
  (at most 4 stacked PRs and stacks 2 deep): past the cap it names the PRs
  to land before anything new is opened on a stack. It also counts PRs
  failing only the AI review, which usually means the reviewer is failing.
- 2026-10-24: `make landing-status` reads the default branch's merge queue.
  A pull request in the queue is `merging` with its position and state, or
  `fix` when its merge group failed, instead of "enable auto-merge" (GitHub
  reports no auto-merge request for a queued pull request).
- 2026-10-24: CI caches are restored on every run and saved only by a push
  to main in every hand-owned workflow (`verify.yml`, `boundaries.yml`, and
  spec 027's `bindings.yml` and spec 031's `release-checks.yml`, which no
  claim of theirs covers). Measured over 25 runs: saves from merge-queue and
  pull-request branches, which nothing else can read, kept main's entries
  evicted (`code` restored 1 time in 19, verify 20 in 76). Before saving,
  workspace crates' artifacts are dropped (Cargo rebuilds them after any
  checkout), the MSRV job keeps only registry and git (its target was 4 GB),
  and verify restores the preflight job's spec-spine binary instead of
  racing four saves of its own.
- 2026-11-02: `verify.yml`'s acceptance groups first remove preinstalled
  toolchains no group uses (dotnet, Android, GHC, CodeQL) and record `df`
  before and after: "Disk quota exceeded" failed merge-queue entries that
  day. `scripts/acceptance/affected.py` answers whether a pull request
  changes a job's inputs (named workspace packages and their path
  dependencies, given prefixes, the workspace-wide files); any doubt answers
  yes. Spec 027's `bindings.yml` and spec 031's `release-checks.yml` use it
  on a pull request's own run only; the merge queue and every push to
  `main` still run every job.
- 2026-10-27: 040 moves from `integrations-core` (34 minutes measured) to
  `integrations-base` (17), about 25 minutes each. Same commands, every
  spec still exactly once.
- 2026-10-27: a pull request's own CI run checks the acceptance partition
  but runs no acceptance group; the merge-queue entry, which tests the
  change against the latest `main`, and every push to `main` run all of
  them, so nothing reaches `main` unverified. The label
  `statecraft:stacked-ci` runs the groups on a pull request. A pull
  request's run is about 25 minutes shorter; a defect only acceptance
  finds now ejects the queue entry instead of failing the pull request.
- 2026-10-27: `integrations-core` reached the acceptance job's 45-minute
  limit once 037 joined it, so 002, 010, 012, 015, 017, 019, 020 and 033
  move to a fifth group, `integrations-base` (about 22 minutes each). Same
  commands, every spec still exactly once.
- 2026-10-23: CI acceptance groups rebalanced on measured per-spec time
  (eight runs): spec 004 alone took about 24 of the `evaluation` group's
  36 minutes, so 004 runs alone and 023 and 029 join `runtime-evidence` and
  `cli-backends`; 019 and 020 move to `integrations-core`. Same four groups,
  same commands, every spec still exactly once.
- 2026-10-23: `make landing-status` (`scripts/landing/status.py`) orders the
  open pull requests by what they unblock and names the next action for each:
  retarget, owner approval with its reason, failed checks, update, enable
  auto-merge, or waiting for a parent. It also reports delivery measures
  (approval wait, oldest blocked PR, merges to main versus intermediate
  branches, specs complete on main, release rehearsals). Read-only except
  `--cancel-superseded`, which cancels pull-request runs waiting on the
  exception Environment for a head no open pull request still has.

- 2026-10-22: Spec 023's repository-local synthetic refusal acceptance joins
  `VERIFIED_SPECS` and the `evaluation` group in `scripts/acceptance/verify.py`
  beside spec 004. This adds no real-data qualification claim.
- 2026-10-22: CI declared acceptance runs in four isolated groups of whole
  specs. A checked partition covers the Makefile `VERIFIED_SPECS` list exactly
  once; all groups must succeed. Local `make verify` still runs the full list.
  Per-spec elapsed times are recorded to support measured rebalancing.
  Verification commands and mutation checks are unchanged.

- The boundary check, the workspace manifest and the Makefile targets
  (`boundaries`, `verify`, coverage in `gate`) landed with this spec marked
  `complete`. Ownership coverage (`require_ownership`, `governed_scope`) is
  enabled in `spec-spine.toml` in the same change.

## Decision history

- 2026-09-23: approved by the owner with bounded corrections (authority as
  proposals with a stated limitation, derivation classes, dependency layout
  with network implementations under `integrations/`, ownership of workspace
  machinery). Recorded in `docs/decisions/00-founding-decisions.md` as A-01.
- 2026-09-23: the owner closed O-01 (R-07). Principle XIII's closing
  sentence, in the constitution section this spec claims, now records that
  reading instead of the pending question. No principle changed.
- 2026-10-16: R-35. The design document this spec owns refers to the
  downstream host generically ("the host application"). Editorial only; no
  principle, boundary or check changed.
- 2026-10-16: RUSTEV-004. `README.md`, the design document this spec claims
  and `docs/backlog.md` were reconciled with the governed specs and tracking
  issue #76: status notes added to the design, backlog states point at their
  owning specs or #76 children. Editorial only; no principle, boundary or
  check changed.
- 2026-10-21: R-45. 3.5 amended: a transitive violation found in the
  workspace-wide `cargo metadata` resolution stands only when the crate's
  own `cargo tree -p` resolution confirms it, and it stands when that graph
  cannot be read. Found while adding `rustev-rahi` (spec 010): Rahi's graph
  switches on `crypto-common`'s optional `rand_core` edge, and the
  unconfirmed checker reported seven paths ending `rand_core -> getrandom`
  (and `js-sys`) for the pure crates and the bindings that none of their
  own builds hold. Approved by the owner on 2026-10-21.
- 2026-11-04 (build only, no claim of this spec changes): the workspace
  `Cargo.toml` gives dependencies no debug data in dev and test builds
  (`[profile.dev.package."*"] debug = false`); the workspace's own crates
  keep the profile's setting. Full runner disks ("No space left on device",
  and `ld` ending on SIGBUS) failed `code`, `verify` and `msrv` jobs from
  2026-11-02 to 11-04. Release and WebAssembly profiles are unchanged.
- 2026-11-04 (build only, no claim of this spec changes): `Cargo.lock`
  records `rustev-conformance`'s new path dependencies on `rustev-eval`
  and `rustev-surface`, so the conformance suite's capture cases assemble
  and replay bundles (spec 063 increment 1). No external crate is added; `make boundaries` is unchanged.

- 2026-11-04 (build only, no claim of this spec changes): the acceptance
  partition (`scripts/acceptance/verify.py`) records free disk before each
  spec and, below 20 GiB (`ACCEPTANCE_DISK_FLOOR_GIB`), drops incremental
  artifacts and then, if still below, runs `cargo clean`. The
  integrations-base group ran out of disk with 41 GB free after the
  workflow's cleanup, because its specs build into one growing target
  directory. Commands, groups and results are unchanged.

- 2026-11-05 (CI only, no claim of this spec changes): the owner decided
  that a change is tested in full once, in the merge queue. A pull
  request's own run already left the acceptance groups to the queue; the
  four declared extra workflows (`boundaries.yml`, `verify.yml`,
  `bindings.yml`, `release-checks.yml`) now also declare the boolean
  `workflow_call` input `post_merge` that profile revision 24
  (statecraft-cli spec 067) passes on a push to `main`. With it, `verify`,
  `bindings` and `release-checks` run on a push only when `Cargo.lock` or
  `rust-toolchain.toml` changed (their caches' keys), and `boundaries`
  skips its check when its cache hits. Until the profile passes the input
  it defaults to false and nothing changes on a push. The label
  `statecraft:stacked-ci` still runs everything on a pull request.

- 2026-11-05 (CI only, no claim of this spec changes): with the runner
  limit raised to 500 jobs, the acceptance groups over 25 minutes split in
  two on that day's measured per-spec seconds: `cli-backends` (006, 014,
  041) and `cli-repeat` (001, 005, 029, 061), `integrations-base` (002,
  010, 033, 038, 040, 042) and `integrations-remote` (012, 015, 017, 019,
  020, 030, 059), `integrations-core` (021, 036, 037, 045) and
  `integrations-plans` (022, 031, 034, 035). Each group is at most about 21
  minutes against 39 before. Commands and results are unchanged.

- 2026-12-03 (CI only, no claim of this spec changes): the `selection`
  acceptance group (029, 061, 064, 065, 072, 074) ran 38 to 41 minutes on
  seven merge-queue runs of 2026-11-25 to 2026-12-02 and was cancelled at
  the job's 45-minute limit on an eighth (run 46848984126, #611's first
  queue entry), which ejected the entry. Nothing hung: in that run every
  command took about 25% longer than in the retry (46857085900, 41
  minutes), and the limit fell in spec 074's mutation seeds. The seeds,
  which rebuild after each one-line edit, are about 80% of the group
  (1,885 of 2,351 seconds in the retry). 061, 064 and 065 move to a new
  group, `selection-clauses`; 029, 072 and 074 stay in `selection`. On
  the retry's per-spec seconds each group runs about 20 minutes of
  commands (1,158 and 1,192 seconds) after about 3 minutes of setup. The
  new group restores no dependency cache until a push to `main` that
  changes `Cargo.lock` or the toolchain saves one. Commands and results
  are unchanged, and every spec still runs exactly once. The same limit
  ejected #613, a lockfile change, on 2026-12-03 (run 47051600424,
  `selection` cancelled at 45 minutes, every other job green).
- 2026-12-25 (CI only, no claim of this spec changes): the `evaluation`
  acceptance group (004 alone) ran 24 to 33 minutes on four merge-queue
  runs of that day and was cancelled at the job's 45-minute limit on a fifth
  (run 51795106075, #680's first queue entry), which ejected the entry.
  Nothing hung: that runner was slower throughout. Spec 004's mutation seeds
  are about 85% of the group's commands (1,212 of 1,448 seconds in run
  51748646397), so its unfiltered seed run splits into two parts, run by
  `evaluation` and `evaluation-2`. Each group runs all of 004's other
  commands, about 4 minutes, and one half of the seeds. The partition check
  refuses a split spec unless every part runs exactly once, and a local
  `make verify` still runs every seed. `evaluation-2` restores no dependency
  cache until a push to `main` that changes `Cargo.lock` or the toolchain
  saves one. Commands, seeds and verdict rules are unchanged.
- 2026-12-22: A-100. The design document this spec owns lists spec `025` as
  retired. Editorial only; no principle, boundary or check changed.
- 2026-12-23: the design document's status notes and `docs/backlog.md` were
  reconciled again with the governed specs, 011, 017, 019 to 023, 026 and 044
  among them. Editorial only; no principle, boundary or check changed.

- 2026-12-26, test only (no claim of this spec changes). Rules no test held
  are now tested. `tools/rustev-boundaries/tests/rules.rs` checks every
  family name of 3.5, written out, against 3.4.1 and 3.4.2, and reads the
  Rust sources of all five crate directories for a type 3.2.1 forbids (the
  acceptance `grep` reads two). `tests/command.rs` runs the command itself:
  its exit status, the violations it names, the graph it asks `cargo tree`
  for, the count of dismissed paths, and that a violation stands when that
  graph cannot be read. Dropping a listed family, dismissing on an
  unreadable graph or exiting zero each failed a new test.
- 2026-12-26, test only (no claim of this spec changes). The shared transport
  table gained a package's dev-dependency on a crate under `integrations/`,
  which is refused (spec 016, section 4).

## Profile upgrade record (2026-10-02)

The Statecraft github-actions-rust profile moves to revision 13 before the
spec-spine pin moves to 0.28.0. This bridge keeps the exact 0.26.0 pin while
CI adopts the regular-file commit walk and repository-local `.bin` installer.
Existing required reusable jobs remain declared in the profile parameters.
Local installation derives the version from `spec-spine.toml`.

## Engine upgrade record (2026-10-02)

After the revision 13 bridge, the repository exact pin moves to spec-spine
0.28.0. The registry and index are regenerated with the pinned engine,
including the committed codebase-index input manifest. The CI profile and
required reusable jobs remain revision 13.

## Profile and engine upgrade record (2026-11-05)

The owner decided on 2026-11-05 to adopt the github-actions-rust profile at
revision 26, upgrading from revision 20. The spec-spine pin moves to 0.32.0
in the same change, because revision 26 requires it. The registry and index
are regenerated with the pinned engine. What changes for rustev:

- Revision 22 adds the required `supply-chain` job, which runs `cargo deny
  --locked check all` against a root `deny.toml`. That file is the workspace
  policy, adopted with the owner's decision of the same date:
  - Five advisories are ignored with reasons, to be revisited by 2027-02-05.
    None reaches a release-set crate.
  - Zlib, BSL-1.0 and MPL-2.0 licenses are allowed.
  - The Aicortex git source is allowed.
  - Duplicate versions warn instead of failing.
  - Path wildcards are allowed.

  The release family's stricter policy, `tools/rustev-release/deny.toml`
  (spec 021 3.6), is unchanged.
- Revision 22 also adds the required `workflow-lint` job (zizmor and
  actionlint over every workflow). To pass it, rustev's own workflows
  (`bindings.yml`, `boundaries.yml`, `qualify.yml`, `release.yml`,
  `release-checks.yml` and `verify.yml`) change in three ways, none of which
  changes what they check or publish. The repository is public, so tags
  still fetch without credentials.
  - Every checkout sets `persist-credentials: false`.
  - The release jobs' `setup-node` keeps no dependency cache.
  - Two pinned npm installs, and the two local reusable-workflow calls,
    carry inline zizmor ignores, as the managed workflow's calls do.
- Revision 23 delivers the managed review guide `.statecraft/REVIEW.md`.
- Revision 24 (statecraft-cli spec 067): with the merge queue required, a
  push to `main` runs only the cache saves and `ci-gate`. That `ci-gate`
  admits the push by the queue run at the same commit. The declared extra
  workflows receive `post_merge` (this spec's record entry of this date).
  A release tag still requires `ci-gate` success on its commit (spec 058),
  so the time from merge to release shrinks by one full CI run.
- Revision 25: `ci.code.free_disk` is set, so the managed `code` job frees
  runner disk before the build.
- Revision 26 (statecraft-cli spec 068): AI review findings carry a
  severity, and answered low-severity findings need no exception.

## Supply-chain advisory record (2026-11-09)

RUSTSEC-2026-0459, published on 2026-11-09, made the `supply-chain` job
fail on every pull request: the SQLite bundled in `libsqlite3-sys` 0.38.2
is older than 3.54.0. It reaches only `rustev-aicortex` and `rustev-rahi`,
through `rusqlite` 0.40, `hiqlite-patched` and `rahi-store`, and the newest
`hiqlite-patched` still requires `rusqlite` 0.40. The owner accepted it as
an ignore entry in the workspace `deny.toml` (A-91, #583), with a reason
and a revisit date of 2027-02-05; the release family's policy is
unchanged, and no release-set crate reaches the crate. The entry is
removed when a `hiqlite-patched` on `rusqlite` 0.41 can be adopted.

## Supply-chain advisory record (2026-11-24)

Four advisories published after 2026-11-11 made the `supply-chain` job
fail on every pull request. RUSTSEC-2026-0592 (`url`) and
RUSTSEC-2026-0486 (`rustix`) are fixed by `url` 2.5.9 and `rustix` 1.1.6
(#600). RUSTSEC-2026-0543 (`chrono`) and RUSTSEC-2026-0555 (`chrono-tz`)
are unmaintained notices with no safe upgrade; both reach only
`rustev-aicortex` and `rustev-rahi`, through `aicortex-claims`,
`hiqlite-patched`, `openraft`, `cron` and `rusqlite`. The owner accepted
them as ignore entries in the workspace `deny.toml` (A-93, #600), with a
reason and a revisit date of 2027-02-05; the release family's policy is
unchanged, and no release-set crate reaches either crate.

## Supply-chain advisory record (2026-12-01)

RUSTSEC-2026-0620 (`curve25519-dalek`, an arithmetic bug in the AVX-512
backend, patched in 5.1.0) made the `supply-chain` job fail on every pull
request (seen on #609). The tree holds one copy, 5.0.0, under
`ed25519-dalek` 3.0.0, reached only through the chassis crates of
`rustev-aicortex` and `rustev-rahi`. The lockfile moves it to 5.1.0, the
patched release. No manifest and no `deny.toml` entry changes: the advisory
is fixed, not accepted.

## Supply-chain yank record (2026-12-03)

`pin-project-lite` 0.2.17 was yanked on 2026-12-02 with every earlier
0.2 release, when 0.2.19 fixed parsing bugs that let a pinned type break
the drop guarantee (upstream changelog, issue 100). cargo-deny refuses a
yanked crate, so the `supply-chain` job failed on every pull request
(seen on #612). The tree holds one copy, reached through tokio by
`rustev-runtime` and the crates above it and through the HTTP stacks of
the integrations. The lockfile moves it to 0.2.19, published from the
upstream repository by trusted publishing. No manifest and no `deny.toml`
entry changes; a consumer of the published crates resolves its own copy.

## Supply-chain advisory record (2026-12-08)

RUSTSEC-2026-0649 (deserializing `RawValue` from a map skips JSON
validation), RUSTSEC-2026-0650 (parsing a `Value` from untrusted input can
overflow the stack) and RUSTSEC-2026-0659 (a `bool` map key can produce a
non-UTF-8 error message), all in `serde_json` and fixed in 1.0.157, made the
`supply-chain` job fail on every pull request (seen on #617). The lockfile
moves `serde_json` from 1.0.151 to 1.0.157, its one copy in the tree. No
manifest and no `deny.toml` entry changes: the advisories are fixed, not
accepted.

## Supply-chain record (2026-12-09)

`serde`, `serde_core` and `serde_derive` 1.0.229 were yanked, which made the
`supply-chain` job fail on every pull request (seen on #624). The lockfile
moves all three to 1.0.230, the next release. No manifest and no `deny.toml`
entry changes.

## Tool installation record (2026-12-25)

Check tools are installed fresh instead of restored from a cache, as
hardening. The `semver` job of `release-checks.yml` builds cargo-semver-checks
and wasm-bindgen, and the `wasm` job of `bindings.yml` builds wasm-bindgen and
wasm-opt, each at its exact pin and from its own lockfile, before the job
restores its cargo cache. The cargo registry, git and `target` caches stay as
they were. The cost is about five minutes in each of the two jobs.
