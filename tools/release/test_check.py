from contextlib import redirect_stderr, redirect_stdout
from io import StringIO
from subprocess import CompletedProcess
import unittest
from unittest.mock import patch

import check


class PrCheckTests(unittest.TestCase):
    def test_filtered_media_suite_needs_actual_test_results(self):
        checks = check.Checks(30)
        empty = CompletedProcess([], 0, "test result: ok. 0 passed; 0 failed", "")
        with patch("check.run", return_value=empty), redirect_stdout(StringIO()), redirect_stderr(StringIO()):
            self.assertFalse(checks.step("video", ["cargo", "test"], expected_lines=["test video ... ok"]))
        self.assertEqual(checks.failures, ["video"])

    def test_format_failure_still_runs_unit_tests_and_build_and_fails_the_check(self):
        def run(argv, *args, **kwargs):
            if argv[0] == "rustc":
                return CompletedProcess(argv, 0, "host: x86_64-pc-windows-gnu", "")
            return CompletedProcess(argv, int("fmt" in argv), "", "")

        with patch("check.run", side_effect=run) as commands, redirect_stdout(StringIO()), redirect_stderr(StringIO()):
            status = check.main(["--manifest", "crates/frames/Cargo.toml"])
        self.assertEqual(status, 1)
        cargo = [call.args[0][1] for call in commands.call_args_list if call.args[0][0] == "cargo"]
        self.assertEqual(cargo, ["fmt", "test", "build"])

    def test_failing_wpf_mode_does_not_skip_the_other_modes(self):
        def run(argv, *args, **kwargs):
            return CompletedProcess(argv, int("--welcome-guide" in argv), "", "")

        checks = check.Checks(30)
        with patch("check.run", side_effect=run) as commands, redirect_stdout(StringIO()):
            check.check_wpf(checks, 2)
        self.assertEqual(checks.failures, ["WPF welcome guide"])
        launches = [call.args[0] for call in commands.call_args_list
                    if call.args[0][0].endswith("Looment.Desktop.Tests.exe")]
        self.assertEqual([argv[1:] for argv in launches],
                         [[], ["--welcome-guide"], ["--simple-mode"], ["--about"]])

    def test_wpf_build_failure_never_executes_a_stale_binary(self):
        checks = check.Checks(30)
        with patch("check.run", side_effect=[CompletedProcess([], 0, "", ""), CompletedProcess([], 1, "", "")]) as commands:
            with redirect_stdout(StringIO()):
                check.check_wpf(checks, 2)
        self.assertEqual(commands.call_count, 2)
        self.assertEqual(checks.failures, ["WPF acceptance build"])
