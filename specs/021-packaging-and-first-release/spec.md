---
id: "021-packaging-and-first-release"
title: "Packaging and first public release"
status: approved
implementation: complete
created: "2026-09-26"
summary: >
  Defines the intended first public Rustev crate family, its lockstep pre-1.0
  version policy, registry contents and features, internal dependency pins,
  license and dependency audit, reproducible package checks, signed release
  identity, publication journal, and fresh registry-only consumer proof.
  Candidate construction, owner publication authorization, registry upload,
  public availability, and consumer qualification are distinct lifecycle
  states. Approval authorizes candidate implementation only: no crate is
  publishable yet and no release, tag, upload, name reservation, or
  availability claim is authorized or made.
amends:
  - "006-cli-surface"
  - "007-support-routing-package"
extends:
  - { spec: "001-boundaries-and-authority", unit: { kind: file, path: "Cargo.toml" }, nature: amending }
  - { spec: "001-boundaries-and-authority", unit: { kind: file, path: "Cargo.lock" }, nature: amending }
  - { spec: "001-boundaries-and-authority", unit: { kind: file, path: "Makefile" }, nature: additive }
  - { spec: "002-decision-contract-and-pure-core", unit: { kind: file, path: "crates/rustev-contract/Cargo.toml" }, nature: amending }
  - { spec: "002-decision-contract-and-pure-core", unit: { kind: file, path: "crates/rustev-core/Cargo.toml" }, nature: amending }
  - { spec: "003-runtime-execution-and-evidence", unit: { kind: file, path: "crates/rustev-runtime/Cargo.toml" }, nature: amending }
  - { spec: "004-evaluation-and-replay", unit: { kind: file, path: "crates/rustev-eval/Cargo.toml" }, nature: amending }
  - { spec: "005-reference-backends", unit: { kind: file, path: "backends/rustev-backend-rules/Cargo.toml" }, nature: amending }
  - { spec: "006-cli-surface", unit: { kind: file, path: "crates/rustev-cli/Cargo.toml" }, nature: amending }
  - { spec: "007-support-routing-package", unit: { kind: file, path: "packages/rustev-pkg-support-routing/Cargo.toml" }, nature: amending }
  - { spec: "009-remote-adapter-protocol", unit: { kind: file, path: "integrations/rustev-remote-http/Cargo.toml" }, nature: amending }
  # Each archive's license text (3.3): a link to the root LICENSE.
  - { spec: "002-decision-contract-and-pure-core", unit: { kind: file, path: "crates/rustev-contract/LICENSE" }, nature: additive }
  - { spec: "002-decision-contract-and-pure-core", unit: { kind: file, path: "crates/rustev-core/LICENSE" }, nature: additive }
  - { spec: "003-runtime-execution-and-evidence", unit: { kind: file, path: "crates/rustev-runtime/LICENSE" }, nature: additive }
  - { spec: "004-evaluation-and-replay", unit: { kind: file, path: "crates/rustev-eval/LICENSE" }, nature: additive }
  - { spec: "005-reference-backends", unit: { kind: file, path: "backends/rustev-backend-rules/LICENSE" }, nature: additive }
  - { spec: "006-cli-surface", unit: { kind: file, path: "crates/rustev-cli/LICENSE" }, nature: additive }
  - { spec: "007-support-routing-package", unit: { kind: file, path: "packages/rustev-pkg-support-routing/LICENSE" }, nature: additive }
  - { spec: "009-remote-adapter-protocol", unit: { kind: file, path: "integrations/rustev-remote-http/LICENSE" }, nature: additive }
  # The release tool spec 031 plans; this spec's candidate machinery lives
  # there (031, 2.2).
  - { spec: "031-public-api-and-release-family", unit: { kind: directory, path: "tools/rustev-release/" }, nature: additive }
  # 021 in exactly one acceptance group at completion (scripts/acceptance/verify.py).
  - { spec: "001-boundaries-and-authority", unit: { kind: directory, path: "scripts/acceptance/" }, nature: additive }
depends_on:
  - "001-boundaries-and-authority"
  - "002-decision-contract-and-pure-core"
  - "003-runtime-execution-and-evidence"
  - "004-evaluation-and-replay"
  - "005-reference-backends"
  - "006-cli-surface"
  - "007-support-routing-package"
  - "009-remote-adapter-protocol"
references:
  - { unit: { kind: file, path: "README.md" }, role: context }
  - { unit: { kind: file, path: "LICENSE" }, role: context }
  - { unit: { kind: file, path: "docs/backlog.md" }, role: context }
obligations:
  - id: "I-1"
    kind: invariant
    text: "A passing package check, a signed candidate, an approved release spec, an uploaded crate, a visible registry version and a qualified fresh consumer are distinct states and none is reported as another."
    anchor: "3-1-lifecycle-and-authority"
  - id: "I-2"
    kind: invariant
    text: "Every published Rustev dependency resolves from the public registry at an exact family version; no released package or qualification uses a path, Git, patch, alternate registry or unpublished workspace crate."
    anchor: "3-4-manifests-and-dependency-closure"
  - id: "I-3"
    kind: invariant
    text: "A release identity is one exact commit, signed tag, artifact manifest and immutable registry checksum set; an ambiguous or partial publication is never rerun as though nothing happened."
    anchor: "3-8-signed-release-identity-and-artifacts"
  - id: "I-4"
    kind: invariant
    text: "Publication requires a fresh explicit owner instruction naming the version, exact candidate commit, registry and package set after all candidate evidence passes."
    anchor: "3-9-publication-procedure-and-failure"
---

# 021: Packaging and first public release

Approved (A-20, 2026-09-26) as its own reviewable change before any code
(R-16); candidate implementation is pending. Approval does not reserve a name,
create or push a tag, publish a crate, create a hosted release, use a registry
credential, or claim that a consumer can obtain Rustev. The current `0.1.0`
and `publish = false` manifests remain unreleased source identities.

The paragraph above is the approval-time statement. Implementation is
complete (2026-11-03): see the Implementation record's acceptance audit.

## 1. Purpose

Make the first release a reproducible, reviewable product-family operation
rather than a sequence of local `cargo publish` commands. Define exactly what
ships, why each crate is in the family, how the graph is packaged without
workspace paths, which evidence precedes an owner publication act, and what
fresh evidence is required before saying the release is accessible.

This spec amends the CLI and support-package exclusions of publication in
specs 006 and 007. It changes no decision, runtime, evaluation, backend,
protocol, or authority semantics.

## 2. First-release scope

The intended first family version is `0.1.0`. Approval fixes
that candidate version, not publish it. The publish set and order are:

| Layer | Package | Public purpose |
|---|---|---|
| 1 | `rustev-contract` | Versioned documents, bounded parsing, canonical form and identities. |
| 2 | `rustev-core` | Pure compilation, values, exact operations and judgment. |
| 3 | `rustev-runtime` | Bounded execution and run evidence. |
| 3 | `rustev-eval` | Offline replay, evaluation, gates and calibration fitting. |
| 3 | `rustev-backend-rules` | Deterministic identified reference backend. |
| 3 | `rustev-remote-http` | Neutral remote protocol HTTP client, server and conformance machinery. |
| 3 | `rustev-pkg-support-routing` | Synthetic reference decision package and evaluation material. |
| 4 | `rustev-cli` | The `rustev` command-line host. |

Layers are topological. A layer is uploaded only after every required earlier
package and exact version are observable from the public registry with their
expected checksums. Packages in one layer may be ordered deterministically by
name, but are not treated as an atomic registry transaction.

The first release excludes:

- `rustev-jev`: it source-links sibling integration files and has provider and
  qualification boundaries not satisfied by a standalone registry archive;
- `rustev-boundaries`: repository governance tooling, not a product crate;
- separately implemented future packages and integrations, including lodging, Aicortex,
  Rahi and serving; and
- prebuilt CLI binaries, containers, models, weights, provider credentials,
  real datasets, production configuration and generated governance shards.

Exclusion is not a quality judgment. Adding a package or binary artifact needs
a later reviewed release amendment and its own package and consumer evidence.

## 3. Contract

### 3.1 Lifecycle and authority

The release advances through named states:

1. **specified**: this spec is owner-approved;
2. **implemented**: manifests, metadata, checks and documentation implement the
   approved contract, with repository gates passing;
3. **candidate-verified**: an exact clean commit produced reproducible package,
   audit, signature-input and dry-run evidence;
4. **publication-authorized**: the owner issued a fresh instruction naming the
   exact candidate commit, version, public registry and eight-package set;
5. **partially published** or **published**: immutable registry uploads are
   observed and checksummed package by package;
6. **released**: the signed tag and hosted release point at the authorized
   commit and expose the complete artifact and journal set; and
7. **qualified**: a fresh unauthenticated registry-only consumer passed every
   required public-surface probe against the observed checksums.

Only `qualified` supports the claim that the first release is publicly
accessible. `published` without consumer proof is not `qualified`.
`candidate-verified` and approval of this spec are not publication authority.
Ratification, merge, tag push, registry upload and hosted-release creation are
separate acts. Registry credentials are never inspected during specification,
ordinary implementation, review, or candidate checks.

### 3.2 Version policy

The eight first-release packages use one lockstep family version. Every
internal normal, build and development dependency names the same exact version
with `=X.Y.Z`; a local path may accompany it only while building the workspace
before publication. Registry packages must resolve using the version alone.

Before 1.0:

- a compatible correction to any shipped member increments the patch version
  of the whole family;
- a public API, Cargo feature, wire compatibility, MSRV, package membership,
  or other consumer-contract change increments the minor version of the whole
  family; and
- a yanked, compromised, incomplete or incorrectly packaged version is never
  overwritten or reused. Its repair receives a new family version.

Wire document versions, plan identities, artifact identities and decision
package versions remain their own contracts. A Cargo version bump neither
silently migrates their bytes nor proves their compatibility.

The release tag is exactly `vX.Y.Z`. Branch names, commit abbreviations,
moving aliases, registry index timestamps and hosted-release numeric ids are
not release identities.

### 3.3 Public metadata and features

Each publishable manifest provides the shared edition, MSRV, Apache-2.0
license expression, repository, homepage, documentation target, README,
description, keywords and categories permitted by the registry. Names,
descriptions and links are checked for accuracy at the candidate commit.
Each archive includes the complete Apache-2.0 license and the release README.

The first release declares no public Cargo features. Optional product slices
remain separate crates; default features cannot silently select a network,
provider, runtime, backend or integration. Adding or changing a feature is a
minor-version contract change under 3.2.

The public README states the exact released scope and limitations. It does not
describe draft specs as implemented, a synthetic report as quality evidence,
an adapter as a qualified provider, a proposal as authorization, or a registry
candidate as an accessible release.

### 3.4 Manifests and dependency closure

Implementation replaces `publish = false` only for the eight packages in
section 2 and restricts publication to the intended public registry. Every
workspace dependency in their normal, build and development graphs has an
exact registry version. `cargo metadata` over the package graph must show no
Git source, alternate registry, patch replacement, unpublished member, or
dependency on `integrations/*` from a forbidden layer. The package graph is
the release closure: every package the eight members reach through a
normal, build or development edge, then through normal and build edges from
there. A package outside that closure, which only an excluded workspace
package reaches, is not judged by this rule; when the metadata carries no
resolve graph, every resolved package is judged (R-49).

`Cargo.lock` is generated by Cargo and committed where the workspace and CLI
policy require it. A published library does not rely on the workspace lockfile
to constrain its consumer. The candidate resolves from a freshly fetched
public index under the declared MSRV and current supported stable toolchain.

The `rustev-cli` binary is installed from package `rustev-cli`; the package and
binary names are reported distinctly. The excluded Jev crate cannot be pulled
into any archive through source paths, tests, examples, dev dependencies or
workspace inheritance.

### 3.5 Registry contents

For each crate, `cargo package --list` is captured and compared with a reviewed
allowlist. An archive contains only the manifest normalized by Cargo, source,
public tests and examples needed by that crate, selected bounded fixtures, the
README and license. The support-routing package includes its declared
synthetic definition, calibration and evaluation fixtures because its public
API embeds them.

Archives exclude `.git`, `.statecraft`, `.tooling`, `target`, evidence and
scratch directories, credentials, environment files, provider responses,
real-user data, local paths, editor state, unreleased sibling sources and
unrelated design or discussion material. Generated Cargo metadata is labeled
as generated. Every file, archive and unpacked byte total is bounded in the
candidate policy and measured before signing; exceeding a reviewed bound is a
failure, not an automatic bound increase.

**Amendment (2026-11-03, A-81).** The owner decided that the archive check
of this section (each member's reviewed file list, its archive and unpacked
byte bounds, the per-file bound and the prohibited-content scan of
`tools/rustev-release/archive-policy.json`) also runs in pull-request CI, in
the `release-checks` workflow that spec 031 owns, on each pull request and
merge-queue entry. The change that crosses a bound therefore fails there and
raises the bound by review, with its reason, rather than the release run
finding it. Each member's archive and unpacked bounds are generous headroom:
about twice the member's measured size, rounded up to a multiple of 16 KiB,
far below the registry's 10 MB limit; the per-file bound is likewise about
twice the largest packaged file. A bound already above twice its measured
size stays as it is, never lowered by this rule. Exceeding a reviewed bound is still a failure,
never an automatic bound increase. The exact file lists and the
prohibited-content scan are unchanged. Why: the check ran only in release
runs, so crate growth surfaced at release time for 0.2.0, 0.3.0 and 0.4.0
(`rustev-runtime`, `rustev-eval`), costing a fix of one and a half to two
hours each time. The bounds this sets are recorded in the implementation
record below.

The candidate performs a prohibited-content and secret-pattern scan over the
exact unpacked archives. A scanner pass is evidence only for its ruleset and
version. It is not proof that arbitrary secrets cannot exist.

### 3.6 Dependency, license, and advisory audit

The exact resolved normal and build dependency graph is recorded with package
name, version, source, checksum and SPDX license expression. Development
dependencies are recorded separately. A repository-pinned audit tool and
policy refuse unknown sources, missing license data, denied licenses,
unreviewed duplicate major versions, and advisories not covered by a named,
owner-approved, expiry-bounded exception.

License files and attribution required by every included dependency and
fixture are present in the archives or release artifacts. The audit records
which obligations were checked; it does not make a legal conclusion. A
dependency or fixture with uncertain redistribution terms blocks the affected
package. The process never changes dependency versions merely to make an audit
green without a separately reviewed source change and ordinary verification.

### 3.7 Reproducible package verification

Candidate verification starts from the exact clean commit in two independent
clean worktrees under the required worktree root. It uses recorded Rust, Cargo,
target, spec-spine and audit-tool identities and a fixed source-date input.
For each package, both runs execute ordinary repository gates and
`cargo package --locked` without `--allow-dirty` or `--no-verify`, capture the
file list, unpack the archive, and compare canonical file digests and final
`.crate` SHA-256. A mismatch blocks the release and is explained, never
normalized away after the fact.

The unpacked package is then tested outside the workspace with no workspace
manifest, path override, Git override, patch section or unpublished source.
The candidate matrix includes the declared MSRV and current supported stable
Rust on each owner-approved target. Untested targets are unsupported, not
inferred from a successful cross-compile.

All spec acceptance, `make gate`, `make code`, `make verify`, documentation
tests and package checks pass at the candidate commit. Expected draft-only
governance warnings remain lifecycle facts and must be resolved by owner policy
before a release candidate can be declared green; they are not waived by this
spec.

### 3.8 Signed release identity and artifacts

The candidate evidence produces a canonical release manifest containing:

- version, exact full commit id and source tree id;
- ordered package set and dependency layers;
- each `.crate` filename, byte length and SHA-256;
- expected registry checksum, equal to the exact archive SHA-256, while actual
  observation remains in the append-only publication journal;
- toolchain, target, audit policy and source-date identities;
- gate and package-evidence digests;
- dependency, license and advisory report digests; and
- every limitation, unsupported target and unresolved item.

The owner-authorized commit receives one signed annotated `vX.Y.Z` tag. The
tag message names the release-manifest digest and package set. `git verify-tag`
must validate against the documented owner signing identity. The canonical
manifest and `SHA256SUMS` receive detached signatures from that same documented
release identity. Verification instructions and the public key or allowed-key
record are release artifacts. No private key or credential enters Git, logs,
CI artifacts or the repository evidence directory.

Hosted release artifacts are the signed manifest, signatures, checksums,
dependency and license report, software bill of materials, release notes and
the exact `.crate` archives whose digests the manifest names. No prebuilt
binary is implied. Platform-generated source archives are convenience copies;
the signed Git tag and recorded tree are the source identity.

### 3.9 Publication procedure and failure

After candidate verification, work stops for the owner publication instruction
defined by I-4. Immediately before each upload, the operator verifies name and
version availability, candidate commit, tag signature, archive digest, registry
identity, account identity and current journal. The command uploads the exact
already-verified archive, never a rebuilt archive.

The owner's instruction names the registry account login. crates.io answers
no account query made with an API token, so account identity is checked
against each name's public owners: a name that already exists must list that
login before its upload, every uploaded name must list it once visible and
before the next upload, and owners that cannot be read stop the run.

Each attempt is appended before execution to an outside-Git publication
journal with package, version, archive digest and intended registry. Its result
then records command status, registry response, observed index identity,
checksum and time. Secrets and tokens are redacted. A successful or ambiguous
attempt is never repeated blindly. The operator queries public state first.

If an upload fails before acceptance, the journal records the refusal and the
operator stops. If acceptance is ambiguous, or any earlier layer is visible
while a later package fails, lifecycle becomes `partially published`; no tag,
version or history is deleted or reused. The owner chooses whether to continue
the exact authorized set, yank an affected crate, or prepare a new version.
Yanking is not deletion and requires its own explicit owner instruction.

The hosted release is created only after all eight registry checksums match.
Release notes list the exact public scope, install commands, MSRV, supported
targets, authority boundary, known limitations and excluded crates. They do
not claim production readiness, provider quality or compatibility beyond the
evidence.

### 3.10 Fresh registry-only consumer qualification

Qualification waits for public index and artifact availability, then starts in
a new temporary directory with a new empty Cargo home and no registry token.
It consumes the public registry by exact `=X.Y.Z` versions. It forbids path and
Git dependencies, `[patch]`, alternate registries, local source replacement,
workspace inheritance and a primed artifact cache.

At minimum, the consumer:

1. fetches all eight exact packages and records registry checksums;
2. builds and tests a small library using contract, core, runtime and the rules
   backend to compile and execute a bounded synthetic decision;
3. loads the support-routing package and reproduces its declared synthetic
   offline example without network access;
4. compiles a remote HTTP client and loopback server example without calling a
   provider;
5. installs `rustev-cli =X.Y.Z` with `--locked` and runs version, help, plan
   check and one bounded offline synthetic example; and
6. reruns the supported toolchain and target matrix from registry sources.

The consumer records source URLs, checksums, lockfiles, command output and
environment identity. Anonymous failure, index lag, a checksum mismatch, an
undeclared network need or resolution to a different version blocks
`qualified`. The proof is fresh for that registry state and matrix; it is not
a permanent availability guarantee.

## 4. Observable negative cases

| Case | Expected |
|---|---|
| Local `cargo package` succeeds before owner authorization | Candidate evidence only; no upload, tag push or release claim. |
| A packaged manifest retains only a path for an internal dependency | Package check fails; no publication. |
| A package resolves an internal crate at `0.1.1` during a `0.1.0` release | Exact-family closure fails. |
| The Jev sibling source is present in any archive | The affected archive and release candidate fail. |
| Two clean builds produce different `.crate` digests | Reproducibility fails and the release stops. |
| One registry upload returns an ambiguous result | Query public state, record ambiguity, stop; never blind retry. |
| Four crates are public and the fifth fails | State is `partially published`, never released or qualified. |
| A consumer succeeds through a workspace path or warm Cargo cache | The proof is invalid and must be repeated cleanly. |
| A hosted release exists but anonymous exact-version fetch fails | Not qualified and not claimed publicly accessible. |
| An advisory exception has expired | Audit fails until the owner renews or the dependency change passes review. |

## Acceptance

- A machine-checked release-set file or equivalent test fixes the eight names,
  version, layers, exclusions and exact internal dependency policy.
- Manifest tests prove complete metadata, no public features, intended registry
  restriction, package versus binary naming, and absence of excluded closure.
- Each exact archive passes allowlist, byte bounds, prohibited-content scan,
  license and advisory policy, independent unpacked verification and the
  two-build reproducibility comparison.
- The candidate passes the declared MSRV, stable and target matrix plus all
  repository gates without changing or waiving an expected failure.
- A dry-run state machine covers every lifecycle transition and section 4 row
  without credentials, network writes, tag creation or publication.
- Signature fixtures prove valid commit, tree, tag, manifest, checksum and key
  binding, and reject substitution of any one member.
- A local fake-registry harness tests topological upload, propagation waits,
  refusal, ambiguity, partial publication and immutable-version recovery.
- After actual publication under fresh owner authority, the anonymous
  registry-only consumer in 3.10 passes and its immutable evidence is retained.
- `make gate`, `make code`, `make verify` and every declared spec acceptance
  pass at the exact candidate commit.

## Verification

Run by `make verify` (021 is in `VERIFIED_SPECS`, in CI's
`integrations-core` group beside 031, which amends it). Every command is
offline: the release tooling's tests use scripted registries, throwaway
keys and committed fixtures, and none uploads, pushes a tag, creates a
hosted release or reads a credential. Publication and the registry-only
consumer of 3.10 are release evidence (the tagged run and the qualify run
recorded below), never part of declared verification. The targets overlap
spec 031's, which runs the whole crate.

```verify:cli
# 2, 3.2 to 3.4: the release-set file against cargo metadata, manifests, the release closure.
cargo test -p rustev-release --locked --test manifests --test family
# 3.5: the archive allowlists, bounds and scan; embedded files the archive must carry.
cargo test -p rustev-release --locked --test archives --test embedded_files
# 3.6 and 3.7: the audit report and exceptions, the two-build comparison and the unpacked check.
cargo test -p rustev-release --locked --test audit --test repro --test candidate
# 3.1, 3.8, 3.9 as amended by 058: the lifecycle, the signed tag, the asset check and idempotent publication.
cargo test -p rustev-release --locked --test lifecycle --test tagged --test cratesio
# 3.10: the qualification harness's refusals (needs Python 3.11 or later).
cargo test -p rustev-release --locked --test qualify_harness
cargo clippy -p rustev-release --all-targets --locked -- -D warnings
```

## Implementation record

Delivered in increments, each its own pull request; nothing here claims an
acceptance item before the increment that satisfies it, and no increment
uploads, tags, signs with the owner identity or reads a registry credential.
Plan, in dependency order:

1. Release set and manifest policy (2, 3.2 to 3.4).
2. Archive policy: per-package allowlists, byte bounds and the
   prohibited-content scan (3.5).
3. Unpacked verification outside the workspace and the two-build
   reproducibility comparison (3.7).
4. Dependency, license and advisory audit with a pinned tool and policy
   (3.6).
5. The canonical release manifest, `SHA256SUMS` and the signature binding
   fixtures (3.8).
6. The dry-run lifecycle state machine, the publication journal and the
   fake-registry harness (3.1, 3.9, section 4).
7. Candidate evidence at an exact commit (3.7), then the owner's
   publication instruction (I-4), publication, and the registry-only
   consumer (3.10).

**Increment 1 (release set and manifest policy).** `tools/rustev-release/`
(the release tool spec 031 owns and says holds this spec's candidate
machinery, 031 2.2; `publish = false`, an exclusion) holds `release-set.json`
(`rustev.release-set/1`: version `0.1.0`, tag `v0.1.0`, crates.io, the four
layers of section 2, the upload order, the `rustev` binary of package
`rustev-cli`, and the exclusions with reasons) and `rustev-release
manifests`, which judges `cargo metadata` against it. The eight manifests
inherit the family version, the shared edition, MSRV, license, repository,
homepage and README, name their docs.rs target, keywords and categories,
declare `publish = ["crates-io"]` and no feature, and take every internal
dependency from `[workspace.dependencies]` as `{ path, version = "=0.1.0" }`;
each package directory links the root `LICENSE`, so the archive carries the
complete license text. Layers are computed over normal and build
dependencies, as section 2's table is. Upload order is topological over
every dependency kind, because the registry refuses an upload whose
development dependency is not yet public: within layer 3 it runs runtime,
rules backend, eval, remote HTTP, and `rustev-pkg-support-routing` uploads
after `rustev-cli`, whose library its tests drive (spec 007, `rustev eval`
over the dataset). That ordering still uploads every package only after
each package it requires (3.9). `tools/rustev-release/tests/manifests.rs`
passes on the workspace and breaks each rule once: a path-only or
non-exact internal requirement (section 4 row 2 and 3), a dependency of any
kind on an excluded crate, publication unrestricted or by an exclusion,
each metadata field, a feature, a Git, alternate-registry or patched path
source, the binary name, a layer and an upload order.

**2026-10-21, the source rule covers the release closure (R-49).** The
manifest check judged the source of every package in the workspace
resolution, so an excluded integration with a Git dependency
(`rustev-aicortex`, spec 010) failed it although no released package can
reach that dependency. 3.4 now names the release closure, and
`check_manifests` judges only the packages `release_closure` returns, or
every package when `cargo metadata` has no resolve graph.
`a_git_source_only_an_excluded_package_reaches_is_not_judged` covers the
excluded case, the same Git package in a member's closure (fails) and the
missing resolve graph (fails). Every other manifest rule is unchanged.

**2026-10-19, dependency repair found by the audit (3.6).** The pinned
cargo-deny 0.20.2 reports RUSTSEC-2026-0346, 0347, 0348 and 0349 against
rustls 0.23.45, which `rustev-remote-http` reaches. As 3.6 requires, the
repair is its own reviewed change rather than part of the audit increment:
the workspace requirement for rustls moves to `0.23.46` (the fixed
release), so a registry consumer cannot resolve a vulnerable version, and
`Cargo.lock` follows. No API or behavior of spec 009 changes.

**Increment 2 (archive policy).** Each manifest's `include` limits its
archive to `src/**/*.rs`, `LICENSE` and what the package embeds
(`rustev-pkg-support-routing`'s `data/**/*.json`, which its public API
embeds; `rustev-cli`'s `tests/golden/support.record.json`, which a unit
test embeds); Cargo adds the README and its generated `Cargo.toml`,
`Cargo.lock` and `.cargo_vcs_info.json`. Integration tests stay in the
workspace: they share harnesses and fixtures across sibling crates, so no
archive could hold them whole. `tools/rustev-release/archive-policy.json`
(`rustev.archive-policy/1`) is the reviewed allowlist: per package the
exact file list, the archive and unpacked byte bounds, a per-file bound,
and which files Cargo generated. `rustev-release archives <dir>` unpacks
each `.crate` `cargo package` wrote, compares it with the list, measures
the bounds, runs the prohibited-content scan `rustev.archive-scan/1`
(private-key headers, cloud, registry, source-host and model-provider
token shapes, local home-directory paths; prohibited path components such
as `.git`, `.statecraft`, `target`, `.env*`, keys and credentials) and
prints the evidence: per file its size, SHA-256 and whether Cargo
generated it, and the `.crate` SHA-256. A scan pass is evidence for that
ruleset only (3.5). `tests/archives.rs` compares every list with `cargo
package --list` and breaks each rule once; the bounds are fixed in the
policy, measured from the first packaging, and a check never raises them.

**2026-10-19, MSRV correction (3.7).** The declared MSRV was 1.85, which
no check had exercised (spec 031 2.1 records the same). Built at the
declared version for the candidate matrix, `rustev-core` fails: it uses
`let` chains, stable since 1.88. `cargo +1.88.0 check --locked` of the
eight members passes and 1.87 cannot accept `let` chains, so the workspace
declares `rust-version = "1.88"`, the true minimum, before any release
(no published version is affected). This is its own reviewed change, as
spec 031 3.6.7 asks of an MSRV change; the candidate matrix of increment 7
builds and tests the unpacked archives on it. With the MSRV at 1.88,
clippy's `collapsible_if` proposes `let` chains and its
`manual_is_multiple_of` applies; `cargo clippy --fix` collapsed the nested
`if`s it named (12 files) and rewrote one `% 10 == 0` as `is_multiple_of`,
recorded in each owning spec, with no behavior change.

**Increment 3 (unpacked verification and reproducibility).** `make
release-candidate` runs `tools/rustev-release/candidate.sh` on the clean
commit at HEAD (a dirty tree is refused): two detached worktrees under the
worktree root each set every tracked file's time to the commit time (the
fixed source-date input) and run `cargo package --locked` for the eight
packages, without `--allow-dirty` or `--no-verify`; `rustev-release
compare` then names every difference between the two runs' archives, by
file or, when every file is identical, as container metadata, and never
normalizes one away; `rustev-release archives` records the archive
evidence of increment 2; and `rustev-release unpacked` tests each unpacked
archive outside any workspace (a work directory inside one is refused),
offline, with `--locked`, against a directory source holding the exact
candidate archives (each with its `.crate` SHA-256 as package checksum)
and the workspace's locked third-party crates from `cargo vendor`: no
workspace manifest, path or Git override, `[patch]` or network. The
toolchain is the pinned one or one named for the matrix (3.7). Evidence
lands in the ignored `target/release-candidate/<commit>/`, with
`SHA256SUMS` of run a. `tests/repro.rs` covers identical runs, a changed
file, a file in one run only, identical files in differing containers
(section 4 row 5), a missing archive, the vendored checksum and the
offline source configuration.

**Increment 4 (dependency, license and advisory audit).** The audit tool
is cargo-deny, pinned at 0.20.2 (`make release-candidate` refuses another
version); its policy is `tools/rustev-release/deny.toml`, run over the
eight members with development dependencies excluded: unknown registries
and Git sources fail; licenses must be one of a reviewed allowlist
(Apache-2.0, its LLVM exception, BSD-3-Clause, CDLA-Permissive-2.0, ISC,
MIT, Unicode-3.0, Unlicense), so missing license data fails too; every
vulnerability, unmaintained, unsound or yanked finding fails; a second
version of a crate fails unless listed with its reason (today only
`windows-sys` 0.52, which ring 0.17 pins). An advisory is ignored only
when `advisory-exceptions.json` (`rustev.advisory-exceptions/1`) names it
with a reason, the owner's approval and an expiry date, and
`rustev-release exceptions <date>` fails an ignore without one, an
expired or undated exception (section 4 row 10), or an approved one not
applied. `rustev-release deps` writes the dependency report
(`rustev.dependency-report/1`): every package of the members' normal and
build closure with version, source, lockfile checksum and SPDX expression,
and what development dependencies add, apart. The archives redistribute no
dependency source (increment 2), so license obligations of dependencies
attach to future binary artifacts, not to these archives; the report
records which licenses were checked and draws no legal conclusion. The
first run found RUSTSEC-2026-0346 to 0349 in rustls 0.23.45; their repair
is the separate change recorded above. `tests/audit.rs` covers the report
over the real workspace and each exception rule.

**Increment 5 (release manifest and signature binding).**
`rustev-release manifest <evidence-dir>` writes, for the clean commit at
HEAD, the canonical `release-manifest.json` (`rustev.release-manifest/1`:
compact JSON in field order, so equal inputs give equal bytes) with the
version, tag, full commit and tree ids, registry, layers and upload order,
each archive's file name, length and SHA-256 (the checksum the registry is
expected to record; the observed one belongs to the journal), the rustc,
Cargo, host and audit-tool identities, the source date, the SHA-256 of
every evidence file of the candidate run, and the stated limitations; and
`SHA256SUMS` over the archives. `make release-candidate` ends with it.
Signing is the owner's act and nothing here signs or reads a private key.
The documented owner identity is the owner's Git SSH signing key,
committed as `tools/rustev-release/allowed_signers` (public key only);
file signatures use the SSH namespace `rustev-release`, and the tag is the
owner's signed annotated `v0.1.0` whose message names the manifest digest
and the package set. `rustev-release verify-release <dir> [<repo>]` checks
every binding: both detached signatures under that identity, the archives
against the manifest and `SHA256SUMS`, the tag's type, signature, commit
and message, and the commit's tree. `tests/signing.rs` builds each fixture
from a throwaway key generated at test time and rejects the substitution
of each member: an archive, the manifest's signer, the manifest's content,
the checksums (even re-signed), the tag's commit, the manifest's tree, the
tag's message, an unsigned or lightweight tag, and a non-canonical
manifest.

**Increment 6 (lifecycle, journal and fake registry).**
`tools/rustev-release/src/lifecycle.rs` holds the lifecycle of 3.1 as a
state machine over its named states: each event applies only in its state
and otherwise is refused with the state unchanged, so no state is skipped
or reported as another (I-1); candidate evidence must be for the
manifest's commit, and the owner's instruction must name exactly its
version, commit, registry and package set (I-4); only `qualified` answers
the public-accessibility question. The publication journal is append-only
JSON lines (attempt before each upload, its result after, every query of
public state, and why a run stopped); an upload is refused after an
accepted result, or after an ambiguous one until a recorded query found
the package absent (3.9). The publisher uploads only the verified
archives, by checksum, in the manifest's order; skips a package already
public with the same checksum and stops when a version is public with
other bytes (a spent version needs a new family version); waits, after
each acceptance, until the package is visible with its expected checksum
before the next; and stops on a refusal, an ambiguity (after querying and
recording public state) or a package that never appears.
`tests/lifecycle.rs` drives it against `FakeRegistry`, a scripted
in-memory registry: every transition in order, refused out-of-order
events, local packaging before authorization (section 4 row 1), a wrong
instruction, propagation waits and the journal's order, a package that
never appears, a refusal, four public and the fifth failing (row 7,
`partially published`, never released), an ambiguous upload in both
outcomes and its recovery (row 6), an ambiguous journal entry blocking a
retry, a rerun skipping public packages, a rebuilt archive and a spent
version, and a release without consumer proof (rows 8 and 9). No
credential, network write or tag is involved; the adapter for the real
registry belongs to the publication step.

**Increment 7 (candidate matrix and the crates.io adapter).** The
candidate now also tests every unpacked archive at the declared MSRV
(`rustev-release field msrv`, today 1.88) from a fresh work directory, as
well as on the pinned toolchain. `tools/rustev-release/src/cratesio.rs` is
the publisher's real registry: visibility comes from the public sparse
index (`index.crates.io`, the recorded `cksum`), and an upload sends the
exact verified `.crate` bytes through the registry's publish API with
metadata read from the archive's own normalized manifest, because `cargo
publish` would rebuild the archive (3.9). HTTP goes through the system
`curl` (no HTTP crate in tools, spec 001 3.4.2); the token is read from
`CARGO_REGISTRY_TOKEN` only for the account query and the uploads and is
passed on standard input, never in an argument, log or journal entry. A
2xx is accepted, a 4xx refused, and anything else ambiguous. The journal
now appends each entry to its file as it is recorded, and the publisher
uploads nothing once a write fails; a `preflight` entry records the
account, commit, tag and manifest digest. `rustev-release publish
<release-dir> <instruction.json> <journal>` refuses a journal inside the
repository, verifies the signed release against the local tag and the
evidence digests, applies the owner's instruction to the lifecycle (I-4)
and publishes. `tests/cratesio.rs` covers the index layout and checksum,
response classes, the request body carrying the exact archive, the
journal on disk, and an unwritable journal uploading nothing. The README
states the intended scope and that nothing is published.

What remains before `implementation: complete`, none of it an implementer
act: the owner's signature of the manifest, checksums and tag; the
publication act, which spec 031 3.11 makes conditional on every check of
this spec and of 031 3.9 passing (so 031's own pre-publication checks come
first); the upload; the hosted release; and the fresh registry-only
consumer of 3.10.

Open for the owner: spec 031 3.1, which amends this section, orders each
layer by name and starts a layer only after every package of the earlier
layers is public. With today's development dependencies that order cannot
be uploaded (the rules backend's tests use the runtime, and the
support-routing package's tests use `rustev-cli`). This spec's text allows
the order above; reconciling 031 3.1 (an ordering amendment, or removing
those development dependencies from published manifests) is the owner's
choice before 031 is implemented.

**Candidate run, 2026-10-21, at `00a4b7c` (`make release-candidate`,
local, macOS arm64, `cargo-cyclonedx` 0.5.9, `cargo-deny` 0.20.2).** The
two clean packaging runs produced the eleven archives byte-identical
(3.7), the archive policy passed (3.5), every unpacked archive's tests
passed outside the workspace on 1.98.1 and on the MSRV 1.88, and a
CycloneDX SBOM was written per member (031 3.9.1). The audit then failed
(3.6): RUSTSEC-2026-0381 (`webpki-roots` 1.0.9) and RUSTSEC-2026-0382
(`rustls-webpki` 0.103.15), both reached through `rustev-remote-http` and
published after the last passing audit. This change takes the fixed
releases: the lock holds `rustls-webpki` 0.103.16 and `webpki-roots`
1.0.10, and the workspace's `webpki-roots` requirement is raised to that
floor so no consumer of the published manifest resolves an affected
version; `cargo deny check` with the release policy then reports
advisories, bans, licenses and sources ok. 3.7 is not yet closed: the
candidate is reproduced in full at a commit that contains this change.

**Candidate run, 2026-10-21, at `3670e6b` (this change's first head, on
`main` with spec 029's statistics core).** The two packaging runs and
the SBOMs passed again; the archive policy failed (3.5): `rustev-eval`'s
unpacked total is 279,602 bytes against its reviewed bound of 262,144,
because spec 029 increment 1 added its statistics modules (the archive is
73,245 bytes, within its 131,072). The bound is raised here, by review
and not automatically, to 393,216 bytes (384 KiB), leaving room for the
rest of 029's evaluation code; every other bound is unchanged, and the
file list stays the exact reviewed allowlist.

**Candidate run, 2026-10-22, at `419b664` (a reviewed head of spec 031
increment 5, #162; `main` has moved since, so this is evidence for that
commit only).** `make release-candidate` passed in full, locally on macOS
arm64: the eleven archives byte-identical across the two clean runs, the
archive policy, the unpacked tests on 1.98.1 and on the MSRV 1.88, the
audit (`cargo deny` 0.20.2: advisories, bans, licenses and sources ok;
no advisory exception), the dependency report, the changelog, a CycloneDX
SBOM per member, and the canonical release manifest
(`release-manifest.json`, SHA-256
`8b4e92e8dbd42fb91394474bb02fd58a59875c8fe8310f066174d44069b4761a`) with
its `SHA256SUMS`. This is 3.7's package verification for that commit, on
one owner-approved target; the candidate commit of a release is the one
the owner names, and the candidate is run again there. Nothing was
signed, tagged or uploaded.

**2026-12-26, test only (no claim of this spec changes).** Tests now hold that
the dependency report separates development and refuses a missing license,
checksum or resolve graph (3.6); that each member has the family version, the
shared edition and MSRV, and registry sources, and each shape rule of the
release set (2, 3.2 to 3.4); that an archive entry outside its root is refused
before extraction, and more scan rules (3.5); the clean build's stage and
environment (3.7); and the evidence an artifact release needs at each public
state (3.1).

## Questions settled by R-34

The owner accepted each recommendation below when approving this spec.

1. Are the eight packages the desired first public family, or should the
   remote adapter and synthetic reference package wait for a later release?
2. Which public registry account or organization should own the names, and are
   all eight names available at candidate time?
3. Which targets beyond the CI host must the first release support and qualify?
4. Which pinned audit tool, license allowlist, advisory policy and artifact
   signing identity should the implementation adopt?
5. Should public API documentation be hosted only by the registry service or
   also built and attached under a separately governed documentation policy?

**Release rehearsal, 2026-10-26, at `e9a267a` (run 40279690969, the
first spec 053 rehearsal on `release/next`).** Every build, the
reproducibility comparison and the SBOMs passed; the audit failed (3.6) on
the `rustev-node` graph alone. `cargo deny` 0.20.2 refused a wildcard path
dependency on `rustev-otel` (fixed in 049's manifest) and two duplicate
majors that spec 049's OTLP/HTTP exporter brought into the binding:
`getrandom` 0.2.17 (from `ring` 0.17, beside 0.3.4 from
`opentelemetry_sdk`'s `rand` 0.9) and `syn` 2.0.119 (from `prost-derive`
0.14, beside syn 3 for every other proc macro). Both are listed as
reviewed `skip` entries in `tools/rustev-release/deny.toml` with their
reasons, by review and not automatically; no other policy changes. With
them, `cargo deny` passes for the `rustev-cli`, `rustev-node` and
`rustev-wasm` graphs and for the release set's workspace check.

**Candidate run, 2026-10-26, at `f566962` (the first-release candidate
commit after #283).** The two packaging runs passed; the archive policy
failed (3.5) on bounds the crates outgrew since 2026-10-21, as specs 033 to
040 added code: `rustev-contract`'s unpacked total is 703,076 bytes against
458,752; `rustev-core`'s is 999,637 against 786,432, and its
`src/evaluate.rs` is 139,900 bytes against the per-file bound of 131,072;
`rustev-eval`'s archive is 132,483 bytes against 131,072 and its unpacked
total 531,344 against 393,216. The bounds are raised here, by review and
not automatically, with room for about a quarter more growth:
`rustev-contract` unpacked to 917,504 bytes (896 KiB), `rustev-core`
unpacked to 1,310,720 (1,280 KiB), `rustev-eval` to 196,608 (192 KiB)
archived and 720,896 (704 KiB) unpacked, and the per-file bound to 196,608
(192 KiB). Every other bound is unchanged, and the file lists stay the
exact reviewed allowlist (no file-list violation was reported). The rerun
then failed the unpacked tests (3.7) of `rustev-core` and `rustev-eval`:
unit tests embedded fixtures outside `src/`. Each crate now packages copies
under `src/testdata/` (selected bounded fixtures, 3.5; `tests/` stays in
the workspace), recorded in 002 and 004, and the two file lists add them.

**Candidate run, 2026-10-26, at `0829dfa` (after #286, with spec 038's
#281).** The unpacked tests of `rustev-core` failed again (3.7): a new
unit test embedded three files from outside the crate. They are packaged
the same way (002's record), and `tools/rustev-release/tests/embedded_files.rs`
now fails CI whenever a release member's sources embed, with
`include_str!` or `include_bytes!`, a file its reviewed archive does not
carry, so the break surfaces in the change that introduces it rather than
at candidate time.

**Publication attempt, 2026-10-26, at `9dbf8e0` (tag `v0.1.0`).** The
signed release verified and the tagged run 40351642532 bound every
artifact, but `rustev-release publish` stopped at its preflight before any
upload: crates.io refuses `GET /api/v1/me` with an API token ("this action
can only be performed on the crates.io website", HTTP 403), so the account
query of increment 7 could never succeed. The owner chose the public owner
check now in 3.9: the instruction carries `account`, the preflight records
it, and `publish` reads `GET /api/v1/crates/<name>/owner_user` without a
token before each upload and once each name is visible, journaling an
`owners` entry each time. The token is now read for uploads only.
`tests/lifecycle.rs` covers a missing or malformed account, a name owned
by another account (nothing uploaded), an upload made as another account
(partially published after one package) and unreadable owners.

**Crate publication, 2026-10-26, `v0.1.0` at `9dbf8e0`.** The publisher
built at `3335220` (#291; the tool is not a release member, and
`verify-release` checks the signed tag, not the checkout) uploaded the
exact signed archives. crates.io accepts a burst of five new crates, then
one about every ten minutes: the first run published five and stopped
`partially published` on an HTTP 429 refusal at `rustev-otel`, and each
later run under a `continuation` instruction published one more until all
twelve were public with their manifest checksums (`observe-crates`), each
owned by the instruction's account `bartekus`. A refusal is retried only
after its window; no accepted or ambiguous upload was repeated.

**Candidate caches, 2026-10-26.** `candidate.sh` now removes, before
packaging, each member's extracted sources under the Cargo registry and
its compiled units in the shared target. Cargo reuses both by name and
version alone, so the `0829dfa` candidate verified `rustev-core` against
an earlier commit's `rustev-contract` and failed with E0599 until they
were removed by hand.

**Candidate run, 2026-10-27, at `43e98b4` (before 0.2.0).** The archive
check refused `rustev-runtime`: it unpacks to 346,511 bytes against its
reviewed bound of 327,680 (320 KiB), after spec 037's and 038's runtime
stages and the unit-test fixtures 037 packages under `src/testdata/`
(3.7). The bound becomes 393,216 (384 KiB); its archive (84,908 bytes
against 160 KiB), its file list and every other bound are unchanged. No
other member was over a bound; `rustev-core` unpacks to 1,220,234 of its
1,310,720.

**Candidate run, 2026-10-29, the `v0.3.0` tag run at `c97a5f8`.** The
archive check refused two members, and nothing was published (058 3.2: the
check precedes `approve`). `rustev-core` unpacks to 1,312,695 bytes against
its reviewed bound of 1,310,720 (1.25 MiB), after spec 039's rank and
select compilation and the ranking evidence copies it packages under
`src/testdata/`; the bound becomes 1,376,256 (1.3125 MiB). `rustev-runtime`
unpacks to 494,288 bytes against 393,216 (384 KiB), after spec 044's
shared slot, memory and persistent tiers and spec 039's rank dispatch; the
bound becomes 524,288 (512 KiB). Their archives (290,313 bytes against 384
KiB; 118,242 against 160 KiB), file lists and every other bound are
unchanged; no other member was over a bound.

**Acceptance audit and completion (2026-11-03, `v0.3.0`).** Every
Acceptance item is met, read with the amendments of spec 031 (the family
is more than the original eight packages; every check covers the whole
release set) and spec 058, as noted per item.

1. *Release-set file.* `tools/rustev-release/release-set.json` and
   `tests/manifests.rs` (increment 1, R-49 paragraph).
2. *Manifest tests.* `tests/manifests.rs` and `tests/family.rs`.
3. *Each archive.* The tagged run 40804954767 for `v0.3.0` at `6a864fc`
   (`6a864fcd892ca1cb6fc61d6669791f49a4d36165`, #380, which raised the
   two bounds the `c97a5f8` run refused) passed its `archive`, `pack
   release`, `pack rebuild`, `crates` (`candidate.sh`: the archive policy
   and the unpacked tests), `crates-rebuild`, `reproducibility`, `audit`
   and `sbom` jobs.
4. *Matrix and gates.* The same run's `rebuild` and `cli` jobs on seven
   platforms, and the unpacked tests on the pinned toolchain and the MSRV
   1.88 (058 3.2.1); CI's `release-checks / msrv` passed on `main` at
   `6a864fc` (item 9's run). No expected failure was waived.
5. *Dry-run state machine.* `tests/lifecycle.rs`:
   `every_transition_in_order_reaches_qualified` and
   `no_state_is_skipped_or_reported_as_another`.
6. *Signature fixtures: met as amended by 058.* 058 3.2.5 reads: "These
   attestations replace the owner's detached signatures over the manifest
   and `SHA256SUMS` (021 3.8, 031 3.9.5); the owner's signature is on the
   tag." 058's increment 3 part d (#368) removed the detached signatures
   and `tests/signing.rs` with them. The tag binding is tested in
   `tests/tagged.rs` (`the_documented_owner_identity_is_the_committed_allowed_signer`,
   `a_signed_annotated_tag_on_main_with_a_green_gate_passes`,
   `each_rule_of_3_1_1_refuses_once`) and the asset binding in
   `verify_assets_names_a_missing_bundle_a_changed_byte_and_an_unrecorded_package`;
   the `v0.3.0` run's `verify-release` job passed.
7. *Fake-registry harness: met as amended by 058.* 058 3.5.2 reads:
   "Every publication step is idempotent against public state. A crate or
   npm version already present is skipped when its registry checksum
   (crates.io index `cksum`, npm `dist.integrity`) equals the run's
   artifact, and fails the run otherwise." and 058 3.5.4: "The outside-Git
   publication journal of 021 3.9 is replaced by `publication.json`". The
   scripted registry of `tests/tagged.rs` covers upload in order
   (`absent_items_are_published_in_order_and_recorded`), a present equal
   version (`present_and_equal_is_skipped_without_an_upload`), a present
   different one (`present_and_different_fails_and_republishes_nothing`,
   `a_listing_with_another_checksum_fails_before_the_next_item`) and
   refusal, unknown state and no visibility
   (`unknown_state_a_refused_upload_or_no_visibility_fails`).
8. *Registry-only consumer, evidence retained.* The tagged run's own
   `qualify` stage failed on every platform, leaving the lifecycle at
   `released` (058 3.4.3). Run 41580879690 of `qualify.yml`, dispatched on
   `main` at `595e352` with `tag: v0.3.0` and
   `harness_from_default_branch: true`, then passed `crates`, `npm` and
   `cli` on all seven platforms (`image` excluded: the manifest names
   none) and recorded `qualified` (spec 056's record). Against 3.10: a new
   temporary directory and empty Cargo home, registry tokens removed, a
   Cargo configuration with `patch`, `source` or `registries` refused, and
   exact `=0.3.0` requirements. Item 1: every family crate fetched, with
   its registry checksum recorded. Item 2: the consumer library over
   contract, core, runtime and the rules backend built, ran and passed
   `cargo test --locked --offline`. Item 3:
   `declared_synthetic_example` reproduced the support-routing package's
   declared judgment. Item 4: the loopback `RemoteServer` and client
   example compiled. Item 5: `cargo install rustev-cli --version =0.3.0
   --locked`, then `version`, `--version`, `--help`, `plan check`, `plan
   compile` and one bounded `run`. Item 6: all of it on 1.98.1 and the
   MSRV 1.88.0 on seven platforms. Weakness: the offline steps ran inside
   a network sandbox (`sandbox-exec`) on macOS only; on Linux and Windows
   the harness found none usable and relied on Cargo's `--offline`.
   All 28 evidence digests in `qualification.json` matched the downloaded
   files. The run's artifacts expire after 90 days (2027-02-01), so, on
   the owner's instruction of 2026-11-03, the record and each platform's
   evidence are attached to the release
   (https://github.com/statecrafting/rustev/releases/tag/v0.3.0) as
   assets prefixed `qualification-`, never release members:
   - `qualification-v0.3.0.json` (the record, byte-identical):
     `efc687cb998abb6b46f9104110406d07a581b8aa43326cea27b2266a19c34692`
   - `qualification-v0.3.0-darwin-arm64.tar.gz`:
     `acd8921006040e5ef1448f65e1de5ea106ee1352cd4fb577ed4455384cfff21d`
   - `qualification-v0.3.0-darwin-x64.tar.gz`:
     `8508880b9c2ffd00333801c893588ffe93fd432a5644120702d237156f5537b6`
   - `qualification-v0.3.0-linux-arm64-gnu.tar.gz`:
     `eaa26cbf50635ea54ad1db785b66fb010ea9507e7171f83210631bd4582aae87`
   - `qualification-v0.3.0-linux-arm64-musl.tar.gz`:
     `7321bf5c6739cbb306f0db43376ff3d24fdf6d275a9db769cee5ec7a6013aede`
   - `qualification-v0.3.0-linux-x64-gnu.tar.gz`:
     `539768a1073a993c428f6e261a73024efdd74cfa40097b89ad7cb4875488a2c5`
   - `qualification-v0.3.0-linux-x64-musl.tar.gz`:
     `7705ed5daadf88e3ff6dcc50381e056a90568a95a75a58f0dd4fe850ecdc252e`
   - `qualification-v0.3.0-win32-x64-msvc.tar.gz`:
     `2398d218b8f5272280670c27cd7f151e706eb6b5baf79780632a83e73e3ab4ca`

   Each archive holds that platform's `qualify-<platform>` artifact
   unchanged. The release-manifest SHA-256 the record names is
   `8104aedcf52536d96768d9498b5ccf26e3897acc7cf139519478011adb6d66f8`.
   A later rerun of the `v0.3.0` tagged run's `github-release` job would
   now fail, because `publish_release` requires a present release to hold
   exactly the run's assets; 0.3.0 is fully published and the owner
   accepted that.
9. *Gates at the candidate commit.* CI's push run 40804863495 on `main`
   at `6a864fc` passed governance (`make gate`'s checks), code (`make
   code`), `verify / verify` with every acceptance group (`make verify`)
   and `ci-gate`; the merge-queue run 40801770296 passed the same. 058
   3.1.1 item 5 requires `ci-gate` success on the tagged commit.

Declared verification is added above; 021 joins `make verify` and CI's
`integrations-core` group. `implementation: complete`.

**Candidate run, 2026-11-03, before 0.4.0.** Release dry run 41628699504
(at `972b23d`) refused one member in its `crates` job, and the local
candidate at the 0.4.0 version move refused the same one, nothing else.
`rustev-runtime` unpacks to 542,825 bytes against its reviewed bound of
524,288 (512 KiB), after spec 044's decision cache over acquisition,
widening, generation and extraction steps, its refresh policies and
production batching posture, and spec 043's live or captured
acquisitions; the bound becomes 589,824 (576 KiB). Its archive (128,868
bytes against 160 KiB) and its file list are unchanged. `rustev-eval`
unpacks to 719,021 of its 720,896 here, and #479 (spec 029's exact-decimal
comparison in `src/selection.rs`, which grows from 22,563 to 27,583 bytes)
takes it to 724,041, measured by packaging the release set with that file
applied; its bound becomes 786,432 (768 KiB), and its archive (180,011
bytes against 192 KiB) and file list are unchanged. Every other bound is
unchanged; no other member was over a bound.

| Member | Unpacked | Old bound | New bound | Archive (bound) |
|---|---|---|---|---|
| `rustev-runtime` | 542,825 | 524,288 (512 KiB) | 589,824 (576 KiB) | 128,868 (160 KiB) |
| `rustev-eval` (with #479) | 724,041 | 720,896 (704 KiB) | 786,432 (768 KiB) | 180,011 (192 KiB) |

2026-11-04 (spec 061, host-scored repeat sets): with all six 061
increments, `rustev-eval` unpacks to 787,933 bytes against its bound of
786,432, measured with `cargo package -p rustev-eval --no-verify` at
the stack's tip; the bound becomes 851,968 (832 KiB). Its archive
(195,423 bytes against 192 KiB) and its file list, which the 061
increments extend, are unchanged. No other bound changes.

**Archive check in pull-request CI, 2026-11-05 (A-81, the amendment of
3.5).** The release set at `origin/main` `fabfc5f` (version 0.4.1) was
packaged with `cargo package --locked --no-verify` over every member and
checked with `rustev-release archives`, the check `candidate.sh` runs; every
member passed. Each archive and unpacked bound becomes the larger of its
reviewed bound and twice the measured size, rounded up to a multiple of
16 KiB. The per-file bound becomes 327,680 bytes (320 KiB), twice the
largest packaged file (`rustev-core`'s 156,535 bytes), from 196,608
(192 KiB). `rustev-surface`'s new unpacked bound also leaves room for the
move of `rustev-cli`'s `src/repeat.rs` (39,321 bytes) into it: 131,461 plus
that file is about 171,000 bytes against 278,528. The file lists and the
scan are unchanged. Running the check in `release-checks` is spec 031's
record.

| Member | Archive | Old bound | New bound | Unpacked | Old bound | New bound |
|---|---|---|---|---|---|---|
| `rustev-contract` | 186,188 | 229,376 (224 KiB) | 376,832 (368 KiB) | 811,810 | 917,504 (896 KiB) | 1,638,400 (1,600 KiB) |
| `rustev-core` | 290,485 | 393,216 (384 KiB) | 589,824 (576 KiB) | 1,313,269 | 1,376,256 (1,344 KiB) | 2,637,824 (2,576 KiB) |
| `rustev-runtime` | 128,877 | 163,840 (160 KiB) | 262,144 (256 KiB) | 542,825 | 589,824 (576 KiB) | 1,097,728 (1,072 KiB) |
| `rustev-backend-rules` | 23,529 | 98,304 (96 KiB) | 98,304 (96 KiB) | 82,217 | 196,608 (192 KiB) | 196,608 (192 KiB) |
| `rustev-eval` | 195,438 | 196,608 (192 KiB) | 393,216 (384 KiB) | 787,933 | 851,968 (832 KiB) | 1,589,248 (1,552 KiB) |
| `rustev-live` | 46,465 | 98,304 (96 KiB) | 98,304 (96 KiB) | 183,195 | 327,680 (320 KiB) | 376,832 (368 KiB) |
| `rustev-otel` | 60,083 | 65,536 (64 KiB) | 131,072 (128 KiB) | 224,563 | 262,144 (256 KiB) | 458,752 (448 KiB) |
| `rustev-remote-http` | 91,951 | 163,840 (160 KiB) | 196,608 (192 KiB) | 364,288 | 393,216 (384 KiB) | 737,280 (720 KiB) |
| `rustev-surface` | 35,938 | 131,072 (128 KiB) | 131,072 (128 KiB) | 131,461 | 262,144 (256 KiB) | 278,528 (272 KiB) |
| `rustev-cli` | 57,731 | 131,072 (128 KiB) | 131,072 (128 KiB) | 220,510 | 262,144 (256 KiB) | 442,368 (432 KiB) |
| `rustev-pkg-support-routing` | 21,958 | 65,536 (64 KiB) | 65,536 (64 KiB) | 80,658 | 131,072 (128 KiB) | 163,840 (160 KiB) |
| `rustev-pkg-lodging` | 18,185 | 65,536 (64 KiB) | 65,536 (64 KiB) | 70,624 | 196,608 (192 KiB) | 196,608 (192 KiB) |
| `rustev` | 14,125 | 65,536 (64 KiB) | 65,536 (64 KiB) | 42,697 | 131,072 (128 KiB) | 131,072 (128 KiB) |
