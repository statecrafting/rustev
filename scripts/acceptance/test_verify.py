"""Negative controls for omitted acceptance and failure propagation."""
import importlib.util
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch
import verify


class PartitionTests(unittest.TestCase):
    def test_exact_partition(self):
        verify.validate(["001", "002"], {"a": ["002"], "b": ["001"]})

    def test_rejects_missing_duplicate_extra_and_empty_groups(self):
        for groups in ({"a": ["001"]}, {"a": ["001", "002", "002"]},
                       {"a": ["001", "002", "003"]},
                       {"a": ["001", "002"], "b": []}):
            with self.subTest(groups=groups), self.assertRaises(ValueError):
                verify.validate(["001", "002"], groups)

    @patch.dict(verify.os.environ, {}, clear=True)
    @patch.object(verify, "ensure_disk", return_value="none")
    @patch.object(verify.subprocess, "run")
    def test_failed_spec_fails_group_and_stops(self, run, _disk):
        run.return_value = subprocess.CompletedProcess([], 2)
        self.assertEqual(verify.run_group(["001", "002"]), 1)
        self.assertEqual(run.call_count, 1)
        self.assertEqual(run.call_args.args[0], ["make", "verify", "VERIFIED_SPECS=001"])

    def test_a_split_spec_counts_once_and_needs_every_part(self):
        verify.validate(["001", "004"], {"a": ["001", "004:1/2"], "b": ["004:2/2"]})
        for parts in (["004:1/2"], ["004:2/2"], ["004:1/1"], ["004:1/2", "004:1/2"],
                      ["004:1/2", "004:2/3"], ["004:1/2", "004:2/2", "004:2/2"],
                      ["004:1/2", "004:2/2", "004"], ["004:0/2", "004:1/2"], ["004:", "004:2/2"]):
            with self.subTest(parts=parts), self.assertRaises(ValueError):
                verify.validate(["004"], {"a": parts})

    def test_only_a_spec_that_reads_the_part_may_split(self):
        with self.assertRaises(ValueError):
            verify.validate(["001"], {"a": ["001:1/2"], "b": ["001:2/2"]})

    @patch.dict(verify.os.environ, {verify.SHARD_ENV: "2/2"}, clear=True)
    @patch.object(verify, "ensure_disk", return_value="none")
    @patch.object(verify.subprocess, "run")
    def test_the_part_reaches_its_own_spec_only(self, run, _disk):
        run.return_value = subprocess.CompletedProcess([], 0)
        self.assertEqual(verify.run_group(["004:1/2", "001"]), 0)
        first, second = run.call_args_list
        self.assertEqual(first.args[0], ["make", "verify", "VERIFIED_SPECS=004"])
        self.assertEqual(first.kwargs["env"], {verify.SHARD_ENV: "1/2"})
        self.assertEqual(second.kwargs["env"], {})


class SeedShardTests(unittest.TestCase):
    def setUp(self):
        path = verify.ROOT / "crates/rustev-eval/mutation/seeds.py"
        spec = importlib.util.spec_from_file_location("eval_seeds", path)
        self.seeds = importlib.util.module_from_spec(spec)
        # No __pycache__ beside the script.
        with patch.object(sys, "dont_write_bytecode", True):
            spec.loader.exec_module(self.seeds)

    def test_the_parts_are_every_seed_exactly_once(self):
        every = self.seeds.control_seeds()
        for n in (1, 2, 3):
            parts = [self.seeds.shard(every, f"{i}/{n}") for i in range(1, n + 1)]
            self.assertCountEqual([x for part in parts for x in part], every)
            sizes = [len(part) for part in parts]
            self.assertLessEqual(max(sizes) - min(sizes), 1)
        self.assertEqual(self.seeds.shard(every, None), every)

    def test_a_malformed_part_is_refused(self):
        for part in ("", "0/2", "3/2", "1", "1/0", "a/b", "-1/2", "1/2/3", "1/99"):
            with self.subTest(part=part), self.assertRaises(ValueError):
                self.seeds.shard(self.seeds.control_seeds(), part)



class DiskFloorTests(unittest.TestCase):
    def setUp(self):
        self.dir = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.dir, True)
        self.target = self.dir / "target"
        (self.target / "debug" / "incremental").mkdir(parents=True)
        env = patch.dict(verify.os.environ, {"CARGO_TARGET_DIR": str(self.target)})
        env.start()
        self.addCleanup(env.stop)

    @patch.object(verify.subprocess, "run")
    def test_above_the_floor_touches_nothing(self, run):
        self.assertEqual(verify.ensure_disk(floor=0), "none")
        self.assertTrue((self.target / "debug" / "incremental").exists())
        run.assert_not_called()

    @patch.object(verify.subprocess, "run")
    def test_incremental_artifacts_go_first(self, run):
        frees = iter([1, 10])
        with patch.object(verify, "free_bytes", side_effect=lambda _p: next(frees)):
            self.assertEqual(verify.ensure_disk(floor=5), "incremental")
        self.assertFalse((self.target / "debug" / "incremental").exists())
        run.assert_not_called()

    @patch.object(verify.subprocess, "run")
    def test_still_below_the_floor_cleans_the_target(self, run):
        run.return_value = subprocess.CompletedProcess([], 0)
        with patch.object(verify, "free_bytes", return_value=1):
            self.assertEqual(verify.ensure_disk(floor=5), "clean")
        self.assertEqual(run.call_args.args[0], ["cargo", "clean"])
        self.assertEqual(run.call_args.kwargs["cwd"], verify.ROOT)

    @patch.object(verify.subprocess, "run")
    def test_a_failed_clean_is_reported(self, run):
        run.return_value = subprocess.CompletedProcess([], 101)
        with patch.object(verify, "free_bytes", return_value=1):
            self.assertEqual(verify.ensure_disk(floor=5), "clean_failed")

    @patch.dict(verify.os.environ, {}, clear=True)
    @patch.object(verify.subprocess, "run")
    def test_every_spec_checks_the_floor_first(self, run):
        run.return_value = subprocess.CompletedProcess([], 0)
        with patch.object(verify, "ensure_disk", return_value="none") as disk:
            self.assertEqual(verify.run_group(["001", "002"]), 0)
        self.assertEqual(disk.call_count, 2)


if __name__ == "__main__":
    unittest.main()
