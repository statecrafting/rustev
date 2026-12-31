---
id: "083-a-version-bump-is-reviewed"
title: "A version bump is reviewed (amends 058)"
status: approved
implementation: complete
created: "2026-12-23"
summary: >
  Ratified by the owner on 2026-12-25 (A-106). A version bump changes about 400 files, because the compiler's
  version is part of every plan, so the AI review skips it as oversized and
  the few files a person wrote go unread. This spec adds a read-only
  comparison tool that proves which files changed only at digests and at the
  version, says how a bump is reviewed with it now, and states what the
  Statecraft setup profile must do before the review job may use it to leave
  those files out. No product behavior, document, identity or release
  artifact changes.
amends:
  - "058-one-tagged-run-releases-the-family"
extends:
  # The tool `bump-compare.py` and its tests (3.1, 3.2). Purely additive.
  - { spec: "031-public-api-and-release-family", unit: { kind: directory, path: "tools/rustev-release/" }, nature: additive }
  # The tool's tests join `make code`, and 083 joins `make verify` and a CI
  # acceptance group at completion.
  - { spec: "001-boundaries-and-authority", unit: { kind: file, path: "Makefile" }, nature: additive }
  - { spec: "001-boundaries-and-authority", unit: { kind: directory, path: "scripts/acceptance/" }, nature: additive }
depends_on:
  - "001-boundaries-and-authority"
  - "031-public-api-and-release-family"
  - "058-one-tagged-run-releases-the-family"
references:
  - { unit: { kind: file, path: "docs/decisions/00-founding-decisions.md" }, role: context }
obligations:
  - id: "I-1"
    kind: invariant
    text: "The tool reads the two commits as Git objects only: it checks nothing out, runs nothing from either commit, writes nothing to the repository and uses no network."
    anchor: "3-1-the-comparison-tool"
  - id: "I-2"
    kind: invariant
    text: "A file is labelled `mechanical` only when every byte that differs is part of a digest that is replaced consistently across the change, or of a family version moving from the old version to the new; any other file is listed for reading."
    anchor: "3-2-what-mechanical-means"
  - id: "I-3"
    kind: invariant
    text: "No label, exit status or verdict of this spec approves a merge, a tag or a publication; they are evidence for the reviewer and the owner."
    anchor: "3-3-how-a-bump-is-reviewed"
  - id: "R-1"
    kind: requirement
    text: "The review job leaves out mechanical files only when it runs the base commit's copy of the tool itself, the tool reports no error, and the tool's path is in the owner-signed authority set."
    anchor: "3-4-the-review-job-uses-it"
---

# 083: A version bump is reviewed (amends 058)

Approved: ratified by the owner on 2026-12-25 (A-106), accepting every
recommendation the draft wrote. Both increments are built, the first version
bump after increment 2 has shown the last acceptance item, and setup profile
revision 54 closes what the implementation record of 2026-12-28 listed as open.
The approved text of 058 is not edited; this spec records what it adds to its
3.8, step 1.

## 1. Purpose

`rustev-core/<version>` is part of every plan (002 3.3.4), so a version bump
changes every plan id and the fixtures that hold one. The 0.9.0 bump (#644)
changed 409 files. The AI review skipped it as oversized, as it did all ten
bumps from 0.2.0 to 0.9.0, and `ci-gate` accepted the skip.

A later reading of all ten by fresh agents found no code, packaging or
signing defect. It found one stale plan id in the README, which the 0.8.0 bump
left behind and three releases shipped. Nothing in the process would have
caught a worse mistake in the files a person wrote.

The version stays in the plan: taking it out would change what a plan id
promises. Splitting the version from the fixtures does not work either, since
the tests compare the fixtures with the compiled version.

## 2. Territory

The `extends` edges:

- `tools/rustev-release/` (031, additive): the tool `bump-compare.py` and its
  tests.
- `Makefile` (001, additive): the tests join `make code`.
- `Makefile` and `scripts/acceptance/` (001, additive): 083 joins `make verify`
  and the `integrations-plans` acceptance group at completion.

The profile parameter of 3.4 is a later change to
`.statecraft/environment.json` and the rendered workflows, through
`statecraft-cli init`, in its own pull request signed by the owner.

Unchanged: every crate, document, schema, identity, fixture and release
artifact, and `release.yml`.

### 2.1 Binding principles

- **Proposals, never grants.** A clean comparison is evidence. It admits no
  merge by itself (I-3).
- **Unresolved, never a default.** A tool that cannot run, or that finds an
  error, labels nothing for leaving out.

## 3. Behavior

### 3.1 The comparison tool

`bump-compare.py BASE HEAD OLD NEW [--json FILE]` compares two commits. It
needs Python 3 with no package and `git`, runs from any folder of the
repository with the same result, and prints each changed file with a label.
Exit status: 0 without an error, 1 with at least one error, 2 when it could
not run.

**Clarification (2026-12-25): the labels and the JSON shape.** The labels are
a closed list: `mechanical`, `timing`, `authored`, `read`. FILE holds one
object with exactly these members:

```json
{"schema": "rustev/bump-labels/v1", "base": "<commit id>", "head": "<commit id>",
 "old": "0.8.1", "new": "0.9.0",
 "files": [{"path": "<path>", "label": "read"}], "notes": ["..."], "errors": ["..."],
 "single_file_digests": [{"digest": "<64 hex digits>", "path": "<path>"}]}
```

- `files` holds every changed path exactly once, as Git stores it, sorted.
  Moves are not detected: a move is a deletion and an addition. A changed
  path that is not valid UTF-8 has no exact JSON string; it is an error, named
  in `errors`, and is the only changed path not in `files`.
- `single_file_digests` holds each new digest that replaced an old one in one
  file only (3.2 cannot compare it with anything), sorted by digest, then
  path. It is always present. A path is written as in `files`; one that is not
  valid UTF-8 is left out here too, and is in `errors`, so the exit is 1.
- `notes` and `errors` are sentences for a reader, one line each. Only the
  emptiness of `errors` has a meaning for a program, and it equals exit 0.
- `base` and `head` are the full ids of the commits that were read.
- After exit 2 nothing is labelled: nothing is on standard output and FILE
  does not exist, even when an earlier run had left one. With errors the
  files are still labelled, for the reader; leaving none out is the caller's
  duty (3.4, item 5).
- FILE is the only file written, and it is refused inside the repository.
- The reason for each label is on standard output, not in FILE.

A change of this shape or of the list is a new `schema` value.

### 3.2 What mechanical means

1. A file is `mechanical` when all of this holds: it is a regular,
   non-executable file at both commits; it lies in one of the tool's exact
   fixture paths, has a data file name and is not a package manifest; its
   content is JSON, JSON lines or one digest; it differs only at digests of
   64 lowercase hex digits and at the version, OLD to NEW; every such version
   belongs to `rustev-core/` or to a `rustev` package name; OLD is nowhere
   left in it; and none of its digests is in a conflict.
2. A file that also differs in one of four named timing fields is `timing`.
   One that differs only in these ways but fails another condition is
   `authored`. Every other file is `read`.
3. An **error** is a conflict (one old digest with two new ones, or two old
   with one new) or a replaced digest that is still somewhere in the tree at
   HEAD.
4. A **note** is a fact to explain, such as a file that still names the old
   compiler.
5. The fixture paths are listed one by one. A new fixture directory is
   `authored` until it is added.

The tool cannot show that a new digest is correct, or that an unchanged one
should have changed. The tests that recompute plans, goldens and conformance
fixtures show that, and only the merge queue runs all of them. The tool lists
the digests that occur in one file only (58 for 0.9.0), because it has nothing
to compare them with.

### 3.3 How a bump is reviewed

Until 3.4 is in force, a version-bump pull request merges only when, for its
exact head:

1. the tool's output for the merge base and that head is on the pull request;
2. each error is resolved, or explained and accepted by the owner;
3. a reviewer that did not write the bump has read every note and every file
   not labelled `mechanical`, and has posted a verdict with no open finding;
   and
4. the pull request's required checks passed. The merge queue then runs the
   full tests, as for every change.

### 3.4 The review job uses it

The review job may leave out the mechanical files when the setup profile
provides all of this. rustev cannot provide it alone.

1. **The review job runs the tool itself.** No other job hands it a list,
   because a job that runs candidate code could write that list.
2. **Tool and parameter come from the base commit**, as Git objects, never
   from the candidate. A symbolic link is refused. The step has no
   credentials in its environment.
3. **The range is the review's own.** OLD and NEW are the workspace version
   in the root `Cargo.toml` at its two commits. The pull request's text and
   labels are never read.
4. **Only a change of the workspace version** starts it.
5. **All or nothing.** After an error, a failure, a time limit or output that
   does not parse, no file is left out, and a review that is then oversized
   blocks.
6. **Exact paths, never a prefix**, and never a path the review protects
   (specs, workflows, scripts, instructions, the policy).
7. **The tool's path joins the authority set**, as the declared
   authored-content script did, so changing the tool needs the owner's
   approval and signature. Without this, one pull request could loosen the
   tool and the next could use it.
8. **The verdict names what was left out**: the tool's blob, the counts and
   the notes. The notes and the single-file digests are given to the reviewer
   as data.

For #644 this takes the reviewed input from 345 files and 1.59 MB of added
lines to 25 files and 92 KB, within the review's present limit.

## 4. Out of scope

Leaving files out of any review that is not a version bump; a change to what a
plan id covers; the release sequence after the bump; the profile's
implementation, which is a statecraft-cli change.

## 5. Observable negative cases

| Case | Expected |
|---|---|
| A fixture changes a digest and one other byte | Listed for reading. |
| Two digests swap places | An error. |
| A replaced digest stays in an unchanged file | An error, whichever folder the tool runs from. |
| A `package.json`, a script or a Rust file under a fixture path | Never `mechanical`. |
| A fixture becomes a symbolic link or executable | Never `mechanical`. |
| Another package's version moves from OLD to NEW | Listed for reading. |
| BASE does not exist | Exit 2; nothing is labelled. |
| A bump that also edits the tool (3.4) | The base's copy judges it, and the owner's signature is required. |
| The 0.2.0 and 0.8.0 bumps, replayed under 3.4 | Nothing is left out: each has an error. |

## Increments

1. The tool and its tests, and 3.3 in force. Under 1,000 changed lines.
2. After a statecraft-cli release provides 3.4: the profile move, then the
   parameter, each in its own pull request signed by the owner.

## Acceptance

- Every row of section 5 that concerns the tool has a test.
- The tool labels the ten bumps from 0.2.0 to 0.9.0 as recorded in the
  implementation record, with errors only for 0.2.0 and 0.8.0.
- `make code`, declared verification and `make gate` pass.
- For increment 2: the first bump after it has a review verdict on its exact
  head that names what was left out.

## Implementation record

**2026-12-25. Increment 1: the tool and its tests.**

- **The tool** is `tools/rustev-release/bump-compare.py`, one file. It reads
  both commits with `git ls-tree -r -z` and `git cat-file --batch`, which apply
  no attribute, filter, textconv, external diff or rename rule. It drops every
  inherited `GIT_*` variable, ignores replacement objects, and lets a partial
  clone fetch nothing: a missing object is exit 2.
- **Readings of 3.2.** A file in a digest conflict is `authored` (item 2: it
  fails another condition). "Replaced" (item 3) includes a digest that left a
  modified file whose text also changed, since the two cannot be told apart;
  the digests of a deleted or moved file are not included. "Somewhere in the
  tree" includes paths and link targets, in either letter case. JSON with a
  repeated key is not JSON here, because readers disagree on which value
  counts.
- **The tests** are `tools/rustev-release/tests/test_bump_compare.py`, run by
  `make code` through the target `bump-compare-test`. CI's code job runs
  `cargo test` and not `make code`, so `tests/bump_compare.rs` runs them there.
  They cover section 5's rows 1 to 7. Row 8 belongs to 3.4. Row 9 was checked
  against the history, below, because a CI checkout does not hold it.
- **The past bumps**, each merge commit against its parent. The ten of the
  acceptance have errors only for 0.2.0 and 0.8.0; 0.9.1 came after the draft.

  | Bump | Files | mechanical | timing | authored | read | Errors | Notes |
  |---|---|---|---|---|---|---|---|
  | 0.1.0 to 0.2.0 (#351) | 250 | 215 | 3 | 21 | 11 | 3 | 16 |
  | 0.2.0 to 0.3.0 (#370) | 257 | 228 | 5 | 19 | 5 | 0 | 0 |
  | 0.3.0 to 0.4.0 (#480) | 267 | 234 | 3 | 18 | 12 | 0 | 0 |
  | 0.4.0 to 0.4.1 (#511) | 269 | 245 | 2 | 18 | 4 | 0 | 0 |
  | 0.4.1 to 0.5.0 (#528) | 284 | 260 | 2 | 18 | 4 | 0 | 0 |
  | 0.5.0 to 0.6.0 (#545) | 324 | 301 | 1 | 18 | 4 | 0 | 0 |
  | 0.6.0 to 0.7.0 (#568) | 392 | 369 | 1 | 18 | 4 | 0 | 0 |
  | 0.7.0 to 0.8.0 (#604) | 403 | 378 | 2 | 18 | 5 | 1 | 0 |
  | 0.8.0 to 0.8.1 (#633) | 409 | 386 | 1 | 18 | 4 | 0 | 0 |
  | 0.8.1 to 0.9.0 (#644) | 409 | 384 | 2 | 18 | 5 | 0 | 0 |
  | 0.9.0 to 0.9.1 (#671) | 416 | 388 | 2 | 20 | 6 | 0 | 0 |

- **Running time.** #644 takes 2.1 s of processor time on an Apple silicon
  Mac. The longest of the eleven took 12.3 s of elapsed time, on a machine
  loaded far beyond its cores. Time grows linearly with the two trees: three
  planted fixtures of 40 MB each took 39 s of processor time and 1.3 GB of
  memory. It has not been measured on a CI runner.

**2026-12-26. Increment 2: the review job uses the tool (3.4).**

- **The profile move** is #695: setup profile revision 51, rendered by
  statecraft-cli 0.4.0, whose spec 196 provides 3.4. This change declares the
  parameter: `review.bump_labels` is `tools/rustev-release/bump-compare.py`.
- **What it renders:** one step in the review job, which runs the base
  commit's copy of the tool without credentials, and the tool's path in the
  authority set and in `CODEOWNERS`. A change to the tool now needs the
  owner's approval and signature.
- **From when:** the parameter and the tool are read at the base, so this
  change's own review does not use them. Every pull request after it does.
- **Rehearsal:** revision 51's comparison step and its checks were run in a
  local clone on #644 and #671, with the parameter and the tool added to each
  base. Both lists were accepted: 384 of 409 and 388 of 416 files left out.
  The reviewer was not called.
- **Open:** the acceptance item for increment 2 needs a real version bump.
  3.3 stays the method for any bump of which the review leaves nothing out.

**2026-12-28. The first bump after increment 2: 0.9.1 to 0.9.2 (#777).**

- **The review** is run 52212654446, on the exact head
  `bb41e6521d137e862e62cba2501bf93fdc44fb35` with the base
  `664a9d8ba2a75d0bb19272c51b24921bf886616a`. Its evidence record names the
  tool at blob `d86af5e1f71bb41b3f35345e920b420dc6d93dc3`, which is the base's
  copy, and the counts of the 432 changed files: 388 `mechanical`, 2 `timing`,
  36 `authored`, 6 `read`. The mechanical files were left out.
- **The verdict** is `findings`, with one finding of severity low, on a sentence
  of spec 058. The owner's exception admitted it.
- **The tool's own output** for the same two commits is on the pull request: the
  same counts, no error and no note.
- **The acceptance item for increment 2** is shown by this: a review verdict on
  the bump's exact head names what was left out.
- **Open, both in the setup profile** (3.4, item 8):
  1. The evidence record has no member for the notes. They reach the reviewer
     as data, but the record of a bump that has some would not say so. This
     bump had none.
  2. The review comment and the summary of the check `statecraft-ai-review` do
     not carry the blob or the counts. They are in the evidence record, which
     is the run's artifact, kept until 2027-03-28, and the full text of that
     check.

**2026-12-31. The two open points are closed: setup profile revision 54.**

- **The profile move** is #797, rendered by statecraft-cli 0.6.1. Its revision
  52 (statecraft-cli spec 205) changes what the review writes, not what it
  leaves out or shows to the reviewer.
- **Notes.** The evidence record has a member `notes`: their exact number, and
  the notes themselves up to 4,000 characters, with a mark where it was cut.
- **Blob and counts.** One line in the review comment and in the summary of the
  check `statecraft-ai-review` names the two versions, the tool, its blob, the
  four counts and the number of notes.
- **The second bump after increment 2**, 0.9.2 to 0.10.0 (#793), was reviewed
  under revision 51: run 52879159522, head
  `ec10de64d2b51ecb91bc7f9d23a48b6fcf339079`, base
  `bb9776469245958b4f85e43f7b7417ed5ed80b0c`, verdict `no-findings`. Of 431
  files, 388 `mechanical`, 2 `timing`, 36 `authored`, 5 `read`.
- **Rehearsal of the new line**, in a local clone on the two commits of #793,
  with revision 54's script and the base's copy of the tool; the reviewer was
  not called. The line reads: 0.9.2 to 0.10.0, the tool at blob
  `d86af5e1f71bb41b3f35345e920b420dc6d93dc3`, 388, 2, 36, 5, notes 0. With one
  note planted in the tool's output, the count is 1 and the record holds it.
- **Not yet seen:** a version bump reviewed on CI under revision 54. The next
  bump shows it. No item of the acceptance asks for it.

## Verification

Declared for `spec-spine verify 083-a-version-bump-is-reviewed`; 083 is in
`make verify` and in CI's `integrations-plans` acceptance group beside 031,
which owns the tool's directory. What the review job does with the tool (3.4)
is the setup profile's, tested in statecraft-cli; the implementation record
holds its evidence here.

```verify:cli
# 3.1, 3.2 and rows 1 to 7 of section 5: the comparison tool's own tests.
cargo test -p rustev-release --locked --test bump_compare
```

## Decisions at ratification

The owner ratified this spec on 2026-12-25 (A-106), accepting each
recommendation below as written. No release cycle is opened.

1. **Ratify the method of 3.3 for the next bump.** Recommended: yes. The
   alternative is the owner accepting an unreviewed bump each time.
2. **Let the review job use the tool (3.4).** Recommended: yes. A required
   check without leaving files out would still leave the bump unreviewed by
   the AI review.
3. **Put the tool in the owner-signed set (3.4.7).** Recommended: yes; 3.4 is
   not safe without it. The cost is a signature for each change to the tool,
   including a new fixture path.
4. **Notes do not block (3.4.8).** Recommended: the reviewer reads them. Nine
   of the ten past bumps have none.
