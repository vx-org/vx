load("@vx//stdlib:rez.star", "rez_bundle_source")

# provider.star - witr provider
#
# witr: "Why is this running?" - Process introspection tool
#
# Earlier versions use vx-org/mirrors GitHub Releases:
#   Windows: witr-windows-{arch}.zip  (contains witr.exe)
#   macOS:   witr-darwin-{arch}       (direct binary)
#   Linux:   witr-linux-{arch}        (direct binary)
#
# Mirror source: https://github.com/vx-org/mirrors

load("@vx//stdlib:provider.star",
     "runtime_def", "github_permissions", "path_fns")
load("@vx//stdlib:github.star", "make_fetch_versions", "github_asset_url")

# ---------------------------------------------------------------------------
# Provider metadata
# ---------------------------------------------------------------------------
name        = "witr"
description = "witr - Why is this running? Process introspection tool"
homepage    = "https://github.com/pranshuparmar/witr"
repository  = "https://github.com/pranshuparmar/witr"
license     = "MIT"
ecosystem   = "devtools"

# ---------------------------------------------------------------------------
# Runtime definitions
# ---------------------------------------------------------------------------

runtimes = [
    runtime_def("witr",
        version_pattern = "witr v\\d+\\.\\d+\\.\\d+",
    ),
]

# ---------------------------------------------------------------------------
# Permissions
# ---------------------------------------------------------------------------

permissions = github_permissions()

# The release index for this packaging revision covers all six native targets.
_BUNDLE_RELEASES = {"0.3.4": "witr-0.3.4-r1"}
_REZ_SDK = rez_bundle_source("vx-org", "witr", "witr", release_tags = _BUNDLE_RELEASES)
rez_fetch_versions = _REZ_SDK["fetch_versions"]
rez_download_url = _REZ_SDK["download_url"]
rez_install_layout = _REZ_SDK["install_layout"]
rez_bundle = _REZ_SDK["rez_bundle"]

# ---------------------------------------------------------------------------
# Platform mapping
# ---------------------------------------------------------------------------

_OS_MAP = {
    "windows": "windows",
    "macos":   "darwin",
    "linux":   "linux",
}

_ARCH_MAP = {
    "x64":   "amd64",
    "arm64": "arm64",
}

# ---------------------------------------------------------------------------
# fetch_versions — from vx-org/mirrors tags (format: witr-{version})
# ---------------------------------------------------------------------------

fetch_versions = make_fetch_versions("vx-org", "mirrors",
    tag_prefix = "witr-", include_versions = _BUNDLE_RELEASES.keys())

# ---------------------------------------------------------------------------
# download_url
# ---------------------------------------------------------------------------

def download_url(ctx, version):
    if version in _BUNDLE_RELEASES:
        return _REZ_SDK["download_url"](ctx, version)
    os_str   = _OS_MAP.get(ctx.platform.os)
    arch_str = _ARCH_MAP.get(ctx.platform.arch)
    if not os_str or not arch_str:
        return None
    ext = ".zip" if ctx.platform.os == "windows" else ""
    asset = "witr-{}-{}{}".format(os_str, arch_str, ext)
    return github_asset_url("vx-org", "mirrors", "witr-" + version, asset)

# ---------------------------------------------------------------------------
# install_layout
# ---------------------------------------------------------------------------

def _bundle_bin(asset, version):
    return "witr/{}/platform-{}/arch-{}/payload/bin".format(
        version, asset["rez_platform"], asset["architecture"])

def install_layout(ctx, version):
    if version in _BUNDLE_RELEASES:
        layout = _REZ_SDK["install_layout"](ctx, version)
        asset = _REZ_SDK["download_url"](ctx, version)
        if asset["supported"]:
            executable = "witr.exe" if ctx.platform.os == "windows" else "witr"
            layout["executable_paths"] = [
                _bundle_bin(asset, version) + "/" + executable,
            ]
        return layout
    os_str   = _OS_MAP.get(ctx.platform.os, ctx.platform.os)
    arch_str = _ARCH_MAP.get(ctx.platform.arch, ctx.platform.arch)

    if ctx.platform.os == "windows":
        return {
            "__type__":         "archive",
            "source_name":      "witr.exe",
            "target_name":      "witr.exe",
            "target_dir":       "bin",
            "executable_paths": ["bin/witr.exe"],
        }
    else:
        source_name = "witr-{}-{}".format(os_str, arch_str)
        return {
            "__type__":         "binary_install",
            "source_name":      source_name,
            "target_name":      "witr",
            "target_dir":       "bin",
            "executable_paths": ["bin/witr"],
        }

# ---------------------------------------------------------------------------
# Path + env functions
# ---------------------------------------------------------------------------

paths            = path_fns("witr")
store_root       = paths["store_root"]

def get_execute_path(ctx, version):
    if version in _BUNDLE_RELEASES:
        layout = install_layout(ctx, version)
        if layout.get("executable_paths"):
            return ctx.install_dir + "/" + layout["executable_paths"][0]
    return paths["get_execute_path"](ctx, version)

def environment(ctx, version):
    asset = rez_download_url(ctx, version)
    directory = _bundle_bin(asset, version) if asset["supported"] else "bin"
    return [{"op": "prepend", "key": "PATH", "value": ctx.install_dir + "/" + directory}]

def post_install(_ctx, _version):
    return None

def deps(_ctx, _version):
    return []
