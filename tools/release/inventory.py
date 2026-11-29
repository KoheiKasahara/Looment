"""Resolve source dependencies and retain their packaged license evidence."""

from __future__ import annotations

import ctypes
import hashlib
import json
import os
import re
import stat
import subprocess
import tomllib
from collections import deque
from pathlib import Path
from urllib.parse import quote


MAX_NOTICE = 2 * 1024 * 1024
NOTICE_NAME = re.compile(r"^(licen[cs]e|copying|copyright|notices?|third[_ -]?party[_ -]?notices?)([._ -]|$)", re.I)


class AuditError(Exception):
    """A failed evidence collection step, without absolute paths in its message."""


def run(args, cwd, timeout=120, environment=None):
    try:
        return subprocess.run(
            args,
            cwd=cwd,
            env={name: value for name, value in
                 {**os.environ, "DOTNET_CLI_TELEMETRY_OPTOUT": "1", **(environment or {})}.items()
                 if value is not None},
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            timeout=timeout,
            check=False,
        )
    except FileNotFoundError as error:
        raise AuditError(f"Tool not found: {Path(args[0]).name}") from error
    except subprocess.TimeoutExpired as error:
        raise AuditError(f"Tool timed out: {Path(args[0]).name}") from error


def sha256(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def reparse(path):
    info = path.lstat()
    return path.is_symlink() or bool(getattr(info, "st_file_attributes", 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT)


def local_directory(root):
    root = Path(os.path.abspath(root))
    if os.name == "nt" and (len(root.drive) != 2 or
            ctypes.windll.kernel32.GetDriveTypeW(str(root.anchor)) not in (2, 3)):
        raise AuditError("Evidence must be on a local volume")
    for parent in reversed([root, *root.parents]):
        if reparse(parent):
            raise AuditError("Evidence root contains a redirect")
    if not root.is_dir():
        raise AuditError("Evidence root is not a directory")
    return root


def checked(root, relative):
    """Resolve a named regular file below an explicit local root without following redirects."""
    relative = Path(relative)
    if relative.drive or relative.root or not relative.parts or any(
        part in ("..", ".") or ":" in part for part in relative.parts
    ):
        raise AuditError("Invalid evidence file path")
    path = local_directory(root)
    for part in relative.parts:
        path /= part
        if reparse(path):
            raise AuditError("Evidence file contains a redirect")
    if not path.is_file():
        raise AuditError("Evidence is not a regular file")
    return path


def notice_files(directory, explicit=None):
    """Select public license/notice files only, never scan arbitrary package payloads."""
    try:
        directory = local_directory(directory)
        candidates = [p.name for p in directory.iterdir() if NOTICE_NAME.match(p.name) and not reparse(p) and p.is_file()]
        for name in ("LICENSES", "licenses", "Licenses"):
            folder = directory / name
            if folder.exists() and not reparse(folder) and folder.is_dir():
                candidates.extend(str(Path(name) / p.name) for p in folder.iterdir() if not reparse(p) and p.is_file())
        if explicit:
            candidates.append(explicit)
        files = {}
        for relative in sorted(set(candidates)):
            filename = checked(directory, relative)
            if filename.stat().st_size > MAX_NOTICE:
                raise AuditError("A selected license/notice file exceeded the limit")
            files[Path(relative).as_posix()] = filename.read_bytes()
        return files, None
    except FileNotFoundError:
        return {}, "license_file_or_package_missing"
    except (OSError, AuditError):
        return {}, "license_files_unreadable_or_redirected"


def purl(kind, name, version):
    return f"pkg:{kind}/{quote(name, safe='/')}@{quote(version, safe='')}"


def annotate(values):
    return [{"name": "looment:" + name, "value": str(value)} for name, value in sorted(values.items())]


class Inventory:
    def __init__(self, label):
        self.label = label
        self.components = {}
        self.edges = {}
        self.scope = {}
        self.files = {}
        self.review = []

    def add(self, ref, name, version, *, kind="library", declared=None, values=None):
        component = {"type": kind, "bom-ref": ref, "name": name, "version": version}
        if ref.startswith("pkg:"):
            # Unique instance IDs may add a fragment that is not part of the PURL.
            component["purl"] = ref.split("#", 1)[0]
        if declared:
            # Preserve what the publisher declared without reinterpretation.
            component["licenses"] = [{"license": {"name": declared}}]
        component["properties"] = annotate(values or {})
        if ref in self.components and self.components[ref] != component:
            if {k: v for k, v in self.components[ref].items() if k != "properties"} != {
                k: v for k, v in component.items() if k != "properties"
            }:
                raise AuditError(f"Conflicting metadata for {ref}")
            prior = {p["name"]: p["value"] for p in self.components[ref]["properties"]}
            for property in component["properties"]:
                if property["name"] in prior and prior[property["name"]] != property["value"]:
                    raise AuditError(f"Conflicting provenance for {ref}")
                prior[property["name"]] = property["value"]
            component["properties"] = [{"name": k, "value": v} for k, v in sorted(prior.items())]
        self.components[ref] = component
        self.edges.setdefault(ref, set())
        return ref

    def mark(self, ref, context, role):
        self.scope.setdefault(ref, set()).add((context, role))

    def notices(self, ref, files, error=None):
        if error:
            self.review.append({"ref": ref, "reason": error})
        if not files:
            return
        existing = self.files.setdefault(ref, {})
        for name, contents in files.items():
            if name in existing and existing[name] != contents:
                raise AuditError(f"Conflicting notice bytes for {ref}")
            existing[name] = contents

    def write(self, output, revision, target):
        for ref, component in self.components.items():
            contexts = self.scope.get(ref, set())
            component["properties"].extend(
                {"name": "looment:scope", "value": f"{context}:{role}"}
                for context, role in sorted(contexts)
            )
        doc = {
            "$schema": "https://cyclonedx.org/schema/bom-1.6.schema.json",
            "bomFormat": "CycloneDX",
            "specVersion": "1.6",
            "version": 1,
            "metadata": {
                "component": {
                    "type": "application",
                    "name": f"Looment {self.label} source evidence",
                    "version": revision,
                    "bom-ref": self.label,
                },
                "lifecycles": [{"phase": "pre-build"}],
                "properties": annotate({"target": target, "shipping_state": "unresolved"}),
            },
            "components": [self.components[ref] for ref in sorted(self.components)],
            "dependencies": [
                {"ref": self.label, "dependsOn": sorted(
                    ref for ref, contexts in self.scope.items()
                    if any(role == "project-root" for _, role in contexts)
                )},
                *({"ref": ref, "dependsOn": sorted(self.edges[ref])} for ref in sorted(self.edges)),
            ],
        }
        write_json(output / f"{self.label}.cdx.json", doc)
        self.write_notice(output)

    def write_notice(self, output):
        text = [
            f"Looment — {self.label} license evidence",
            "Generated from local source packages. Review the actual redistribution before use.",
            "",
        ]
        index = []
        for ref in sorted(self.components):
            component = self.components[ref]
            locations = []
            text.append(f"{component['name']} {component['version']} | {ref}")
            text.extend(f"  {context}: {role}" for context, role in sorted(self.scope.get(ref, set())))
            declared = component.get("licenses", [])
            text.extend(f"  Declared: {license['license']['name']}" for license in declared)
            for source_name, contents in sorted(self.files.get(ref, {}).items()):
                digest = hashlib.sha256(contents).hexdigest()
                directory = output / "licenses" / digest
                directory.mkdir(parents=True, exist_ok=True)
                # Content addressing keeps names from external packages out of the output path.
                saved = directory / "notice.txt"
                if not saved.exists():
                    saved.write_bytes(contents)
                relative = saved.relative_to(output).as_posix()
                locations.append({"source_name": source_name, "stored": relative, "sha256": digest})
                text.append(f"  {source_name}: {relative}")
                text.append(contents.decode("utf-8", "replace").rstrip())
            if not locations:
                text.append("  No packaged notice collected. See evidence scope and review.")
            text.append("")
            index.append({"ref": ref, "notices": locations})
        (output / f"THIRD_PARTY_NOTICES.{self.label}.txt").write_text("\n".join(text), encoding="utf-8")
        write_json(output / f"{self.label}.notice-index.json", {"components": index, "review": self.review})


def write_json(path, value):
    path.write_text(json.dumps(value, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")


def cargo_lock(manifest):
    with manifest.with_name("Cargo.lock").open("rb") as stream:
        return tomllib.load(stream)


def rust_graph(document, main):
    """Track target code separately from proc macro, build and test traversal."""
    roles = {main: {"project-root"}}
    packages = {package["id"]: package for package in document["packages"]}
    nodes = {node["id"]: node for node in document["resolve"]["nodes"]}
    pending = deque([(main, "target-code")])
    seen = set()
    edges = set()
    while pending:
        node, role = pending.popleft()
        if (node, role) in seen:
            continue
        seen.add((node, role))
        roles.setdefault(node, set()).add(role)
        for dependency in nodes[node]["deps"]:
            child = dependency["pkg"]
            procedural = any("proc-macro" in target["kind"] for target in packages[child]["targets"])
            direct = node == main
            for kind in dependency["dep_kinds"]:
                edge = kind.get("kind")
                if edge == "dev" and not direct:
                    continue
                if role == "test" or edge == "dev":
                    next_role = "test"
                elif role == "build" or edge == "build" or procedural:
                    next_role = "build"
                else:
                    next_role = "target-code"
                edges.add((node, child))
                if direct:
                    roles.setdefault(child, set()).add("direct")
                pending.append((child, next_role))
    return packages, nodes, roles, edges


def rust_build_features(manifest, cargo, target):
    result = run(
        [*cargo, "tree", "--locked", "--offline", "--prefix", "none",
         "--target", target, "--edges", "normal,build", "--format", "{p}|{f}",
         "--manifest-path", str(manifest)], manifest.parent,
    )
    if result.returncode != 0:
        raise AuditError("Cargo could not resolve the non-test dependency view")
    features = {}
    for row in result.stdout.splitlines():
        if not row.strip() or "|" not in row:
            continue
        package, values = row.split("|", 1)
        parts = package.split()
        if len(parts) < 2 or not parts[1].startswith("v"):
            continue
        identifier = (parts[0], parts[1][1:])
        features.setdefault(identifier, set()).update(
            value.strip() for value in values.removesuffix(" (*)").split(",") if value.strip()
        )
    return features


def rust_inventory(inventory, repo, manifest, cargo, target):
    context = manifest.relative_to(repo).as_posix()
    result = run(
        [*cargo, "metadata", "--locked", "--offline", "--format-version", "1",
         "--filter-platform", target, "--manifest-path", str(manifest)],
        manifest.parent,
        timeout=120,
    )
    if result.returncode != 0:
        raise AuditError(f"Cargo could not resolve {context} with the offline lock")
    document = json.loads(result.stdout)
    main = document["resolve"]["root"]
    if not main:
        raise AuditError(f"Use a package manifest rather than a virtual workspace: {context}")
    lock = cargo_lock(manifest)
    checksums = {
        (row["name"], row["version"], row.get("source")): row["checksum"]
        for row in lock.get("package", []) if "checksum" in row
    }
    packages, nodes, roles, edges = rust_graph(document, main)
    build_view = rust_build_features(manifest, cargo, target)
    refs = {}
    sqlite = []
    for identifier, contexts in roles.items():
        package = packages[identifier]
        name, version = package["name"], package["version"]
        source, directory = package["source"], Path(package["manifest_path"]).parent
        license_name = package["license"]
        if source:
            ref = purl("cargo", name, version)
            values = {"origin": source, "cargo_archive_sha256": checksums.get((name, version, source), "unavailable")}
        else:
            try:
                relative = directory.resolve().relative_to(repo).as_posix()
            except ValueError as error:
                raise AuditError("First-party path dependency is outside the checkout") from error
            ref = purl("generic", name, version)
            values = {"origin": relative, "ownership": "first-party"}
        refs[identifier] = inventory.add(ref, name, version, declared=license_name, values=values)
        active = build_view.get((name, version))
        for role in contexts:
            if active is None and role in {"target-code", "build"}:
                role = "test"
            inventory.mark(ref, context, role)
        if active:
            inventory.mark(ref, context, "build-features=" + ",".join(sorted(active)))
        features = set(nodes[identifier]["features"])
        extra = features - (active or set())
        if extra:
            inventory.mark(ref, context, "resolved-extra-features=" + ",".join(sorted(extra)))
        if source:
            files, problem = notice_files(directory, package["license_file"])
            inventory.notices(ref, files, problem or (None if files else "no_packaged_notice_found"))
        if name == "libsqlite3-sys" and any(
            feature.startswith("bundled") for feature in nodes[identifier]["features"]
        ):
            sqlite.append({"wrapper": ref, "directory": directory, "context": context,
                           "scope": "target-build" if active and any(value.startswith("bundled") for value in active) else "test", "features": sorted(features)})
    for parent, child in edges:
        inventory.edges[refs[parent]].add(refs[child])
    return sqlite


def npm_inventory(inventory, repo, lock_path):
    lock = json.loads(lock_path.read_text(encoding="utf-8"))
    context = lock_path.relative_to(repo).as_posix()
    entries = lock["packages"]
    if lock.get("lockfileVersion") != 3:
        raise AuditError("npm inventory requires a lockfile v3")
    root = inventory.add(purl("generic", lock["name"], lock["version"]), lock["name"], lock["version"])
    inventory.mark(root, context, "project-root")
    refs = {"": root}
    for directory, item in entries.items():
        if not directory:
            continue
        if not directory.startswith("node_modules/"):
            raise AuditError("Unexpected npm lock package path")
        name = item.get("name") or directory.rsplit("node_modules/", 1)[-1]
        version = item["version"]
        installed = lock_path.parent / directory
        present = (installed / "package.json").is_file()
        values = {
            "origin": item.get("resolved", "unavailable"),
            "archive_integrity": item.get("integrity", "unavailable"),
            "windows_cache_present": str(present),
            "os_filter": ",".join(item.get("os", [])),
            "cpu_filter": ",".join(item.get("cpu", [])),
            "libc_filter": ",".join(item.get("libc", [])),
        }
        ref = purl("npm", name, version) + "#" + directory
        declared = item.get("license")
        if present:
            installed_manifest = json.loads(checked(installed, "package.json").read_text(encoding="utf-8"))
            if installed_manifest.get("name") != name or installed_manifest.get("version") != version:
                raise AuditError("Installed npm metadata disagrees with the lock")
            observed_license = installed_manifest.get("license")
            if declared and observed_license and declared != observed_license:
                inventory.review.append({"ref": ref, "reason": "npm_license_metadata_differs"})
            declared = declared or (observed_license if isinstance(observed_license, str) else None)
        inventory.add(ref, name, version, declared=declared, values=values)
        refs[directory] = ref
        inventory.mark(ref, context, "build" if item.get("dev") else "target-code")
        if item.get("optional"):
            inventory.mark(ref, context, "optional")
        if present:
            files, problem = notice_files(installed)
            inventory.notices(ref, files, problem or (None if files else "no_packaged_notice_found"))

    def resolve(directory, peer):
        while directory:
            option = f"{directory}/node_modules/{peer}"
            if option in refs:
                return refs[option]
            directory = directory.rpartition("/node_modules/")[0]
        return refs.get("node_modules/" + peer)

    for directory, item in entries.items():
        for key in ("dependencies", "devDependencies", "optionalDependencies", "peerDependencies"):
            for name in item.get(key, {}):
                child = resolve(directory, name)
                if child:
                    inventory.edges[refs[directory]].add(child)
                    if not directory:
                        inventory.mark(child, context, "direct")
                else:
                    inventory.review.append({"ref": refs[directory], "reason": f"npm_unresolved_{key}:{name}"})
