# @vx//stdlib:rez.star
# Rez package bundle source descriptors for provider.star scripts.

load("@vx//stdlib:github.star", "github_asset_url")

def _rez_platform(ctx):
    return "osx" if ctx.platform.os == "macos" else ctx.platform.os

def _rez_arch(ctx):
    if ctx.platform.arch == "x64":
        return "x86_64"
    if ctx.platform.arch == "arm64":
        return "arm_64"
    return ctx.platform.arch

def _lookup_target(ctx, mapping):
    target = ctx.platform.target
    if target and target in mapping:
        return mapping[target]
    return mapping.get("{}/{}".format(ctx.platform.os, ctx.platform.arch))

def _unsupported_reason(ctx, tool, unsupported_targets):
    reason = _lookup_target(ctx, unsupported_targets)
    if reason:
        return reason
    return "No official {} Rez bundle is published for {}/{}.".format(
        tool,
        ctx.platform.os,
        ctx.platform.arch,
    )

_DEFAULT_TARGETS = {
    "windows/x64": "x86_64-pc-windows-msvc",
    "windows/arm64": "aarch64-pc-windows-msvc",
    "linux/x64": "x86_64-unknown-linux-gnu",
    "linux/arm64": "aarch64-unknown-linux-gnu",
    "macos/x64": "x86_64-apple-darwin",
    "macos/arm64": "aarch64-apple-darwin",
}

def rez_bundle_source(owner, repo, tool, targets = None, unsupported_targets = {},
                      programs = {}, versions_url = None,
                      bundle_schema_version = 1, published = True, release_tags = None,
                      require_package_payload = False):
    """Create provider functions for immutable Rez package bundle releases.

    `targets` maps either a vx `os/arch` pair or an exact target triple to the
    release asset triple. When omitted, the common native 64-bit target map is
    used. `unsupported_targets` uses the same keys and stores user-facing
    reasons. The returned `rez_bundle` function is consumed by the vx runtime
    adapter bridge; the remaining functions work with the ordinary provider
    download/install pipeline.

    Set `published = False` while no release exists yet. The runtime bridge
    asks every provider for a bundle, so leaving it enabled would make vx try
    to activate one from an ordinary installation and fail during prepare.
    With `release_tags`, only explicitly mapped versions activate a bundle.
    Values can name immutable packaging revisions such as tool-1.0.0-r1.

    `require_package_payload` makes activation conditional on the bundle's
    package definition being present in the store directory. A provider that
    installs a portable payload into the same directory uses it to keep
    ordinary installs from being blocked by a Rez solve against a directory
    that holds no Rez packages.
    """
    if versions_url == None:
        versions_url = "https://api.github.com/repos/{}/{}/releases?per_page=100".format(
            owner,
            repo,
        )
    target_map = targets if targets != None else _DEFAULT_TARGETS

    def fetch_versions(ctx):
        custom = getattr(ctx, "rez_source", None)
        if custom != None:
            tags = dict(custom.release_tags) if len(custom.release_tags) > 0 else None
            if not custom.explicit_versions_url and tags != None and len(tags) > 1:
                return [{"version": v, "stable": True} for v in tags]
            return {
                "__type": "fetch_json_versions",
                "url": custom.versions_url,
                "transform": "rez_bundle_versions",
                "tool": tool,
                "release_tags": tags,
            }
        return {
            "__type": "fetch_json_versions",
            "url": versions_url,
            "transform": "rez_bundle_versions",
            "tool": tool,
            "release_tags": release_tags,
        }

    def download_url(ctx, version):
        unsupported_reason = _lookup_target(ctx, unsupported_targets)
        triple = _lookup_target(ctx, target_map)
        platform_key = "{}/{}".format(ctx.platform.os, ctx.platform.arch)
        if unsupported_reason or not triple:
            return {
                "__type": "rez_bundle_asset",
                "supported": False,
                "platform": platform_key,
                "rez_platform": _rez_platform(ctx),
                "architecture": _rez_arch(ctx),
                "target": ctx.platform.target,
                "reason": unsupported_reason or _unsupported_reason(ctx, tool, unsupported_targets),
            }

        custom = getattr(ctx, "rez_source", None)
        if custom != None:
            if len(custom.release_tags) > 0:
                tags = dict(custom.release_tags)
                release_tag = tags.get(version)
                if not release_tag:
                    return {
                        "__type": "rez_bundle_asset",
                        "supported": False,
                        "platform": platform_key,
                        "rez_platform": _rez_platform(ctx),
                        "architecture": _rez_arch(ctx),
                        "target": ctx.platform.target,
                        "reason": "Configured Rez source '{}' for {} does not map version {}.".format(
                            custom.source_id,
                            tool,
                            version,
                        ),
                    }
            elif custom.build:
                release_tag = custom.build
            else:
                release_tag = "{}-{}".format(tool, version)
            asset_name = "{}-{}-{}.rez.tar.zst".format(tool, version, triple)
            base = custom.base_url.rstrip("/")
            url = "{}/{}/{}".format(base, release_tag, asset_name)
            return {
                "__type": "rez_bundle_asset",
                "supported": True,
                "tool": tool,
                "version": version,
                "platform": platform_key,
                "rez_platform": _rez_platform(ctx),
                "architecture": _rez_arch(ctx),
                "target": ctx.platform.target,
                "triple": triple,
                "release_tag": release_tag,
                "asset_name": asset_name,
                "url": url,
                "checksum_url": url + ".sha256",
                "index_url": "{}/{}/index.json".format(base, release_tag),
                "bundle_schema_version": bundle_schema_version,
                "source_id": custom.source_id,
            }

        release_tag = (release_tags.get(version) if release_tags != None
                       else "{}-{}".format(tool, version))
        if not release_tag:
            return {"__type": "rez_bundle_asset", "supported": False,
                    "reason": "No reviewed Rez release for {} {}.".format(tool, version)}
        asset_name = "{}-{}-{}.rez.tar.zst".format(tool, version, triple)
        url = github_asset_url(owner, repo, release_tag, asset_name)
        return {
            "__type": "rez_bundle_asset",
            "supported": True,
            "tool": tool,
            "version": version,
            "platform": platform_key,
            "rez_platform": _rez_platform(ctx),
            "architecture": _rez_arch(ctx),
            "target": ctx.platform.target,
            "triple": triple,
            "release_tag": release_tag,
            "asset_name": asset_name,
            "url": url,
            "checksum_url": url + ".sha256",
            "index_url": github_asset_url(owner, repo, release_tag, "index.json"),
            "bundle_schema_version": bundle_schema_version,
        }

    def install_layout(ctx, version):
        rez_platform = _rez_platform(ctx)
        rez_arch = _rez_arch(ctx)
        return {
            "type": "archive",
            "required_paths": [
                "{}/{}/package.py".format(tool, version),
                "platform/{}/package.py".format(rez_platform),
                "arch/{}/package.py".format(rez_arch),
            ],
        }

    def rez_bundle(ctx, version):
        runtime_name = ctx.runtime_name if ctx.runtime_name else tool
        entry = programs.get(runtime_name, runtime_name)
        if type(entry) == "dict":
            program = entry.get("program", runtime_name)
            program_args = entry.get("args", [])
        else:
            program = entry
            program_args = []
        custom = getattr(ctx, "rez_source", None)
        if custom != None:
            enabled = len(programs) == 0 or runtime_name in programs
            required_package_path = None
        else:
            enabled = published and (len(programs) == 0 or runtime_name in programs)
            if release_tags != None:
                enabled = enabled and version in release_tags
            # The bundle's own package definition is the cheapest reliable marker
            # that a Rez repository (not a portable payload) is installed here.
            required_package_path = "{}/{}/package.py".format(tool, version) if require_package_payload else None
        rez_platform = _rez_platform(ctx)
        rez_arch = _rez_arch(ctx)
        asset = download_url(ctx, version)
        return {
            "__type": "rez_bundle_request",
            "enabled": enabled,
            "bundle_schema_version": bundle_schema_version,
            "repository": ".",
            "required_package_path": required_package_path,
            "requirements": [
                "{}-{}".format(tool, version),
                "platform-{}".format(rez_platform),
                "arch-{}".format(rez_arch),
            ],
            "program": program,
            "program_args": program_args,
            "asset": asset,
        }

    return {
        "fetch_versions": fetch_versions,
        "download_url": download_url,
        "install_layout": install_layout,
        "rez_bundle": rez_bundle,
    }
