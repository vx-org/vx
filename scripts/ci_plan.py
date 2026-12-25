"""Plan vx CI before bootstrapping vx, Cargo or any external packages."""

from __future__ import annotations

import json
import os
import re
import subprocess
import tomllib
from pathlib import Path, PurePosixPath

ROOT = Path(__file__).resolve().parents[1]
AUDIT = {
    ".cargo/audit.toml", "justfile", "Cargo.toml", "Cargo.lock",
    ".github/workflows/ci.yml", ".github/workflows/security-audit.yml",
}
BUILD = {
    "Cargo.toml", "Cargo.lock", "rust-toolchain", "rust-toolchain.toml",
    "build.rs", "Cross.toml", "clippy.toml", "vx.toml", "vx.lock", "justfile",
    "distribution.toml", "action.yml", "scripts/ci_plan.py",
}
PROVIDER_INPUTS = {
    ".github/workflows/test-providers.yml", ".github/scripts/discover-providers.sh",
    ".github/scripts/summarize-test-results.sh",
}
PROVIDER_ENGINE = {
    "vx-runtime", "vx-runtime-http", "vx-installer", "vx-starlark",
    "vx-star-metadata", "vx-manifest",
}
ACTION_TOOLS = {"node", "uv", "go", "bun", "just", "python"}


def is_document(path: str) -> bool:
    """Keep Markdown fixtures and embedded source data in their owning package."""
    file = PurePosixPath(path)
    return (
        path.startswith(("docs/", ".github/ISSUE_TEMPLATE/"))
        or path in {"llms.txt", "llms-full.txt", "LICENSE"}
        or (file.suffix.lower() == ".md" and (
            len(file.parts) == 1 or path.startswith((".github/", "scripts/", "examples/"))
            or (file.name.startswith(("README", "CHANGELOG")) and "tests" not in file.parts)
        ))
    )


def changed_files(event: str, payload: dict) -> set[str] | None:
    """None means no trustworthy diff. Never substitute the last commit of a push."""
    if event not in {"push", "pull_request"}:
        return None
    pr = payload.get("pull_request", {})
    base = pr.get("base", {}).get("sha") if event == "pull_request" else payload.get("before")
    head = pr.get("head", {}).get("sha") if event == "pull_request" else payload.get("after")
    if not all(re.fullmatch("[0-9a-f]{40}", sha or "") and sha != "0" * 40 for sha in (base, head)):
        return None
    # PRs use the actual branch point and head, independently of the synthetic
    # merge checked out for tests. Push events cover the entire before..after.
    revision = f"{base}...{head}" if event == "pull_request" else f"{base}..{head}"
    try:
        data = subprocess.check_output(
            ["git", "diff", "--name-only", "--no-renames", "-z", revision, "--"], cwd=ROOT
        )
        paths = {p.decode("utf-8") for p in data.split(b"\0") if p}
    except (OSError, subprocess.CalledProcessError, UnicodeError):
        return None
    # A rename can add a path. A short or empty list is never evidence to skip.
    if not paths or len(paths) < (pr.get("changed_files") or 0):
        return None
    print(f"Changed files ({revision}): {json.dumps(sorted(paths))}")
    return paths


def affected_packages(changed: set[str]) -> set[str]:
    """Find transitive consumers including dev, build and target-specific edges."""
    with (ROOT / "Cargo.lock").open("rb") as lock:
        local = {
            pkg["name"]: {dep.split()[0] for dep in pkg.get("dependencies", [])}
            for pkg in tomllib.load(lock)["package"] if "source" not in pkg
        }
    # vx-cli/build.rs embeds this binary outside Cargo's dependency graph.
    local["vx-cli"].add("vx-msbuild-bridge")
    if not changed <= local.keys() or "vx" not in local:
        raise ValueError("unknown workspace package")
    affected = changed.copy()
    while more := {name for name, deps in local.items() if deps & affected} - affected:
        affected.update(more)
    if not all(re.fullmatch(r"vx(?:-[a-z0-9-]+)?", name) for name in affected):
        raise ValueError("unexpected package name")
    return affected


def plan(paths: set[str] | None, *, main_push: bool = False) -> dict:
    """Use the same path classification for CI and its companion workflows."""
    fallback = not paths
    paths = paths or set()
    code = {p for p in paths if not is_document(p)}
    site = any(p.startswith(("docs/", ".github/actions/build-docs/")) for p in paths)
    site |= ".github/workflows/docs.yml" in paths
    full = fallback or bool(code & BUILD) or any(
        p.startswith((".cargo/", ".config/", ".github/workflows/", ".github/actions/",
                      ".github/scripts/", "crates/workspace-hack/"))
        or p.endswith(("/Cargo.toml", "/build.rs"))
        for p in code - {".cargo/audit.toml"}
    )
    sources, tests, providers = set(), set(), set()
    for path in code:
        parts = path.split("/")
        if path.startswith("crates/vx-providers/"):
            # Embedded manifests are inputs to vx-cli, not Cargo packages.
            sources.add("vx-cli")
            providers.add(parts[2])
        elif path.startswith("crates/"):
            (tests if parts[2:3] == ["tests"] else sources).add(parts[1])
        elif path.startswith("src/"):
            sources.add("vx")
        elif path.startswith(("tests/", "examples/")) or re.fullmatch(r"install.*\.(sh|ps1)", path):
            tests.add("vx")
        elif path.endswith((".rs", ".star")):
            full = True

    packages = set()
    if (sources or tests) and not full:
        try:
            packages = affected_packages(sources) | tests
            if not all(re.fullmatch(r"vx(?:-[a-z0-9-]+)?", name) and
                       (name == "vx" or (ROOT / "crates" / name / "Cargo.toml").is_file())
                       for name in packages):
                raise ValueError("unknown package directory")
        except (OSError, KeyError, ValueError, TypeError, IndexError) as error:
            print(f"Using workspace tests: {error}")
            full = True

    native = full or bool(packages)
    windows_only = bool(code) and not full and all(
        p.startswith("crates/vx-msbuild-bridge/") or p == "crates/vx-paths/src/windows.rs"
        for p in code
    )
    provider_engine = fallback or bool(sources & PROVIDER_ENGINE or code & PROVIDER_INPUTS)
    subset = bool(providers) and not provider_engine and all(
        re.fullmatch(r"[a-zA-Z0-9_.+-]+", name)
        and (ROOT / "crates/vx-providers" / name / "provider.star").is_file()
        for name in providers
    )
    # Image and Action smoke tests exercise specific installed runtimes.
    action = bool(code & {"action.yml", "install.sh", "install.ps1", ".github/workflows/test-action.yml"}
                  or sources & {"vx-runtime", "vx-resolver", "vx-installer"}
                  or providers & ACTION_TOOLS)
    docker = bool(code & {"Dockerfile", ".github/workflows/test-docker.yml", "vx.toml", "vx.lock",
                          "Cargo.toml", "Cargo.lock"} or any(p.startswith("pkg/docker/") for p in code)
                  or providers & {"node", "uv", "python", "hadolint"}
                  or any(p.startswith(("src/", "crates/vx-cli/")) and "/tests/" not in p for p in code)
                  or sources & {"vx-runtime", "vx-resolver", "vx-installer", "vx-starlark", "vx-paths"})
    benchmark = bool(code & {"Cargo.toml", "Cargo.lock", "tests/e2e_benchmark_tests.rs",
                             ".github/workflows/benchmark.yml"}
                     or sources & {"vx", "vx-args", "vx-config", "vx-setup", "vx-resolver"}
                     or any(p.startswith("crates/vx-cli/src/") for p in code))
    return {
        "should_build": native,
        "should_test": native,
        "test_packages": "--workspace" if full else " ".join(f"-p {p}" for p in sorted(packages)),
        "audit": fallback or bool(code & AUDIT),
        "provider_static": full or bool(providers or "vx-starlark" in packages),
        "cross": (full or bool(sources)) and not (main_push or windows_only),
        "docs": fallback or site or bool(paths - code) or "scripts/check_docs.py" in code,
        # On main, docs.yml owns the site build and its Pages artifact.
        "site": fallback or (site and not main_push),
        "codeql": native,
        "docker": fallback or (docker and not windows_only),
        "action": fallback or action,
        "benchmark": fallback or benchmark,
        "provider_e2e": provider_engine or bool(providers),
        "provider_subset": subset,
        "changed_providers": ",".join(sorted(providers)) if subset else "",
    }


def main() -> None:
    event = os.environ["GITHUB_EVENT_NAME"]
    payload = json.loads(Path(os.environ["GITHUB_EVENT_PATH"]).read_text(encoding="utf-8"))
    paths = changed_files(event, payload)
    if paths is None:
        print("Manual/scheduled run or unreliable diff. Selecting full verification.")
    outputs = plan(paths, main_push=event == "push" and payload.get("ref") == "refs/heads/main")
    with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as out, \
            open(os.environ["GITHUB_STEP_SUMMARY"], "a", encoding="utf-8") as summary:
        print("### CI plan", file=summary)
        print(f"Changed paths: {len(paths) if paths else 'unknown (full run)'}", file=summary)
        for key, value in outputs.items():
            value = str(value).lower() if isinstance(value, bool) else value
            print(f"{key}={value}", file=out)
            print(f"- {key} = {value}", file=summary)


if __name__ == "__main__":
    main()
