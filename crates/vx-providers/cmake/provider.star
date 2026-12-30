load("@vx//stdlib:rez.star", "rez_bundle_source")

# provider.star - CMake provider
#
# CMake - Cross-platform build system generator
# Unix platforms can use upstream archives.
# Windows prefers system package managers.
#
# Uses stdlib templates from @vx//stdlib:provider.star

load("@vx//stdlib:provider.star",
     "runtime_def", "bundled_runtime_def", "github_permissions",
     "system_install_strategies", "winget_install", "choco_install",
     "brew_install", "apt_install")
load("@vx//stdlib:github.star", "make_fetch_versions", "github_asset_url")

# ---------------------------------------------------------------------------
# Provider metadata
# ---------------------------------------------------------------------------
name        = "cmake"
description = "CMake - Cross-platform build system generator"
homepage    = "https://cmake.org"
repository  = "https://github.com/Kitware/CMake"
license     = "BSD-3-Clause"
ecosystem   = "devtools"

# ---------------------------------------------------------------------------
# Runtime definitions
# ---------------------------------------------------------------------------

runtimes = [
    runtime_def("cmake",
        system_paths = [
            "C:/Program Files/CMake/bin/cmake.exe",
            "C:/Program Files (x86)/CMake/bin/cmake.exe",
            "/usr/local/bin/cmake",
            "/usr/bin/cmake",
            "/opt/homebrew/bin/cmake",
        ],
        test_commands = [
            {"command": "{executable} --version", "name": "version_check",
             "expected_output": "cmake version"},
        ],
    ),
    bundled_runtime_def("ctest", "cmake",
        description = "CMake test driver",
    ),
    bundled_runtime_def("cpack", "cmake",
        description = "CMake packaging tool",
    ),
]

# ---------------------------------------------------------------------------
# Permissions
# ---------------------------------------------------------------------------

permissions = github_permissions(exec_cmds = ["winget", "choco", "brew", "apt"])

# ---------------------------------------------------------------------------
# fetch_versions
# ---------------------------------------------------------------------------

fetch_versions = make_fetch_versions("Kitware", "CMake")

# ---------------------------------------------------------------------------
# Platform helpers
# ---------------------------------------------------------------------------

_CMAKE_PLATFORMS = {
    "windows/x64":   ("windows", "x86_64",  "zip"),
    "windows/arm64": ("windows", "arm64",   "zip"),
    "macos/x64":     ("macos",   "universal", "tar.gz"),
    "macos/arm64":   ("macos",   "universal", "tar.gz"),
    "linux/x64":     ("linux",   "x86_64",  "tar.gz"),
    "linux/arm64":   ("linux",   "aarch64", "tar.gz"),
}


def _cmake_platform(ctx):
    key = "{}/{}".format(ctx.platform.os, ctx.platform.arch)
    return _CMAKE_PLATFORMS.get(key)


def _cmake_bin_subdir(ctx):
    # macOS universal tarballs ship an app bundle (CMake.app/Contents/bin).
    if ctx.platform.os == "macos":
        return "CMake.app/Contents/bin"
    return "bin"


def _cmake_runtime_exe(ctx):
    runtime = getattr(ctx, "runtime_name", None) or "cmake"
    if ctx.platform.os == "windows":
        return runtime + ".exe"
    return runtime

# ---------------------------------------------------------------------------
# download_url
# ---------------------------------------------------------------------------

def download_url(ctx, version):
    if ctx.platform.os == "windows":
        return None
    platform = _cmake_platform(ctx)
    if not platform:
        return None
    cmake_os, cmake_arch, ext = platform[0], platform[1], platform[2]
    asset = "cmake-{}-{}-{}.{}".format(version, cmake_os, cmake_arch, ext)
    return github_asset_url("Kitware", "CMake", "v" + version, asset)

# ---------------------------------------------------------------------------
# install_layout — strip top-level "cmake-{version}-{os}-{arch}/" dir
# ---------------------------------------------------------------------------

def install_layout(ctx, version):
    platform   = _cmake_platform(ctx)
    bin_subdir = _cmake_bin_subdir(ctx)
    ext        = ".exe" if ctx.platform.os == "windows" else ""
    strip      = ""
    if platform:
        cmake_os, cmake_arch, _ = platform[0], platform[1], platform[2]
        strip = "cmake-{}-{}-{}".format(version, cmake_os, cmake_arch)
    return {
        "type":         "archive",
        "strip_prefix": strip,
        "executable_paths": [
            bin_subdir + "/cmake" + ext,
            bin_subdir + "/ctest" + ext,
            bin_subdir + "/cpack" + ext,
        ],
    }

# ---------------------------------------------------------------------------
# system_install
# ---------------------------------------------------------------------------

system_install = system_install_strategies([
    winget_install("Kitware.CMake", priority = 90),
    choco_install("cmake", priority = 80),
    brew_install("cmake", priority = 70),
    apt_install("cmake", priority = 70),
])

# ---------------------------------------------------------------------------
# Path + env functions
# ---------------------------------------------------------------------------

def store_root(ctx):
    return ctx.vx_home + "/store/cmake"


def get_execute_path(ctx, _version):
    bin_subdir = _cmake_bin_subdir(ctx)
    exe = _cmake_runtime_exe(ctx)
    return ctx.install_dir + "/" + bin_subdir + "/" + exe


def environment(ctx, _version):
    bin_subdir = _cmake_bin_subdir(ctx)
    return [{"op": "prepend", "key": "PATH", "value": ctx.install_dir + "/" + bin_subdir}]


def post_install(_ctx, _version):
    return None


def deps(_ctx, _version):
    return []
# ---------------------------------------------------------------------------
# Rez Next SDK provider descriptor
#
# The descriptor is ready for the provider's immutable Rez bundle release.
# Existing provider installation remains authoritative until that release is
# published, keeping migration independent from bundle publication order.
# ---------------------------------------------------------------------------

_REZ_SDK = rez_bundle_source(
    "vx-org",
    "vx-rez-packages",
    "cmake",
    published = False,
)
rez_fetch_versions = _REZ_SDK["fetch_versions"]
rez_download_url = _REZ_SDK["download_url"]
rez_install_layout = _REZ_SDK["install_layout"]
rez_bundle = _REZ_SDK["rez_bundle"]