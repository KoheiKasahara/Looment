from contextlib import redirect_stderr, redirect_stdout
from io import StringIO
from pathlib import Path
from subprocess import CompletedProcess
import unittest
from unittest.mock import patch

import check


class PrCheckTests(unittest.TestCase):
    def test_ci_host_fetches_both_locks_before_an_offline_integration(self):
        def run(argv, *args, **kwargs):
            return CompletedProcess(argv, 0, "host: x86_64-pc-windows-gnu", "")

        with patch("check.run", side_effect=run) as commands, patch("check.host_acceptance") as acceptance:
            with patch("check.os.environ", {}), redirect_stdout(StringIO()):
                self.assertEqual(check.main(["--ci-suite", "host"]), 0)
        fetch = [call.args[0] for call in commands.call_args_list if "fetch" in call.args[0]]
        self.assertEqual([Path(argv[-1]).parent.name for argv in fetch], ["catalog", "desktop-host"])
        self.assertTrue(all("--locked" in argv for argv in fetch))
        self.assertIn("--offline", acceptance.call_args.args[2])

    def test_protocol_coverage_counts_unique_lines_from_the_product_only(self):
        report = StringIO("""<coverage><packages>
          <package name="Looment.Desktop"><classes>
            <class filename="desktop/windows/Protocol.cs"><lines>
              <line number="5" hits="0"/><line number="8" hits="0"/></lines></class>
            <class filename="desktop/windows/Protocol.cs"><lines><line number="5" hits="9"/></lines></class>
            <class filename="Other.cs"><lines><line number="3" hits="2"/></lines></class>
          </classes></package>
          <package name="Looment.Desktop.Tests"><classes><class filename="Protocol.cs">
            <lines><line number="800" hits="1"/></lines></class></classes></package>
        </packages></coverage>""")
        self.assertEqual(check.protocol_coverage(report), (1, 2))
        with self.assertRaises(check.AuditError):
            check.protocol_coverage(StringIO("<coverage/>"))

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
