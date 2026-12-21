#!/usr/bin/env python3
"""Synchronize workspace-inherited crate versions in Cargo.lock.

Release Please updates ``[workspace.package].version`` in ``Cargo.toml`` via
the ``simple`` release strategy and ``x-release-please-version`` annotation,
which leaves ``Cargo.lock`` at the previous version. This script updates only
the ``version = "..."`` field of path-local workspace packages that inherit
``version.workspace = true``, avoiding full dependency re-resolution (which
can flip ambiguous ``windows-sys`` edges and trip Lockfile Drift).
"""

from __future__ import annotations

import argparse
from pathlib import Path
import re
import sys
import tomllib


VERSION_PATTERN = re.compile(r"^[0-9]+\.[0-9]+\.[0-9]+(?:[-+][0-9A-Za-z.-]+)?$")
PACKAGE_HEADER_PATTERN = re.compile(r"(?m)^\[\[package\]\]\r?$")
NAME_PATTERN = re.compile(r'(?m)^name = "([^"]+)"\r?$')
VERSION_LINE_PATTERN = re.compile(r'(?m)^(version = ")([^"]+)("\r?)$')
SOURCE_PATTERN = re.compile(r"(?m)^source = ")
QUALIFIED_DEP_PATTERN = re.compile(r'(?m)^ "([A-Za-z0-9_-]+) [0-9][^"]*",?\r?$')


def read_workspace_version(cargo_toml_text: str) -> str:
    """Extract and validate ``[workspace.package].version`` from Cargo.toml."""

    data = tomllib.loads(cargo_toml_text)
    version = data.get("workspace", {}).get("package", {}).get("version")
    if not isinstance(version, str) or not VERSION_PATTERN.fullmatch(version):
        raise ValueError(f"invalid or missing [workspace.package].version: {version!r}")
    return version


def _collect_path_deps(data: dict[str, object], manifest_dir: Path) -> list[Path]:
    """Extract local ``path`` dependency Cargo.toml locations from parsed TOML."""

    paths: list[Path] = []
    sections: list[object] = [
        data.get("dependencies"),
        data.get("dev-dependencies"),
        data.get("build-dependencies"),
        data.get("workspace", {}).get("dependencies")
        if isinstance(data.get("workspace"), dict)
        else None,
    ]
    targets = data.get("target")
    if isinstance(targets, dict):
        for target_cfg in targets.values():
            if isinstance(target_cfg, dict):
                sections.extend(
                    (
                        target_cfg.get("dependencies"),
                        target_cfg.get("dev-dependencies"),
                        target_cfg.get("build-dependencies"),
                    )
                )

    for section in sections:
        if not isinstance(section, dict):
            continue
        for spec in section.values():
            if isinstance(spec, dict) and isinstance(spec.get("path"), str):
                paths.append((manifest_dir / spec["path"] / "Cargo.toml").resolve())
    return paths


def load_workspace_inherited_packages(workspace_toml_path: Path) -> set[str]:
    """Return names of workspace crates that declare ``version.workspace = true``.

    Walks ``[workspace].members``, ``[workspace.dependencies]``, and transitive
    local ``path`` dependencies so crates pulled in via path dependency (even
    when omitted from ``workspace.members``) are included.
    """

    root_manifest = workspace_toml_path.resolve()
    root_dir = root_manifest.parent
    root_data = tomllib.loads(root_manifest.read_text(encoding="utf-8"))
    members = root_data.get("workspace", {}).get("members", [])
    if not isinstance(members, list):
        raise ValueError("workspace.members must be a list")

    pending: list[Path] = [root_manifest]
    for member in members:
        if not isinstance(member, str):
            raise ValueError(f"workspace member must be a string: {member!r}")
        if any(char in member for char in "*?["):
            pending.extend(
                path.resolve() for path in sorted(root_dir.glob(f"{member}/Cargo.toml"))
            )
        else:
            pending.append((root_dir / member / "Cargo.toml").resolve())

    visited: set[Path] = set()
    inherited: set[str] = set()
    while pending:
        manifest_path = pending.pop()
        if manifest_path in visited or not manifest_path.is_file():
            continue
        try:
            manifest_path.relative_to(root_dir)
        except ValueError:
            continue
        visited.add(manifest_path)

        data = tomllib.loads(manifest_path.read_text(encoding="utf-8"))
        package = data.get("package")
        if isinstance(package, dict):
            name = package.get("name")
            version = package.get("version")
            if isinstance(name, str) and version == {"workspace": True}:
                inherited.add(name)

        pending.extend(_collect_path_deps(data, manifest_path.parent))

    if not inherited:
        raise ValueError(
            f"no workspace-inherited packages found under {workspace_toml_path}"
        )
    return inherited


def sync_cargo_lock_versions(
    lock_text: str, workspace_packages: set[str], target_version: str
) -> tuple[str, int]:
    """Update version fields of ``workspace_packages`` inside ``Cargo.lock`` text.

    Returns ``(updated_text, updated_count)`` while preserving original line
    endings and refusing to rewrite lockfiles that contain version-qualified
    dependency references to any updated workspace crate.
    """

    if not VERSION_PATTERN.fullmatch(target_version):
        raise ValueError(f"invalid target version: {target_version!r}")

    for match in QUALIFIED_DEP_PATTERN.finditer(lock_text):
        dep_name = match.group(1)
        if dep_name in workspace_packages:
            raise ValueError(
                f"Cargo.lock has version-qualified dependency on workspace crate {dep_name!r}; "
                "refusing surgical rewrite"
            )

    matches = list(PACKAGE_HEADER_PATTERN.finditer(lock_text))
    if not matches:
        raise ValueError("Cargo.lock contains no [[package]] entries")

    parts: list[str] = [lock_text[: matches[0].start()]]
    seen_workspace_packages: set[str] = set()
    updated_count = 0

    for index, header_match in enumerate(matches):
        block_start = header_match.start()
        block_end = (
            matches[index + 1].start() if index + 1 < len(matches) else len(lock_text)
        )
        block = lock_text[block_start:block_end]

        name_match = NAME_PATTERN.search(block)
        if (
            name_match is not None
            and SOURCE_PATTERN.search(block) is None
            and name_match.group(1) in workspace_packages
        ):
            pkg_name = name_match.group(1)
            seen_workspace_packages.add(pkg_name)
            version_match = VERSION_LINE_PATTERN.search(block)
            if version_match is None:
                raise ValueError(f"package {pkg_name!r} has no version line in Cargo.lock")
            if version_match.group(2) != target_version:
                start, end = version_match.span()
                replacement = (
                    f"{version_match.group(1)}{target_version}{version_match.group(3)}"
                )
                block = f"{block[:start]}{replacement}{block[end:]}"
                updated_count += 1

        parts.append(block)

    missing = sorted(workspace_packages - seen_workspace_packages)
    if missing:
        raise ValueError(
            f"workspace packages missing from Cargo.lock: {', '.join(missing)}"
        )

    return "".join(parts), updated_count


def parse_args(argv: list[str]) -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--workspace-toml",
        type=Path,
        required=True,
        help="Path to the trusted root Cargo.toml used to discover workspace-inherited crates.",
    )
    parser.add_argument(
        "--target-cargo-toml",
        type=Path,
        required=True,
        help="Path to the release PR Cargo.toml containing the target [workspace.package].version.",
    )
    parser.add_argument(
        "--lockfile",
        type=Path,
        required=True,
        help="Path to the Cargo.lock file to synchronize.",
    )
    parser.add_argument(
        "--check",
        action="store_true",
        help="Fail without modifying Cargo.lock if any workspace package version differs.",
    )
    return parser.parse_args(argv)


def main(argv: list[str]) -> int:
    args = parse_args(argv)
    workspace_packages = load_workspace_inherited_packages(args.workspace_toml)
    target_version = read_workspace_version(
        args.target_cargo_toml.read_text(encoding="utf-8")
    )
    lock_text = args.lockfile.read_bytes().decode("utf-8")
    updated_text, updated_count = sync_cargo_lock_versions(
        lock_text, workspace_packages, target_version
    )

    if updated_count == 0:
        print(f"Cargo.lock already in sync at {target_version}.")
        return 0

    if args.check:
        print(
            f"Cargo.lock out of sync: {updated_count} workspace package(s) need {target_version}.",
            file=sys.stderr,
        )
        return 1

    args.lockfile.write_bytes(updated_text.encode("utf-8"))
    print(f"Updated {updated_count} workspace package(s) in Cargo.lock to {target_version}.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
