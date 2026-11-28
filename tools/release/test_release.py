import json
import os
import struct
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from inventory import AuditError, Inventory, checked, rust_graph, sha256
from native import artifact_inventory, ffmpeg_inventory, gnu_link_evidence, pe_imports


def fixture_pe():
    image = bytearray(1024)
    image[:2] = b"MZ"
    struct.pack_into("<I", image, 60, 128)
    image[128:132] = b"PE\0\0"
    struct.pack_into("<HH", image, 132, 0x8664, 1)
    struct.pack_into("<H", image, 148, 240)
    optional = 152
    struct.pack_into("<H", image, optional, 0x20B)
    struct.pack_into("<I", image, optional + 108, 16)
    struct.pack_into("<II", image, optional + 112 + 8, 0x1000, 43)
    struct.pack_into("<II", image, optional + 112 + 8 * 13, 0x1060, 64)
    section = optional + 240
    struct.pack_into("<III", image, section + 12, 0x1000, 512, 512)
    struct.pack_into("<I", image, 512 + 12, 0x1040)
    image[576:587] = b"msvcrt.dll\0"
    struct.pack_into("<II", image, 608, 1, 0x10a0)
    image[672:691] = b"libgcc_s_seh-1.dll\0"
    return image


class EvidenceTests(unittest.TestCase):
    def test_encoder_inventory_selects_the_matching_recipe_and_rejects_mixed_files(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            tools = root / "tools" / "encoder"
            binaries = root / "encoder"
            tools.mkdir(parents=True)
            binaries.mkdir()
            names = ("ffmpeg.exe", "ffprobe.exe", "avcodec-63.dll", "avfilter-12.dll",
                     "avformat-63.dll", "avutil-61.dll", "swresample-7.dll", "swscale-10.dll")
            for profile, suffix in (("P0-B", ""), ("BGM", "-bgm")):
                (tools / f"build{suffix}.sh").write_text(profile, encoding="utf-8")
                hashes = {}
                for name in names:
                    path = binaries / name
                    path.write_bytes(fixture_pe() + profile.encode())
                    hashes[name] = sha256(path)
                (tools / f"binary-sha256{suffix}.json").write_text(json.dumps(hashes), encoding="utf-8")
                report = ffmpeg_inventory(root, Inventory("candidate"), binaries, None)
                self.assertEqual(report["profile"], profile)
                self.assertEqual(report["build_recipe"], f"tools/encoder/build{suffix}.sh")
            (binaries / names[0]).write_bytes(fixture_pe() + b"P0-B")
            with self.assertRaises(AuditError):
                ffmpeg_inventory(root, Inventory("candidate"), binaries, None)

    @unittest.skipUnless(os.name == "nt", "GNU link evidence uses Windows drive paths")
    def test_gnu_map_requires_its_recorded_hash_and_counts_unique_members(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            archive = root / "libgcc.a"
            archive.write_bytes(b"synthetic test archive bytes")
            link_map = root / "app.map"
            paired = f"{archive}(member.o)\n"
            link_map.write_text(f"Archive member included to satisfy reference by file (symbol)\n{paired}{paired}",
                                encoding="utf-8")
            artifact = {
                "status": "inventory_only", "files": {"app.exe": {}},
                "build": {"gnuMapSha256": {link_map.name: sha256(link_map)}},
            }
            rows = gnu_link_evidence([link_map], artifact, root)["app.exe"]["archive_evidence"]
            self.assertEqual(len(rows), 1)
            self.assertEqual(rows[0]["linked_member_count"], 1)
            self.assertEqual(rows[0]["origin"], "rust-toolchain")
            link_map.write_text("unrelated map", encoding="utf-8")
            with self.assertRaisesRegex(AuditError, "recorded build"):
                gnu_link_evidence([link_map], artifact, root)

    def test_runtimeconfig_distinguishes_external_and_included_frameworks(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            name = "app.runtimeconfig.json"
            external = {"name": "Microsoft.WindowsDesktop.App", "version": "10.0.0"}
            config = {"runtimeOptions": {"tfm": "net10.0", "framework": external}}
            (root / name).write_text(json.dumps(config), encoding="utf-8")
            manifest = {"build": "test fixture", "files": [
                {"path": name, "role": "configuration", "provenance": "test fixture"}
            ]}
            runtime = artifact_inventory(root, manifest)["dotnet_runtimeconfig"][name]
            self.assertEqual(runtime["external_frameworks"], [external])
            self.assertEqual(runtime["included_frameworks"], [])

    def test_reads_normal_and_delay_imports(self):
        with tempfile.TemporaryDirectory() as temporary:
            file = Path(temporary) / "fixture.exe"
            file.write_bytes(fixture_pe())
            report = pe_imports(file)
            self.assertEqual(report["machine"], "0x8664")
            self.assertEqual(report["imports"], ["msvcrt.dll"])
            self.assertEqual(report["delay_imports"], ["libgcc_s_seh-1.dll"])
            self.assertEqual(set(report["crt_imports"]), {"windows-msvcrt-import", "mingw-runtime-import"})

    def test_refuses_traversal_and_unlisted_payload_before_hashing(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "README.txt").write_text("Synthetic test notice", encoding="utf-8")
            manifest = {"build": "test fixture", "files": [
                {"path": "README.txt", "role": "documentation", "provenance": "test fixture"}
            ]}
            self.assertEqual(artifact_inventory(root, manifest)["status"], "inventory_only")
            with self.assertRaises(AuditError):
                checked(root, "../unrelated.txt")
            (root / "unlisted.jpg").write_bytes(b"not a photo, synthetic sentinel")
            with patch("native.selected_file", side_effect=AssertionError("must fail before hashing")):
                with self.assertRaises(AuditError):
                    artifact_inventory(root, manifest)

    def test_distinguishes_test_build_and_target_roles(self):
        def package(name, target):
            return {"id": name, "targets": [{"kind": [target]}]}

        def node(name, *deps):
            return {"id": name, "deps": [
                {"pkg": dep, "dep_kinds": [{"kind": kind}]} for dep, kind in deps
            ]}

        document = {
            "packages": [
                package("root", "lib"), package("runtime", "lib"), package("macro", "proc-macro"),
                package("build", "lib"), package("test", "lib"), package("irrelevant", "lib"),
            ],
            "resolve": {"nodes": [
                node("root", ("runtime", None), ("macro", None), ("test", "dev")),
                node("runtime", ("build", "build"), ("irrelevant", "dev")),
                node("macro"), node("build"), node("test"), node("irrelevant"),
            ]},
        }
        _, _, roles, edges = rust_graph(document, "root")
        self.assertEqual(roles["runtime"], {"direct", "target-code"})
        self.assertEqual(roles["macro"], {"direct", "build"})
        self.assertEqual(roles["test"], {"direct", "test"})
        self.assertEqual(roles["build"], {"build"})
        self.assertNotIn("irrelevant", roles)
        self.assertIn(("runtime", "build"), edges)

    def test_keeps_original_notice_bytes_and_local_scope(self):
        with tempfile.TemporaryDirectory() as temporary:
            output = Path(temporary)
            inventory = Inventory("test")
            ref = inventory.add("pkg:cargo/example@1.0", "example", "1.0", declared="MIT OR Apache-2.0")
            inventory.mark(ref, "fixtures/Cargo.toml", "test")
            binary = b"Copyright fixture\r\n\r\n"
            inventory.notices(ref, {"LICENSE-MIT": binary})
            inventory.write(output, "fixture", "x86_64-pc-windows-gnu")
            notice_file = json.loads((output / "test.notice-index.json").read_text(encoding="utf-8"))
            path = notice_file["components"][0]["notices"][0]["stored"]
            self.assertEqual((output / path).read_bytes(), binary)


if __name__ == "__main__":
    unittest.main()
