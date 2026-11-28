"""Inspect the selected Windows artifacts and native source notices without running binaries."""

from __future__ import annotations

import hashlib
import json
import os
import re
import struct
import tarfile
import xml.etree.ElementTree as ET
from pathlib import Path

from inventory import AuditError, MAX_NOTICE, checked, notice_files, purl, reparse, run, sha256


FFMPEG_VERSION = "9.1"
FFMPEG_COMMIT = "74e4393595cf2b5857f0da925c4e0dd74ea306e5"
FFMPEG_ARCHIVE_SHA256 = "1a4d394ae63d190a526cd052eb4415c156b5c5e2df37efab41a7de0b8fde2433"
SDK_NOTICE_FILES = ("LICENSE.txt", "ThirdPartyNotices.txt")
PACKAGE_EXTENSIONS = {
    ".exe", ".dll", ".msi", ".msix", ".cab", ".zip", ".json", ".txt", ".md",
    ".pdb", ".ico", ".xz", ".asc", ".config",
}
PACKAGE_ROLES = {"looment", "third-party", "prerequisite", "documentation", "configuration", "symbols"}


def pe_imports(file):
    """Read only the PE headers and import/optional delay import descriptors."""
    size = file.stat().st_size
    with file.open("rb") as stream:
        def read(offset, count):
            if offset < 0 or offset + count > size:
                raise AuditError("Truncated PE data")
            stream.seek(offset)
            data = stream.read(count)
            if len(data) != count:
                raise AuditError("Truncated PE data")
            return data

        dos = read(0, 64)
        if dos[:2] != b"MZ":
            raise AuditError("Expected a Windows PE executable")
        header, = struct.unpack_from("<I", dos, 60)
        coff = read(header, 24)
        if coff[:4] != b"PE\0\0":
            raise AuditError("Invalid PE signature")
        machine, sections = struct.unpack_from("<HH", coff, 4)
        opt_size, = struct.unpack_from("<H", coff, 20)
        if not 1 <= sections <= 96 or not 96 <= opt_size <= 4096:
            raise AuditError("Invalid PE headers")
        optional = read(header + 24, opt_size)
        magic, = struct.unpack_from("<H", optional)
        if magic == 0x20B:
            directories, image_base = 112, struct.unpack_from("<Q", optional, 24)[0]
        elif magic == 0x10B:
            directories, image_base = 96, struct.unpack_from("<I", optional, 28)[0]
        else:
            raise AuditError("Unknown PE optional header format")
        if len(optional) < directories:
            raise AuditError("Truncated PE optional header")
        directory_count, = struct.unpack_from("<I", optional, directories - 4)
        directory_count = min(directory_count, (len(optional) - directories) // 8)

        section_ranges = []
        text_section = None
        for index in range(sections):
            entry = read(header + 24 + opt_size + index * 40, 40)
            address, raw_size, pointer = struct.unpack_from("<III", entry, 12)
            section_ranges.append((address, raw_size, pointer))
            if entry[:8].rstrip(b"\0") == b".text" and 0 < raw_size <= 32 * 1024 * 1024:
                text_section = hashlib.sha256(read(pointer, raw_size)).hexdigest()

        def mapped(address):
            for start, size_on_disk, offset in section_ranges:
                if start <= address < start + size_on_disk:
                    return offset + address - start, start + size_on_disk - address
            raise AuditError("PE import address is not in a raw section")

        def names(index, width, name_at, delayed=False):
            if directory_count <= index:
                return []
            address, length = struct.unpack_from("<II", optional, directories + index * 8)
            if not address or not length:
                return []
            if not width <= length <= 4 * 1024 * 1024:
                raise AuditError("Invalid PE import table size")
            position, available = mapped(address)
            if available < length:
                raise AuditError("PE import table exceeds its section")
            result = set()
            for number in range(min(length // width, 4096)):
                descriptor = read(position + width * number, width)
                if not any(descriptor):
                    return sorted(result)
                name, = struct.unpack_from("<I", descriptor, name_at)
                if delayed and not descriptor[0] & 1:
                    name -= image_base
                offset, available = mapped(name)
                value, delimiter, _ = read(offset, min(available, 260)).partition(b"\0")
                if not delimiter or not re.fullmatch(rb"[a-zA-Z0-9_. +-]{1,255}", value):
                    raise AuditError("Invalid PE import name")
                result.add(value.decode("ascii").lower())
            raise AuditError("Unterminated PE import table")

        normal = names(1, 20, 12)
        delay = names(13, 32, 4, delayed=True)
        diagnostics = {}
        for dll in normal + delay:
            runtime = None
            if dll.startswith(("vcruntime", "msvcp")):
                runtime = "vc-runtime-import"
            elif dll in {"msvcrt.dll"}:
                runtime = "windows-msvcrt-import"
            elif dll == "ucrtbase.dll" or dll.startswith("api-ms-win-crt-"):
                runtime = "windows-ucrt-import"
            elif dll.startswith(("libgcc_s", "libstdc++", "libwinpthread")):
                runtime = "mingw-runtime-import"
            if runtime:
                diagnostics.setdefault(runtime, set()).add(dll)
        return {
            "machine": f"0x{machine:04x}",
            "text_section_sha256": text_section,
            "imports": normal,
            "delay_imports": delay,
            "crt_imports": {name: sorted(values) for name, values in sorted(diagnostics.items())},
        }


def selected_file(file, role, provenance):
    row = {"role": role, "provenance": provenance, "size": file.stat().st_size, "sha256": sha256(file)}
    if file.suffix.lower() in {".exe", ".dll"}:
        try:
            row["pe"] = pe_imports(file)
        except AuditError as error:
            row["pe_review"] = str(error)
    return row


def artifact_inventory(directory, manifest):
    if not 1 <= len(manifest["files"]) <= 2048:
        raise AuditError("Package manifest file count exceeds its limit")
    listed = {}
    for item in manifest["files"]:
        path = Path(item["path"])
        if path.suffix.lower() not in PACKAGE_EXTENSIONS or item["role"] not in PACKAGE_ROLES:
            raise AuditError("Unapproved file type or role in artifact manifest")
        if not item.get("provenance", "").strip():
            raise AuditError("Artifact provenance is required")
        name = path.as_posix()
        if name.casefold() in listed:
            raise AuditError("Duplicate artifact manifest file")
        listed[name.casefold()] = (name, checked(directory, path), item)

    seen = set()
    # Look at names only. Stop before hashing if staging has any unexpected data.
    for root, dirs, files in os.walk(directory, followlinks=False):
        for name in dirs:
            if reparse(Path(root) / name):
                raise AuditError("Artifact staging has a redirected directory")
        for name in files:
            relative = (Path(root) / name).relative_to(directory).as_posix().casefold()
            if relative not in listed or reparse(Path(root) / name):
                raise AuditError("Artifact staging has an unlisted or redirected file")
            seen.add(relative)
    if seen != set(listed):
        raise AuditError("Artifact staging does not match the explicit manifest")
    if not seen:
        raise AuditError("Artifact staging lacks files")
    files = {}
    for name, file, item in sorted(listed.values()):
        row = selected_file(file, item["role"], item["provenance"])
        if item.get("sha256") and item["sha256"] != row["sha256"]:
            raise AuditError("Artifact differs from its recorded build hash")
        files[name] = row
    return {
        "status": "inventory_only",
        "dotnet_runtimeconfig": runtime_configurations(listed),
        "build": manifest["build"],
        "files": files,
        "native_attribution": "PE imports only; inspect static linker inputs and runtime-loaded modules separately",
    }


def runtime_configurations(files):
    result = {}
    for name, file, _ in files.values():
        if not name.lower().endswith(".runtimeconfig.json"):
            continue
        if file.stat().st_size > 1024 * 1024:
            raise AuditError("Runtime configuration exceeded the evidence limit")
        runtime = json.loads(file.read_text(encoding="utf-8"))["runtimeOptions"]
        frameworks = runtime.get("frameworks", []) + ([runtime["framework"]] if "framework" in runtime else [])
        result[name] = {
            "target_framework": runtime.get("tfm"),
            "external_frameworks": [{"name": row["name"], "version": row["version"]} for row in frameworks],
            "included_frameworks": [
                {"name": row["name"], "version": row["version"]}
                for row in runtime.get("includedFrameworks", [])
            ],
            "roll_forward": runtime.get("rollForward"),
        }
    return result


GNU_MAP_INPUT = re.compile(
    r"^([A-Za-z]:[/\\].*?[/\\](libstd-[a-f0-9]+\.rlib|"
    r"libgcc(?:_eh)?\.a|libmingw(?:32|ex)\.a|lib(?:libsqlite3_sys-[a-f0-9]+\.rlib|sqlite3\.a)))"
    r"\(([^)]+)\)\s*$",
    re.I,
)
PINNED_GNU_NOTICES = {
    "GCC-COPYING3": "8ceb4b9ee5adedde47b31e975c1d90c73ad27b6b165a1dcd80c7c545eb65b903",
    "GCC-COPYING.RUNTIME": "9d6b43ce4d8de0c878bf16b54d8e7a10d9bd42b75178153e3af6a815bdc90f74",
    "COPYING.MinGW-w64-runtime.txt": "e9b2dc02451ea29092a1f25fa0f3c07207ed421f1807dffb0c4e6dce69dee7bd",
}


def gnu_link_evidence(paths, artifact, rust_root):
    """Record selected actual archive members, keeping raw local paths out of reports."""
    if not paths:
        return {}
    if artifact["status"] != "inventory_only":
        raise AuditError("Supply the matching artifact stage and manifest for GNU maps")
    expected = artifact["build"].get("gnuMapSha256", {})
    reports = {}
    for value in paths:
        path = checked(value.absolute().parent, value.name)
        name = path.with_suffix(".exe").name
        if name not in artifact["files"] or name in reports or path.name not in expected:
            raise AuditError("GNU map is not listed for a unique staged executable")
        if path.stat().st_size > 64 * 1024 * 1024 or sha256(path) != expected[path.name]:
            raise AuditError("GNU map differs from the recorded build")
        used = {}
        with path.open(encoding="utf-8", errors="replace") as stream:
            if "Archive member included" not in stream.readline():
                raise AuditError("Expected GNU ld archive input evidence")
            for line in stream:
                if line.startswith(("Discarded input sections", "Memory Configuration", "Linker script")):
                    break
                found = GNU_MAP_INPUT.fullmatch(line)
                if found:
                    path_text, archive, member = found.groups()
                    used.setdefault((Path(path_text), archive), set()).add(member)
        if not used:
            raise AuditError("GNU map does not identify used archives")
        libraries = []
        for (file, archive), members in sorted(used.items()):
            archive_path = checked(file.parent, file.name)
            libraries.append({
                "archive": archive, "sha256": sha256(archive_path),
                "origin": "rust-toolchain" if archive_path.is_relative_to(rust_root) else "local-build",
                "linked_member_count": len(members),
            })
        reports[name] = {"map_sha256": expected[path.name], "archive_evidence": libraries}
    return reports


def record_rust_native_notices(inventory, reports, rust_root, rust_version, notice_directory):
    if notice_directory and rust_version != "1.100.0":
        raise AuditError("The pinned GNU runtime notices only apply to Rust 1.100.0")
    components = (
        ("libstd-", "rust-std", rust_version, "Apache-2.0 OR MIT",
         "https://github.com/rust-lang/rust", ()),
        ("libgcc", "gcc-runtime", "14.2.0", "GPL-3.0-or-later WITH GCC-exception-3.1",
         "https://github.com/gcc-mirror/gcc/tree/releases/gcc-14.2.0", ("GCC-COPYING3", "GCC-COPYING.RUNTIME")),
        ("libmingw", "mingw-w64-runtime", "12.0.0", "See upstream MinGW-w64 runtime notices",
         "https://github.com/mingw-w64/mingw-w64/tree/v12.0.0", ("COPYING.MinGW-w64-runtime.txt",)),
    )
    for prefix, package, version, declared, source, notice_names in components:
        executables = {
            name for name, report in reports.items()
            if any(row["archive"].startswith(prefix) and row["origin"] == "rust-toolchain"
                   for row in report["archive_evidence"])
        }
        if not executables:
            continue
        if notice_names and rust_version != "1.100.0":
            version, declared, source = f"rust-toolchain-{rust_version}", None, "https://github.com/rust-lang/rust"
        ref = inventory.add(purl("generic", package, version), package, version, declared=declared,
                            values={"source": source, "distribution": f"Rust {rust_version} Windows GNU"})
        for name in executables:
            inventory.mark(ref, name, "statically-linked-runtime")
        files = {}
        if package == "rust-std":
            try:
                notice = checked(rust_root, "share/doc/rust/COPYRIGHT-library.html")
                if notice.stat().st_size <= MAX_NOTICE:
                    files[notice.name] = notice.read_bytes()
            except FileNotFoundError:
                pass
        elif notice_directory:
            for name in notice_names:
                notice = checked(notice_directory, name)
                if notice.stat().st_size > MAX_NOTICE or sha256(notice) != PINNED_GNU_NOTICES[name]:
                    raise AuditError("GNU runtime notice bytes differ from pinned upstream")
                files[name] = notice.read_bytes()
        inventory.notices(ref, files, None if files else "linked_runtime_notice_needs_review")


def ffmpeg_inventory(repo, inventory, binaries, archive, nm=None):
    ref = inventory.add(
        purl("generic", "ffmpeg", FFMPEG_VERSION),
        "FFmpeg", FFMPEG_VERSION, declared="LGPL-2.1-or-later",
        values={"source_commit": FFMPEG_COMMIT, "source_archive_sha256": FFMPEG_ARCHIVE_SHA256},
    )
    if inventory.label == "candidate":
        inventory.mark(ref, "windows-encoder", "verified-suite" if binaries else "source-observation")
    else:
        inventory.mark(ref, "tools/encoder", "external-tested-suite")
    recipe_path = "tools/encoder/build.sh"
    expected = json.loads(checked(repo, "tools/encoder/binary-sha256.json").read_text(encoding="utf-8"))
    profile = "P0-B"
    rows = {}
    if binaries:
        rows = {name: selected_file(checked(binaries, name), "third-party", f"FFmpeg {FFMPEG_VERSION}")
                for name in sorted(expected)}
        observed = {name: row["sha256"] for name, row in rows.items()}
        if observed != expected:
            soundtrack = json.loads(checked(repo, "tools/encoder/binary-sha256-bgm.json").read_text(encoding="utf-8"))
            if observed != soundtrack:
                raise AuditError("FFmpeg suite differs from the registered encoder hashes")
            profile, recipe_path, expected = "BGM", "tools/encoder/build-bgm.sh", soundtrack
    result = {
        "profile": profile,
        "version": FFMPEG_VERSION,
        "source_commit": FFMPEG_COMMIT,
        "upstream": "https://ffmpeg.org/releases/ffmpeg-9.1.tar.xz",
        "source_archive_sha256": FFMPEG_ARCHIVE_SHA256,
        "source_archive_verified_locally": False,
        "build_recipe": recipe_path,
        "build_recipe_sha256": sha256(checked(repo, recipe_path)),
        "expected_suite": expected,
        "status": "recorded_poc_provenance",
    }
    if binaries:
        result["verified_local_files"] = rows
        result["status"] = "local_external_suite_verified"
        if nm:
            result["static_symbol_evidence"] = {}
            for executable in ("ffmpeg", "ffprobe"):
                debug = checked(binaries, f"{executable}_g.exe")
                delivered_code = result["verified_local_files"][f"{executable}.exe"]["pe"]["text_section_sha256"]
                debug_code = pe_imports(debug)["text_section_sha256"]
                evidence = {"debug_and_verified_text_match": bool(delivered_code and delivered_code == debug_code)}
                if evidence["debug_and_verified_text_match"]:
                    scan = run([str(nm), "--defined-only", str(debug)], binaries, timeout=20)
                    if scan.returncode != 0:
                        raise AuditError("Could not read verified FFmpeg debug symbols")
                    known = {"___chkstk_ms", "__gcc_register_frame", "__mingw_fprintf"}
                    evidence["static_symbols"] = sorted({
                        tokens[-1] for line in scan.stdout.splitlines() if len(tokens := line.split()) == 3
                        and tokens[1] == "T" and tokens[-1] in known
                    })
                result["static_symbol_evidence"][executable] = evidence
    if archive:
        archive = checked(archive.parent, archive.name)
        if archive.stat().st_size > 128 * 1024 * 1024 or sha256(archive) != FFMPEG_ARCHIVE_SHA256:
            raise AuditError("FFmpeg source archive differs from the authenticated source archive")
        files = {}
        with tarfile.open(archive, "r:xz") as tar:
            for name in ("COPYING.LGPLv2.1", "LICENSE.md", "CREDITS"):
                member = tar.getmember(f"ffmpeg-{FFMPEG_VERSION}/{name}")
                if not member.isfile() or not 0 < member.size <= MAX_NOTICE:
                    raise AuditError("Invalid notice member in authenticated FFmpeg source")
                with tar.extractfile(member) as stream:
                    files[name] = stream.read(MAX_NOTICE + 1)
        inventory.notices(ref, files)
        result["source_archive_verified_locally"] = True
    else:
        inventory.notices(ref, {}, "authenticated_ffmpeg_source_archive_not_supplied")
    return result


def sqlite_inventory(inventory, requests):
    results = []
    for entry in requests:
        if any("sqlcipher" in feature for feature in entry["features"]):
            raise AuditError("SQLCipher requires a separate native source audit")
        path = checked(entry["directory"], "sqlite3/sqlite3.c")
        if path.stat().st_size > 32 * 1024 * 1024:
            raise AuditError("SQLite amalgamation exceeds the evidence limit")
        contents = path.read_bytes()
        version = re.search(rb'^#define SQLITE_VERSION\s+"([^"]+)"', contents, re.M)
        source_id = re.search(rb'^#define SQLITE_SOURCE_ID\s+"([^"]+)"', contents, re.M)
        dedication_start = contents.find(b"The author disclaims copyright", 0, 8192)
        if version is None or source_id is None or dedication_start < 0:
            raise AuditError("Could not identify the vendored SQLite source and notice")
        begin = contents.rfind(b"/*", 0, dedication_start)
        end = contents.find(b"*/", dedication_start, 8192)
        if begin < 0 or end < 0:
            raise AuditError("Could not find the SQLite public-domain notice")
        version, source_id = version.group(1).decode("ascii"), source_id.group(1).decode("ascii")
        digest = hashlib.sha256(contents).hexdigest()
        ref = inventory.add(
            purl("generic", "sqlite", version), "SQLite", version, declared="Public domain",
            values={
                "source": "https://sqlite.org/copyright.html",
                "sqlite_source_id": source_id,
                "amalgamation_sha256": digest,
            },
        )
        inventory.mark(ref, entry["context"], entry["scope"])
        inventory.edges[entry["wrapper"]].add(ref)
        inventory.notices(ref, {"sqlite3.c public-domain notice": contents[begin:end + 2]})
        results.append({
            "wrapper": entry["wrapper"], "component": ref, "version": version,
            "source_id": source_id, "amalgamation_sha256": digest,
            "context": entry["context"], "scope": entry["scope"],
        })
    return results


def dotnet_inventory(inventory, root, projects, dotnet):
    if not projects:
        return {"status": "no_dotnet_project_selected"}
    result = run([dotnet, "--list-runtimes"], root, timeout=20)
    installed = []
    if result.returncode == 0:
        for line in result.stdout.splitlines():
            match = re.fullmatch(r"(Microsoft\.(?:NETCore|WindowsDesktop)\.App) ([^ ]+) \[(.*)\]", line)
            if match:
                framework, version, path = match.groups()
                prefix = Path(path)
                ref = inventory.add(purl("generic", framework, version), framework, version, kind="framework",
                                    values={"source": "https://dotnet.microsoft.com/en-us/download/dotnet"})
                inventory.mark(ref, "installed-host", "external-prerequisite-observation")
                files = {}
                # The locally installed license/notice at dotnet root is separate
                # from a final runtime package's redistributable notice payload.
                for filename in SDK_NOTICE_FILES:
                    try:
                        notice = checked(prefix.parent.parent, filename)
                        if notice.stat().st_size <= MAX_NOTICE:
                            files[filename] = notice.read_bytes()
                    except FileNotFoundError:
                        continue
                inventory.notices(ref, files, "runtime_distribution_notice_requires_exact_package_review")
                installed.append({"name": framework, "version": version})
    reports = []
    for project in projects:
        context = project.relative_to(root).as_posix()
        properties = ET.parse(project).getroot()
        version = properties.findtext(".//Version") or "1.0.0"
        ref = inventory.add(purl("generic", project.stem, version), project.stem, version,
                            kind="application", values={"project": context})
        inventory.mark(ref, context, "project-root")
        lock_path = checked(project.parent, "packages.lock.json")
        lock = json.loads(lock_path.read_text(encoding="utf-8"))
        report = {"project": context, "lock_sha256": sha256(lock_path), "frameworks": {}}
        for framework, deps in lock["dependencies"].items():
            report["frameworks"][framework] = len(deps)
            for name, package in deps.items():
                if package.get("type") == "Project":
                    continue
                version = package.get("resolved")
                if not version:
                    raise AuditError("NuGet package is unresolved in the lock")
                package_ref = inventory.add(purl("nuget", name, version), name, version,
                                    values={"nuget_content_hash": package.get("contentHash", "unavailable")})
                inventory.mark(package_ref, f"{context}/{framework}", package["type"].lower())
                inventory.edges[ref].add(package_ref)
                cache = Path(os.environ.get("NUGET_PACKAGES", Path.home() / ".nuget" / "packages"))
                directory = cache / name.lower() / version.lower()
                files, problem = notice_files(directory)
                inventory.notices(package_ref, files, problem or (None if files else "nuget_notice_needs_review"))
        reports.append(report)
    return {"status": "lock_and_runtime_observation", "installed": installed, "projects": reports}
