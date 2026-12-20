load("@vx//stdlib:rez.star", "rez_bundle_source")

# provider.star - codebuddy provider
#
# CodeBuddy CLI — Tencent's terminal coding assistant.
#
# CodeBuddy is distributed as the official npm package
# `@tencent-ai/codebuddy-code`. `vx codebuddy` routes to that package through
# the RFC 0033 package_alias mechanism and keeps its Node.js dependency inside
# VX. CueMesh can invoke `vx.exe codebuddy` directly without relying on a
# system Node.js installation, a shell profile, or a PATH shim.

load("@vx//stdlib:provider.star",
     "runtime_def", "system_permissions", "dep_def")
load("@vx//stdlib:http.star", "fetch_json_versions")

# ---------------------------------------------------------------------------
# Provider metadata
# ---------------------------------------------------------------------------
name        = "codebuddy"
description = "CodeBuddy CLI - Tencent's AI coding assistant for the terminal"
homepage    = "https://www.codebuddy.cn/cli/"
repository  = "https://cnb.cool/codebuddy/codebuddy-code"
ecosystem   = "nodejs"
aliases     = ["codebuddy-code", "cbc"]

# RFC 0033: route `vx codebuddy` to CodeBuddy's official npm package.
package_alias = {"ecosystem": "npm", "package": "@tencent-ai/codebuddy-code",
                 "executable": "codebuddy"}

# ---------------------------------------------------------------------------
# Runtime definitions
# ---------------------------------------------------------------------------

runtimes = [
    runtime_def("codebuddy",
        aliases     = ["codebuddy-code", "cbc"],
        description = "CodeBuddy CLI - AI coding assistant for the terminal",
        test_commands = [
            {"command": "{executable} --version", "name": "version_check"},
        ],
    ),
]

# ---------------------------------------------------------------------------
# Permissions — npm-based, no direct binary download
# ---------------------------------------------------------------------------

permissions = system_permissions(
    extra_hosts = ["registry.npmjs.org"],
    exec_cmds   = ["npm", "npx", "node"],
)

# ---------------------------------------------------------------------------
# fetch_versions — npm registry
# ---------------------------------------------------------------------------

def fetch_versions(ctx):
    return fetch_json_versions(
        ctx, "https://registry.npmjs.org/@tencent-ai/codebuddy-code", "npm_registry")

# ---------------------------------------------------------------------------
# download_url — not applicable (npm package)
# ---------------------------------------------------------------------------

def download_url(_ctx, _version):
    return None

# ---------------------------------------------------------------------------
# Path queries + environment
# ---------------------------------------------------------------------------

def store_root(ctx):
    return ctx.vx_home + "/store/codebuddy"

# Execution goes through the package manager, so there is no binary inside the
# provider store to point at.
def get_execute_path(_ctx, _version):
    return None

def post_install(_ctx, _version):
    return None

def environment(_ctx, _version):
    return []

# ---------------------------------------------------------------------------
# deps
# ---------------------------------------------------------------------------

def deps(_ctx, _version):
    return [
        dep_def("node", version = ">=18",
                reason = "CodeBuddy CLI requires Node.js 18 or later"),
    ]

# ---------------------------------------------------------------------------
# Rez Next SDK provider descriptor
# ---------------------------------------------------------------------------

_REZ_SDK = rez_bundle_source(
    "vx-org",
    "vx-rez-packages",
    "codebuddy",
    published = False,
)
rez_fetch_versions = _REZ_SDK["fetch_versions"]
rez_download_url = _REZ_SDK["download_url"]
rez_install_layout = _REZ_SDK["install_layout"]
rez_bundle = _REZ_SDK["rez_bundle"]
