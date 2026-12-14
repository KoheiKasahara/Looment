"""Keep the public package's readme, notices and pins in step with the code."""

import hashlib
import re
import unittest
from pathlib import Path


REPO = Path(__file__).resolve().parents[2]
README = REPO / "packaging" / "はじめにお読みください.txt"
PACKAGE = REPO / "tools" / "release" / "Package.ps1"


def source(relative):
    return (REPO / relative).read_text(encoding="utf-8")


class PackagingTests(unittest.TestCase):
    def test_readme_is_utf8_with_bom_and_crlf_for_notepad(self):
        data = README.read_bytes()
        self.assertTrue(data.startswith(b"\xef\xbb\xbf"))
        data.decode("utf-8")
        self.assertNotIn(b"\t", data)
        self.assertEqual(data.count(b"\n"), data.count(b"\r\n"))
        self.assertEqual(data.count(b"\r"), data.count(b"\r\n"))

    def test_readme_lists_the_data_folders_the_app_creates(self):
        text = README.read_text(encoding="utf-8-sig")
        namespace = re.search(r'const PERSONAL_NAMESPACE: &str = "([0-9a-f-]{36})";',
                              source("crates/desktop-host/src/main.rs")).group(1)
        # The personal host opens the desktop catalog and workspace under this namespace.
        self.assertIn('format!("LoomentCatalogSandbox-{namespace}")', source("crates/catalog/src/catalog.rs"))
        self.assertIn('"LoomentDesktopDemo"', source("crates/catalog/src/synthetic.rs"))
        self.assertIn('Path.Combine(local, "Looment", "ui-preferences.json")', source("desktop/windows/UiPreferences.cs"))
        self.assertIn('Path.Combine(local, "LoomentDesktopScratch")', source("desktop/windows/HostProcess.cs"))
        for folder in ("Looment", f"LoomentCatalogSandbox-{namespace}", f"LoomentDesktopDemo-{namespace}",
                       "LoomentDesktopScratch"):
            self.assertRegex(text, rf"(?m)^\s+{re.escape(folder)}$")

    def test_readme_quotes_the_messages_and_names_people_will_see(self):
        text = README.read_text(encoding="utf-8-sig")
        self.assertIn('"app_location_unsafe" => "アプリの保存場所を確認できません。', source("desktop/windows/Labels.cs"))
        self.assertIn('const string Executable = "Looment.Desktop.exe";', source("desktop/windows/Program.cs"))
        self.assertIn('Content="バージョン情報"', source("desktop/windows/MainWindow.xaml"))
        self.assertIn('Content="最新版を確認（ブラウザで開く）"', source("desktop/windows/AboutDialog.xaml"))
        for expected in (
            "アプリの保存場所を確認できません", "Looment.Desktop.exe", "「バージョン情報」", "最新版を確認（ブラウザで",
            "https://dotnet.microsoft.com/ja-jp/download/dotnet/10.0",
            "winget install Microsoft.DotNet.DesktopRuntime.10",
            "You must install .NET Desktop Runtime to run this application.",
            "You must install or update .NET to run this application.", "Download it now",
            "https://github.com/KoheiKasahara/Looment/issues", "LICENSE.txt", "THIRD_PARTY_NOTICES.txt",
            "ffmpeg-9.1.tar.xz",
        ):
            self.assertIn(expected, text)

    def test_runtime_minimum_matches_desktop_and_user_guides(self):
        project = source("desktop/windows/Looment.Desktop.csproj")
        minimum = re.search(r"<RuntimeFrameworkVersion>(\d+\.\d+\.\d+)</RuntimeFrameworkVersion>", project).group(1)
        self.assertIn(f"{minimum} 以降", README.read_text(encoding="utf-8-sig"))
        self.assertIn(f"{minimum} 以降", source("README.md"))
        self.assertIn(f"{minimum} 以降", source("site/index.html"))
        self.assertIn(f"[version]'{minimum}'", source("tools/dev/LocalBuild.ps1"))

    def test_runtime_notices_keep_their_pinned_upstream_bytes(self):
        pinned = dict(re.findall(r"^\s+'([^']+)' = '([0-9a-f]{64})'$", PACKAGE.read_text(encoding="utf-8"), re.M))
        folder = REPO / "tools" / "encoder" / "notices"
        self.assertEqual(set(pinned), {path.name for path in folder.iterdir()})
        for name, digest in pinned.items():
            self.assertEqual(hashlib.sha256((folder / name).read_bytes()).hexdigest(), digest, name)

    def test_package_shares_the_source_pin_and_notices_name(self):
        package = PACKAGE.read_text(encoding="utf-8")
        archive = re.search(r"\$FfmpegArchiveSha256 = '([0-9a-f]{64})'", package).group(1)
        self.assertIn(archive, source("tools/encoder/Build-VerifiedSuite.ps1"))
        self.assertIn(f'FFMPEG_ARCHIVE_SHA256 = "{archive}"', source("tools/release/native.py"))
        notices = re.search(r"\$NoticesName = '([^']+)'", package).group(1)
        self.assertIn(f'NoticesFileName = "{notices}"', source("desktop/windows/ReleaseInfo.cs"))


if __name__ == "__main__":
    unittest.main()
