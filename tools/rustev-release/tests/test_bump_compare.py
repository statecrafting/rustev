"""Spec 083, section 5: planted changes for bump-compare.py, each in a throwaway repository."""
import json, os, pathlib, subprocess, sys, tempfile, unittest

TOOL = pathlib.Path(__file__).resolve().parents[1] / "bump-compare.py"
A, B, C, D = ("a1" * 32, "b2" * 32, "c3" * 32, "d4" * 32)
CORE = '{"c":"rustev-core/%s"}'
G = "tools/rustev-conformance/expected/"
FILE, SCRIPT, LINK, SUBMODULE = "100644", "100755", "120000", "160000"
ENV = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
ENV.update(GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_NOSYSTEM="1")


class Bump(unittest.TestCase):
    def setUp(self):
        self.t = tempfile.TemporaryDirectory()
        self.addCleanup(self.t.cleanup)
        self.out = os.path.join(self.t.name, "o.json")
        self.r = os.path.join(self.t.name, "r")
        os.makedirs(os.path.join(self.r, "docs"))
        self.git("init", "-q", "--template=")

    def git(self, *a, data=b""):
        return subprocess.run(["git", *a], cwd=self.r, env=ENV, input=data, check=True, capture_output=True).stdout

    def commits(self, *trees):
        """One commit for each {path: content or (mode, content)}, with no checkout: any path and mode."""
        s = b""
        for i, t in enumerate(trees):
            s += b"commit refs/heads/c%d\ncommitter t <t@example.invalid> 0 +0000\ndata 0\ndeleteall\n" % i
            for p, v in t.items():
                mode, v = v if isinstance(v, tuple) else (FILE, v)
                p, v = (x if isinstance(x, bytes) else x.encode() for x in (p, v))
                q = b'"' + b"".join(b"\\%03o" % c for c in p) + b'"'
                if mode == SUBMODULE:
                    s += b"M 160000 " + v + b" " + q + b"\n"
                else:
                    s += b"M " + mode.encode() + b" inline " + q + b"\ndata %d\n" % len(v) + v + b"\n"
        self.git("fast-import", "--quiet", "--force", data=s)
        return self.git("rev-parse", *(f"refs/heads/c{i}" for i in range(len(trees)))).decode().split()

    def tool(self, *args, cwd=".", env=ENV):
        return subprocess.run([sys.executable, "-I", str(TOOL), *args], cwd=os.path.join(self.r, cwd), env=env,
                              capture_output=True, text=True, timeout=120)

    def bump(self, before, after, cwd=".", env=ENV):
        """HEAD holds BASE's files with `after` laid over them; None deletes."""
        head = {p: v for p, v in {**before, **after}.items() if v is not None}
        b, h = self.commits(before, head)
        r = self.tool(b, h, "0.8.1", "0.9.0", "--json", self.out, cwd=cwd, env=env)
        self.assertIn(r.returncode, (0, 1), r.stderr)
        with open(self.out) as f:
            o = json.load(f)
        self.assertEqual(list(o), ["schema", "base", "head", "old", "new", "files", "notes", "errors", "single_file_digests"])
        self.assertEqual([o[k] for k in list(o)[:5]], ["rustev/bump-labels/v1", b, h, "0.8.1", "0.9.0"])
        self.assertEqual(r.returncode, 1 if o["errors"] else 0)
        files = {f["path"]: f["label"] for f in o["files"]}
        self.assertEqual(len(files), len(o["files"]))
        self.assertLessEqual(set(files.values()), {"mechanical", "timing", "authored", "read"})
        self.single = [(d["digest"], d["path"]) for d in o["single_file_digests"]]
        return files, o["errors"], o["notes"], r.stdout

    def each(self, want, cases):
        """Every {path: (before, after)} in one change, each with the label `want`."""
        files, *_ = self.bump({p: a for p, (a, _) in cases.items()}, {p: b for p, (_, b) in cases.items()})
        self.assertEqual(files, dict.fromkeys(cases, want))

    def versions(self, want, *texts):
        self.each(want, {f"{G}{i}.json": (t.replace("%s", "0.8.1"), t.replace("%s", "0.9.0")) for i, t in enumerate(texts)})

    # What is mechanical.

    def test_a_clean_bump_is_mechanical(self):
        named = '{"name":"rustev-otel","version":"%s"}'
        self.versions("mechanical", CORE, json.dumps({"s": CORE}), named, json.dumps(json.dumps(named)), CORE + "\n" + CORE,
                      '{\r\n"c": "rustev-core/%s"}\r\n')
        paths = [".statecraft/derived/a.json", "crates/rustev-core/tests/golden/a.plan-id", G + "a.jsonl", G + "a.id", G + "a.stdout",
                 G + "left", G + "right", G + "plan", G + "batch", G + "plan-id.txt",
                 "packages/rustev-pkg-support-routing/data/synthetic-example.judgment.json"]
        self.each("mechanical", {p: (f"sha256:{A}\n", f"sha256:{B}\n") for p in paths})

    def test_a_digest_and_one_other_byte_is_read(self):
        self.each("read", {G + "a.json": (f'["{A}",1]', f'["{B}",2]'), G + "b.json": (f'["{A}"]', f'["{B}"]\n'),
                           G + "crlf.json": (f'[\n"{A}"]', f'[\r\n"{B}"]'), G + "value.json": ('{"o":"yes"}', '{"o":"no"}')})

    def test_hex_that_is_not_a_digest_is_read(self):
        texts = ["%sz", "z%s", "%s0", "Z%s"]
        cases = {f"{G}{i}.json": (f'["{t % A}"]', f'["{t % B}"]') for i, t in enumerate(texts)}
        cases.update({G + "short.json": (f'["{A[:40]}"]', f'["{B[:40]}"]'), G + "upper.json": (f'["{A.upper()}"]', f'["{B.upper()}"]'),
                      G + "number.json": ("[%s]" % ("1" * 64), "[%s]" % ("2" * 64))})
        self.each("read", cases)

    def test_a_version_that_is_not_ours_is_authored(self):
        self.versions("authored", '{"d":"rahi %s"}', '{"name":"rahi","version":"%s"}', '{"c":"other-rustev-core/%s"}', '{"version":"%s"}',
                      '{"c":"rustev-core/%s-rc.1"}', '{"c":"rustev-core/%s tail"}', '{"c":"rustev-core/%s\\" tail"}', '{"c":"x\\"rustev-core/%s"}',
                      # Readers that keep the last of two equal keys see another package's version.
                      '{"name":"rustev-core","version":"%s","name":"rahi"}',
                      # A comment is not JSON.
                      '{} // "rustev-core/%s"', '# "rustev-core/%s"', '[NaN,"rustev-core/%s"]')

    def test_a_version_going_elsewhere_is_read(self):
        self.each("read", {G + "a.json": (CORE % "0.8.1", CORE % "0.9.1"), G + "back.json": (CORE % "0.9.0", CORE % "0.8.1"),
                           G + "longer.json": (CORE % "0.8.10", CORE % "0.9.0")})

    def test_sources_and_manifests_are_authored(self):
        # Each fails one condition only: the content is what a fixture may hold.
        names = ("mod.rs", "install", "run.sh", "Makefile", "requirements.txt", "t.py", "a.js", "package.json", "Package.json", "npm-shrinkwrap.json",
                 "tsconfig.build.json", "jsr.json", "bower.json", "deno.jsonc", "deno.json", "a.json\n", "a.json.sh")
        self.each("authored", {f"{G}{i}/{n}": (CORE % "0.8.1", CORE % "0.9.0") for i, n in enumerate(names)})
        paths = ("src/data/pin.json", "x/golden/a.json", "a/" + G + "a.json", "\n" + G + "a.json",
                 "packages/rustev-pkg-support-routing/data/x.json", "packages/rustev-pkg-support-routing/data/synthetic-example.judgment.json/a.json")
        self.each("authored", {p: (f'["{A}"]', f'["{B}"]') for p in paths})
        bad = (f"p {A}\n", '["%s"' % A, '{"k":1,"k":2,"d":"%s"}' % A, "\ufeff[\"%s\"]" % A, f'["{A}"]\n\n[1]')
        self.each("authored", {f"{G}{i}.json": (t, t.replace(A, B)) for i, t in enumerate(bad)})

    def test_the_old_version_left_in_a_changed_file(self):
        self.each("authored", {G + "a.json": ('["rustev-core/0.8.1","rustev-core/0.8.1"]', '["rustev-core/0.9.0","rustev-core/0.8.1"]'),
                               G + "b.json": (f'["v0.8.1","{A}"]', f'["v0.8.1","{B}"]')})

    def test_timing(self):
        fields = ("ended_ms", "dispatched_ms", "elapsed_ms", "queued_ms")
        self.each("timing", {f"{G}{f}.json": ('{"%s":5,"d":"%s"}' % (f, A), '{"%s":61,"d":"%s"}' % (f, B)) for f in fields})
        self.each("authored", {"x/a.json": ('{"ended_ms":5}', '{"ended_ms":6}'), G + "zero.json": ('{"ended_ms":5}', '{"ended_ms":06}')})
        self.each("read", {f"{G}{i}.json": ('{"%s":5}' % f, '{"%s":%s}' % (f, v)) for i, (f, v) in enumerate(
            [("ended_ms", "null"), ("ended_ms", "-6"), ("ended_ms", "6e2"), ("ended_ms", "5.1"), ("other_ms", "6")])})

    # Links, modes, submodules and odd paths.

    def test_a_link_or_an_executable_is_never_mechanical(self):
        x, y = f'["{A}"]', f'["{B}"]'
        self.each("read", {G + "to-link.json": (x, (LINK, y)), G + "from-link.json": ((LINK, x), y), G + "to-exec.json": (x, (SCRIPT, y)),
                           G + "mode-only.json": ("{}", (SCRIPT, "{}")), G + "sub.json": ((SUBMODULE, "1" * 40), (SUBMODULE, "2" * 40)),
                           G + "to-sub.json": (x, (SUBMODULE, "3" * 40))})
        self.each("authored", {G + "link.json": ((LINK, A), (LINK, B)), G + "exec.json": ((SCRIPT, x), (SCRIPT, y))})

    def test_added_deleted_and_moved_files_are_read(self):
        files, *_ = self.bump({G + "a.json": "[1]", G + "gone.json": "[2]", G + "d": "[3]"},
                              {G + "a.json": None, G + "moved.json": "[1]", G + "gone.json": None, G + "new.json": "[4]", G + "d": None, G + "d/left": "[3]"})
        self.assertEqual(files, {G + n: "read" for n in ("a.json", "moved.json", "gone.json", "new.json", "d", "d/left")})

    def test_odd_paths_are_exact_in_json_and_one_line_in_the_listing(self):
        odd = [G + n + ".json" for n in ("a\nerror x", 'q"uote', "tab\t", " sp ace ", "\u00e9", "\u202e", "a -> b", "back\\slash", "*", "-x")]
        files, _, _, text = self.bump(dict.fromkeys(odd, f'["{A}"]'), dict.fromkeys(odd, f'["{B}"]'))
        self.assertEqual(files, dict.fromkeys(odd, "mechanical"))
        self.assertEqual(len(text.splitlines()), 1 + len(odd))
        self.assertTrue(text.isascii())

    def test_a_path_that_is_not_utf8_is_an_error(self):
        files, errors, _, _ = self.bump({"a": "x", b"same\xff": "x"}, {G.encode() + b"\xff.json": "{}", "a": "y"})
        self.assertEqual((files, errors), ({"a": "read"}, [f"changed path b'{G}\\xff.json' is not valid UTF-8"]))

    # Errors and notes.

    def test_swapped_digests_are_an_error(self):
        for a, b in (({"a": [A, B]}, {"a": [B, A]}), ({"a": [A], "b": [B]}, {"a": [B], "b": [A]}), ({"a": [A, B]}, {"a": [B, C]})):
            _, errors, notes, _ = self.bump(*({f"{G}{k}.json": json.dumps(v) for k, v in d.items()} for d in (a, b)))
            self.assertTrue(errors and notes)

    def test_a_digest_conflict_is_an_error(self):
        x, y = G + "a.json", G + "b.json"
        for before, after in (((A, A), (B, C)), ((A, D), (B, B)), ((A, A), (B, A))):
            files, errors, *_ = self.bump(*({x: f'["{p}"]', y: f'["{q}","rustev-core/{v}"]'}
                                            for (p, q), v in ((before, "0.8.1"), (after, "0.9.0"))))
            self.assertIn("maps to 2 digests", errors[0])
            self.assertEqual(files, {x: "authored", y: "authored"})

    def test_a_replaced_digest_left_anywhere_is_an_error(self):
        spots = {"docs/r.md": A, "docs/upper": A.upper(), "docs/url": "sha256%3a" + A, "docs/bin": b"\0\xff" + A.encode(), "docs/long": "0" + A + "f",
                 "docs/link": (LINK, A), A: "x"}
        # Nothing in the tree or the configuration hides one.
        self.git("config", "diff.external", "false")
        self.git("config", "core.attributesFile", "/dev/null")
        hide = {".gitattributes": "* -diff -text filter=x diff=x export-ignore\n"}
        for cwd in (".", "docs"):
            _, errors, *_ = self.bump({G + "a.json": f'["{A}"]', **spots, **hide}, {G + "a.json": f'["{B}"]'}, cwd=cwd)
            self.assertEqual(errors, [f"old digest {A} is still in the tree, in {', '.join(sorted(spots))}"])

    def test_a_digest_that_left_a_read_file_is_an_error_when_it_stays_elsewhere(self):
        for after in ("gone", (SCRIPT, "gone")):
            files, errors, *_ = self.bump({"s.md": f"old {A}", "u.md": A}, {"s.md": after})
            self.assertEqual((files, errors), ({"s.md": "read"}, [f"old digest {A} is still in the tree, in u.md"]))

    def test_notes(self):
        named = '{"name":"%s","version":"0.8.1"}'
        _, errors, notes, _ = self.bump({"u.json": CORE % "0.8.1", "v.json": CORE % "0.8.10", "w.json": named % "rahi", "x.json": named % "rustev-core",
                                         "z.txt": C, G + "a.json": f'["{A}"]'}, {G + "a.json": f'["{C}"]'})
        self.assertEqual((errors, notes), ([], [f"new digest {C} already existed at BASE, in z.txt; it joined {G}a.json",
                                                "u.json still names rustev-core/0.8.1", "x.json still names rustev-core/0.8.1"]))

    def test_a_digest_that_changed_in_one_file_only_is_in_the_json(self):
        two = {G + "z.json": (f'["{A}"]', f'["{C}"]'), G + "a.json": (f'["{D}"]', f'["{B}"]')}
        self.each("mechanical", two)
        self.assertEqual(self.single, [(B, G + "a.json"), (C, G + "z.json")])
        self.each("mechanical", {G + n: (f'["{A}"]', f'["{B}"]') for n in ("a.json", "b.json")})
        self.assertEqual(self.single, [])
        # In a conflict, one new digest for two old ones is in two files.
        x, y = G + "a.json", G + "b.json"
        _, errors, *_ = self.bump({x: f'["{A}"]', y: f'["{D}"]'}, {x: f'["{B}"]', y: f'["{B}"]'})
        self.assertEqual((len(errors), self.single), (1, []))
        # Two old ones replaced by it in the same file: still one file.
        _, errors, *_ = self.bump({x: f'["{A}","{D}"]'}, {x: f'["{B}","{B}"]'})
        self.assertEqual((len(errors), self.single), (1, [(B, x)]))
        # A path without an exact JSON string is in `errors` alone, as for `files`.
        odd = G.encode() + b"\xff.json"
        files, errors, _, _ = self.bump({odd: f'["{A}"]'}, {odd: f'["{B}"]'})
        self.assertEqual((files, len(errors), self.single), ({}, 1, []))

    def test_what_is_printed(self):
        *_, text = self.bump({"d.md": A, "e.json": CORE % "0.8.1", G + "a.json": f'["{A}"]'}, {G + "a.json": f'["{B}"]', "n.txt": "x"})
        self.assertEqual(text.splitlines(), [
            "0.8.1 to 0.9.0: 2 files; mechanical 1, timing 0, authored 0, read 1; 1 digests changed (1 in one file only); 1 errors, 1 notes",
            f"  error old digest {A} is still in the tree, in d.md", "  note e.json still names rustev-core/0.8.1",
            "  read n.txt (added)", f"  mechanical {G}a.json", f"  in one file only: {B} {G}a.json"])

    # The run itself.

    def test_it_reads_the_named_commits_and_nothing_else(self):
        b, h = self.commits({G + "a.json": f'["{A}",1]'}, {G + "a.json": f'["{B}",2]'})
        fake = self.git("hash-object", "-w", "--stdin", data=f'["{B}",1]'.encode()).decode().strip()
        self.git("replace", self.git("rev-parse", f"{h}:{G}a.json").decode().strip(), fake)
        other = os.path.join(self.t.name, "other")
        before = sorted((str(p), p.stat().st_mtime_ns) for p in pathlib.Path(self.r).rglob("*"))
        env = {**ENV, "GIT_DIR": other, "GIT_OBJECT_DIRECTORY": other, "GIT_TRACE": other}
        r = self.tool(b, h, "0.8.1", "0.9.0", "--json", self.out, cwd="docs", env=env)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn(f"  read {G}a.json", r.stdout)
        self.assertEqual(before, sorted((str(p), p.stat().st_mtime_ns) for p in pathlib.Path(self.r).rglob("*")))
        self.assertEqual(sorted(os.listdir(self.t.name)), ["o.json", "r"])

    def test_a_large_file_does_not_stall_it(self):
        big = '["%s",{"s":"%s","h":"%s","n":%s}]'
        rest = (json.dumps("\\" * 1000000)[1:-1], "ab" * 1000000, "1" * 4000)
        many = "[" + ",".join(['"rustev-core/%s"'] * 100000) + "]"
        deep = "[" * 1000000 + f'"{A}"' + "]" * 1000000  # JSON or not, by the reader's own limit
        cases = {G + "a.json": (big % (A, *rest), big % (B, *rest)), G + "b.json": (many.replace("%s", "0.8.1"), many.replace("%s", "0.9.0"))}
        self.each("mechanical", cases)
        self.bump({G + "deep.json": deep}, {G + "deep.json": deep.replace(A, B)})

    def test_it_exits_2_and_labels_nothing_when_it_cannot_run(self):
        b, h = self.commits({"a": "x"}, {"a": "y"})
        blob = self.git("rev-parse", f"{h}:a").decode().strip()
        twice = self.git("mktree", data=f"100644 blob {blob}\ta\n100644 blob {blob}\ta\n".encode()).decode().strip()
        double = self.git("-c", "user.name=t", "-c", "user.email=t@example.invalid", "commit-tree", twice).decode().strip()
        for args in ([h[::-1], h, "0.8.1", "0.9.0"], [b, "nope", "0.8.1", "0.9.0"], [blob, h, "0.8.1", "0.9.0"], [double, h, "0.8.1", "0.9.0"],
                     [b, h, "0.9.0", "0.9.0"], [b, h, "", "0.9.0"], [b, h, "0.8.1", "0.9"], [b], [b, h, "0.8.1", "0.9.0", "--all"]):
            with open(self.out, "w") as f:
                f.write("a list from an earlier run")
            r = self.tool("--json", self.out, *args)
            self.assertEqual((r.returncode, r.stdout, os.path.exists(self.out)), (2, "", False), args)
            self.assertIn("could not run", r.stderr)

    def test_a_missing_object_ends_the_run_and_is_not_fetched(self):
        b, h = self.commits({"a": "x"}, {"a": "y"})
        blob = self.git("rev-parse", f"{h}:a").decode().strip()
        os.unlink(os.path.join(self.r, ".git", "objects", blob[:2], blob[2:]))
        fetched = os.path.join(self.t.name, "fetched")
        for k, v in (("core.repositoryFormatVersion", "1"), ("extensions.partialClone", "origin"), ("remote.origin.promisor", "true"),
                     ("remote.origin.url", f"ext::touch {fetched}"), ("protocol.ext.allow", "always")):
            self.git("config", k, v)
        self.assertEqual(self.tool(b, h, "0.8.1", "0.9.0").returncode, 2)
        self.assertFalse(os.path.exists(fetched))
        subprocess.run(["git", "cat-file", "-p", blob], cwd=self.r, env=ENV, capture_output=True)
        self.assertTrue(os.path.exists(fetched), "the planted remote works")

    def test_the_json_file_is_never_in_the_repository(self):
        b, h = self.commits({"a": "x"}, {"a": "y"})
        for f in ("a", "docs/new.json", ".git/x"):
            r = self.tool(b, h, "0.8.1", "0.9.0", "--json", f)
            self.assertEqual((r.returncode, r.stdout, os.path.exists(os.path.join(self.r, f))), (2, "", False))
        os.symlink(os.path.join(self.t.name, "elsewhere"), self.out)
        self.assertEqual(self.tool(b, h, "0.8.1", "0.9.0", "--json", self.out).returncode, 2)


if __name__ == "__main__":
    unittest.main()
