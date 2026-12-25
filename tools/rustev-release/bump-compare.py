#!/usr/bin/env -S python3 -I
"""Compare a version bump with its base and separate what is mechanical (spec 083).

usage: python3 -I bump-compare.py BASE HEAD OLD NEW [--json FILE]

Run it in any folder of the repository; the script itself may lie anywhere.
BASE and HEAD name commits, OLD and NEW are the family versions. Each changed
path gets one label:

mechanical  Nobody needs to read it. A regular, non-executable file at both
            commits, in one of the paths of GENERATED, with a data file name
            (DATA) and not a package manifest; JSON, JSON lines or one digest;
            its bytes differ only at digests (64 lowercase hex digits, not all
            decimal, touching no other letter or digit) and at the version, OLD
            to NEW; every changed version is in `"rustev-core/X"` or is the
            version beside a `rustev` package name; OLD is nowhere left in it;
            and none of its digests is in a conflict.
timing      The same, but whole numbers of the TIMING fields differ too.
authored    Differs only in these ways, but misses another condition.
read        Everything else, every added, deleted or moved file included.

error       A digest conflict: among files not labelled `read`, one old digest
            has two new ones, or one new has two old. Or an old digest that left
            a modified file, or was replaced in it, and is still in a file or a
            path at HEAD. Or a changed path that is not valid UTF-8: it has no
            exact name in JSON, so it is reported here and not under `files`.
note        A fact to explain: a digest that joined a modified file and already
            existed at BASE, or a file at HEAD that still names the old compiler.

A reviewer reads every file not labelled mechanical, every note and every error.
Exit 0: no error. 1: at least one error. 2: could not run; nothing is labelled
and FILE does not exist. A run with errors still labels the files, but a caller
that leaves files out of a review leaves out none of them then.

It cannot show that a new digest is right, or that an unchanged one should have
changed: the change's own tests do. A digest that changed in one file only has
nothing to be compared with, so those are listed.

FILE is the only thing written, and it is refused inside the repository. Both
commits are read with `git ls-tree -z` and `git cat-file --batch` alone, which
apply no attribute, filter, textconv, external diff or rename rule, so nothing
in either commit can configure the comparison. See `git` for the rest.
"""
import collections, json, os, re, stat, subprocess, sys

# Listed one by one, on purpose: a new fixture directory is `authored` until it
# is added here.
GENERATED = re.compile(
    rb"(?:\.statecraft/derived/"
    rb"|backends/rustev-backend-embed-linear/tests/fixtures/"
    rb"|crates/rustev-cli/tests/golden/"
    rb"|crates/rustev-core/(?:src/testdata|tests/golden)/"
    rb"|crates/rustev-eval/src/testdata/"
    rb"|integrations/rustev-bedrock/fixtures/"
    rb"|integrations/rustev-otel/tests/(?:fixtures|golden)/"
    rb"|packages/rustev-pkg-lodging/tests/(?:acquisition|evidence_quality)/"
    rb"|packages/rustev-pkg-support-routing/data/synthetic-example\.judgment\.json\Z"
    rb"|tools/rustev-conformance/(?:cases|expected|fixtures)/)"
)
# \Z, not $, which also matches before a newline that ends a path.
DATA = re.compile(rb"(?:\.(?:json|jsonl|plan-id|id|stdout)|(?:^|/)(?:left|right|plan|batch|plan-id\.txt))\Z")
MANIFEST = re.compile(
    rb"(?:^|/)(?:package|package-lock|npm-shrinkwrap|tsconfig[^/]*|jsconfig[^/]*"
    rb"|composer|deno|jsr|bower|release-set)\.jsonc?\Z", re.I)
TIMING = rb"dispatched_ms|ended_ms|elapsed_ms|queued_ms"
# A quote at any depth of JSON escaping. The lookbehind keeps a long run of
# backslashes linear.
Q = rb'(?<!\\)\\*"'
QUOTE = rb'(?<!\\)(?P<esc>\\*)"'
HEX = re.compile(rb"[0-9a-f]{64,}")
# All-digit runs are numbers, not digests.
DIGEST = rb"(?<![0-9a-zA-Z])(?=[0-9]*[a-f])[0-9a-f]{64}(?![0-9a-zA-Z])"
TIME = re.compile(rb"(" + Q + rb"(?:" + TIMING + rb")" + Q + rb"\s*:\s*)\d+(?=\s*[,}\]])")
COMPILER = re.compile(QUOTE + rb"rustev-core/\Z")
NAME = Q + rb"name" + Q + rb"\s*:\s*" + Q + rb"%s" + Q + rb"\s*,\s*" + Q + rb"version" + Q + rb"\s*:\s*"
NAMED = re.compile(NAME % rb"rustev(?:-[a-z0-9-]+)?" + QUOTE + rb"\Z")
VERSION = re.compile(r"[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?")


class CannotRun(Exception):
    pass


# No inherited GIT_* variable chooses another repository, object store,
# configuration or trace file. Replacement objects are ignored. A partial clone
# fetches nothing: a missing object ends the run.
ENV = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
ENV.update(GIT_NO_REPLACE_OBJECTS="1", GIT_NO_LAZY_FETCH="1", GIT_ALLOW_PROTOCOL="none",
           GIT_OPTIONAL_LOCKS="0", GIT_TERMINAL_PROMPT="0", LC_ALL="C")


def git(*args, data=b""):
    r = subprocess.run(["git", "--no-pager", *args], input=data, capture_output=True, env=ENV)
    if r.returncode:
        raise CannotRun(f"git {args[0]}: {r.stderr.decode(errors='replace').strip() or r.returncode}")
    return r.stdout


def commit(name):
    try:
        return git("rev-parse", "--verify", "--quiet", name + "^{commit}").decode().strip()
    except CannotRun:
        raise CannotRun(f"{name!r} is not a commit of this repository") from None


def tree(oid):
    """path -> (mode, type, object id), every path as Git's own bytes"""
    out = {}
    for row in git("ls-tree", "-r", "-z", "--full-tree", oid).split(b"\0")[:-1]:
        meta, path = row.split(b"\t", 1)
        if path in out:
            raise CannotRun(f"the tree of {oid} names {shown(path)} twice")
        out[path] = tuple(meta.decode().split())
    return out


def blobs(ids):
    ids = sorted(ids)
    out = git("cat-file", "--batch", data="".join(i + "\n" for i in ids).encode())
    got, at = {}, 0
    for oid in ids:
        end = out.index(b"\n", at)
        head = out[at:end].decode().split()
        if len(head) != 3 or head[:2] != [oid, "blob"]:
            raise CannotRun(f"object {oid} cannot be read")
        size = int(head[2])
        got[oid] = out[end + 1 : end + 1 + size]
        at = end + 2 + size
    return got


def is_utf8(path):
    try:
        path.decode("utf-8")
        return True
    except UnicodeDecodeError:
        return False


def shown(path):
    """A path on one line: as it is when that is plain, else as a JSON string,
    or as a Python bytes literal when it is not UTF-8."""
    if not is_utf8(path):
        return repr(path)
    s = path.decode("utf-8")
    return s if s.isascii() and s.isprintable() and '"' not in s else json.dumps(s)


def listed(paths):
    return ", ".join(shown(p) for p in sorted(paths))


def no_duplicates(pairs):
    if len(dict(pairs)) != len(pairs):
        raise ValueError("a key occurs twice")
    return dict(pairs)


def no_constant(name):
    raise ValueError(f"{name} is not JSON")


def is_data(blob):
    """JSON, JSON lines or one digest. A repeated key is refused: readers
    disagree on which of its values counts."""
    def load(s):
        return json.loads(s, object_pairs_hook=no_duplicates, parse_constant=no_constant)

    try:
        text = blob.decode("utf-8").strip(" \t\r\n")
        if re.fullmatch(r"(sha256:)?[0-9a-f]{64}", text):
            return True
        try:
            load(text)
            return True
        except ValueError:
            return all(isinstance(load(line), (dict, list)) for line in text.split("\n"))
    except (ValueError, RecursionError):
        return False


def holding(t, data, wanted):
    """digest -> paths of the tree that hold it, in any case and context"""
    def scan(blob):
        hit = set()
        for run in HEX.findall(blob.lower()):
            s = run.decode()
            hit.update(w for w in (s[i : i + 64] for i in range(len(s) - 63)) if w in wanted)
        return hit

    out, seen = collections.defaultdict(set), {}
    for path, (_, kind, oid) in t.items():
        if kind == "blob" and oid not in seen:
            seen[oid] = scan(data[oid])
        for d in seen.get(oid, set()) | scan(path):
            out[d].add(path)
    return out


def digests(blob):
    return {d.decode() for d in re.findall(DIGEST, blob)}


def compare(base, head, old, new):
    o, n = old.encode(), new.encode()
    end = rb"(?![0-9]|\.[0-9])"
    version = re.compile(rb"(?<![0-9.])" + re.escape(o) + end)
    token = re.compile(
        rb"(" + DIGEST + rb"|(?<![0-9.])(?:" + re.escape(o) + rb"|" + re.escape(n) + rb")" + end + rb")")
    t0, t1 = tree(base), tree(head)
    data = blobs({v[2] for t in (t0, t1) for v in t.values() if v[1] == "blob"})

    label, why = {}, {}  # a `read` file has one reason, an `authored` one a set
    reasons = collections.defaultdict(set)
    gone, came = set(), collections.defaultdict(set)  # digests that left or joined a modified file
    pairs = collections.defaultdict(set)  # (old digest, new digest) -> files
    for path in sorted(p for p in t0.keys() | t1.keys() if t0.get(p) != t1.get(p)):
        a, b = t0.get(path), t1.get(path)
        label[path] = "read"
        if not a or not b:
            why[path] = "added" if b else "deleted"
            continue
        if a[1] == b[1] == "blob":
            ha, hb = digests(data[a[2]]), digests(data[b[2]])
            gone |= ha - hb
            for d in hb - ha:
                came[d].add(path)
        if a[:2] != b[:2] or a[1] != "blob":
            why[path] = f"mode {a[0]} to {b[0]}" if a[:2] != b[:2] else "submodule"
            continue
        da, db = data[a[2]], data[b[2]]
        for verdict, mask in (("mechanical", lambda d: d), ("timing", lambda d: TIME.sub(rb"\g<1>T", d))):
            x, y = token.split(mask(da)), token.split(mask(db))
            if x[0::2] == y[0::2]:
                break
        else:
            why[path] = "text differs beyond digests and version"
            continue
        found, before = [], b""
        for i in range(1, len(y), 2):
            p, q = x[i], y[i]
            before = (before + y[i - 1])[-400:]
            if len(p) == 64 and len(q) == 64:
                found.append((p.decode(), q.decode()))
            elif p != q:
                if (p, q) != (o, n):
                    verdict, why[path] = "read", f"{p.decode()} became {q.decode()}"
                    break
                own = COMPILER.search(before) or NAMED.search(before)
                # The closing quote is escaped exactly as the opening one.
                if not own or not y[i + 1].startswith(own["esc"] + b'"'):
                    reasons[path].add("a version that is not the family's own")
            before += q
        label[path] = verdict
        if verdict == "read":
            continue
        for pq in found:
            pairs[pq].add(path)
        if a[0] != "100644":
            reasons[path].add(f"mode {a[0]}")
        if not GENERATED.match(path):
            reasons[path].add("not a generated-fixture path")
        elif MANIFEST.search(path) or not DATA.search(path) or not (is_data(da) and is_data(db)):
            reasons[path].add("not a data file")
        if version.search(db):
            reasons[path].add("the old version is still in it")
        if reasons[path]:
            label[path] = "authored"

    errors, notes = [], []
    for path in [p for p in label if not is_utf8(p)]:
        errors.append(f"changed path {shown(path)} is not valid UTF-8")
        del label[path]
    for side, name in enumerate(("old", "new")):
        by = collections.defaultdict(set)
        for pq in pairs:
            by[pq[side]].add(pq)
        for d, pqs in sorted(by.items()):
            if len(pqs) > 1:
                files = set().union(*(pairs[pq] for pq in pqs))
                errors.append(f"{name} digest {d} maps to {len(pqs)} digests, in {listed(files)}")
                for f in files & label.keys():
                    label[f] = "authored"
                    reasons[f].add("in a digest conflict")
    why.update((p, "; ".join(sorted(r))) for p, r in reasons.items() if label.get(p) == "authored")
    changed = {(p, q): files for (p, q), files in pairs.items() if p != q}
    # A digest that only moved inside a file has changed too.
    for (p, q), files in changed.items():
        gone.add(p)
        came[q] |= files
    for d, files in sorted(holding(t1, data, gone).items()):
        errors.append(f"old digest {d} is still in the tree, in {listed(files)}")
    for d, files in sorted(holding(t0, data, came).items()):
        notes.append(f"new digest {d} already existed at BASE, in {listed(files)}; it joined {listed(came[d])}")
    stale = re.compile(rb"(?:rustev-core/|" + NAME % rb"rustev-core" + Q + rb")" + re.escape(o) + end)
    for path, (_, kind, oid) in sorted(t1.items()):
        if kind == "blob" and stale.search(data[oid]):
            notes.append(f"{shown(path)} still names rustev-core/{old}")
    # By the new digest alone: in a conflict two pairs share one.
    where = collections.defaultdict(set)
    for (_, q), files in changed.items():
        where[q] |= files
    single = {q: min(files) for q, files in where.items() if len(files) == 1}
    return label, why, errors, notes, len({p for p, _ in changed}), single


def claim(out):
    """Remove what an earlier run left at FILE, and refuse a FILE in the repository."""
    if os.path.lexists(out) and not stat.S_ISREG(os.lstat(out).st_mode):
        raise CannotRun("the --json file exists and is not a regular file")
    roots = []
    for ask in ("--show-toplevel", "--git-common-dir"):
        try:
            roots.append(os.path.abspath(os.fsdecode(git("rev-parse", ask)[:-1])))
        except CannotRun:
            pass  # a bare repository, or none: `commit` reports that
    at = os.path.realpath(os.path.dirname(out))
    while True:
        if os.path.exists(at) and any(r and os.path.samefile(at, r) for r in roots):
            raise CannotRun("the --json file lies inside the repository, to which nothing is written")
        if at == os.path.dirname(at):
            break
        at = os.path.dirname(at)
    if os.path.lexists(out):
        os.unlink(out)


def main(args, mine):
    out = None
    if "--json" in args:
        i = args.index("--json")
        if not args[i + 1 : i + 2]:
            raise CannotRun("--json needs a file")
        out = os.path.abspath(args[i + 1])
        del args[i : i + 2]
        claim(out)
    if len(args) != 4 or any(a.startswith("-") for a in args):
        raise CannotRun("usage: bump-compare.py BASE HEAD OLD NEW [--json FILE]")
    old, new = args[2:]
    if old == new or not (VERSION.fullmatch(old) and VERSION.fullmatch(new)):
        raise CannotRun("OLD and NEW must be two different versions, as 0.8.1 and 0.9.0")
    base, head = commit(args[0]), commit(args[1])
    label, why, errors, notes, digests_changed, single = compare(base, head, old, new)

    count = collections.Counter(label.values())
    text = [f"{old} to {new}: {len(label)} files; mechanical {count['mechanical']}, timing {count['timing']}, "
            f"authored {count['authored']}, read {count['read']}; {digests_changed} digests changed "
            f"({len(single)} in one file only); {len(errors)} errors, {len(notes)} notes"]
    text += [f"  error {e}" for e in errors] + [f"  note {x}" for x in notes]
    for k in ("read", "authored", "timing", "mechanical"):
        text += [f"  {k} {shown(p)}" + (f" ({why[p]})" if p in why else "") for p in sorted(label) if label[p] == k]
    text += [f"  in one file only: {d} {shown(p)}" for d, p in sorted(single.items())]
    if out:
        doc = {"schema": "rustev/bump-labels/v1", "base": base, "head": head, "old": old, "new": new,
               "files": [{"path": p.decode("utf-8"), "label": label[p]} for p in sorted(label)],
               "notes": notes, "errors": errors,
               "single_file_digests": [{"digest": d, "path": p.decode("utf-8")}
                                       for d, p in sorted(single.items()) if is_utf8(p)]}
        with open(out, "x", encoding="ascii") as f:
            mine.append(out)
            f.write(json.dumps(doc, indent=1) + "\n")
    sys.stdout.write("\n".join(text) + "\n")
    sys.stdout.flush()
    return 1 if errors else 0


if __name__ == "__main__":
    written = []
    try:
        status = main(sys.argv[1:], written)
    except BaseException as e:
        for f in written:
            os.unlink(f)
        what = str(e) if isinstance(e, CannotRun) else f"{type(e).__name__}: {e}"
        sys.stderr.write(f"bump-compare: could not run: {what.encode('ascii', 'backslashreplace').decode()}\n")
        sys.stderr.flush()
        os._exit(2)  # without flushing a broken standard output again
    sys.exit(status)
