# provider.star - CodeBuddy provider
#
# CodeBuddy CLI is distributed as the official npm package
# `@tencent-ai/codebuddy-code`. The package alias keeps execution inside vx's
# managed Node.js environment.

load("@vx//stdlib:provider.star",
     "runtime_def", "system_permissions", "dep_def")
load("@vx//stdlib:http.star", "fetch_json_versions")

name        = "codebuddy"
description = "CodeBuddy CLI - Tencent's AI coding assistant for the terminal"
homepage    = "https://www.codebuddy.cn/cli/"
repository  = "https://cnb.cool/codebuddy/codebuddy-code"
license     = "MIT"
ecosystem   = "nodejs"
aliases     = ["codebuddy-code", "cbc"]

# RFC 0033: route `vx codebuddy` to CodeBuddy's official npm package.
package_alias = {"ecosystem": "npm", "package": "@tencent-ai/codebuddy-code",
                 "executable": "codebuddy"}

runtimes = [
    runtime_def("codebuddy",
        aliases     = ["codebuddy-code", "cbc"],
        description = "CodeBuddy CLI - AI coding assistant for the terminal",
        test_commands = [
            {"command": "{executable} --version", "name": "version_check"},
        ],
    ),
]

permissions = system_permissions(
    extra_hosts = ["registry.npmjs.org"],
    exec_cmds   = ["npm", "npx", "node"],
)

def fetch_versions(ctx):
    return fetch_json_versions(
        ctx, "https://registry.npmjs.org/@tencent-ai/codebuddy-code", "npm_registry")

def download_url(_ctx, _version):
    return None

def store_root(ctx):
    return ctx.vx_home + "/store/codebuddy"

def get_execute_path(ctx, _version):
    exe = "codebuddy.cmd" if ctx.platform.os == "windows" else "codebuddy"
    return ctx.install_dir + "/" + exe

def post_install(_ctx, _version):
    return None

def environment(_ctx, _version):
    return []

def deps(_ctx, _version):
    return [
        dep_def("node", version = ">=18",
                reason = "CodeBuddy CLI requires Node.js 18 or later"),
    ]
