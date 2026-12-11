load("@vx//stdlib:rez.star", "rez_bundle_source")

# FreeCAD publishes a portable Windows 7z and self-contained Linux AppImages.
load("@vx//stdlib:provider.star", "runtime_def", "github_permissions", "system_install_strategies", "winget_install", "pkg_strategy", "apt_install")
load("@vx//stdlib:github.star", "make_fetch_versions", "github_asset_url")
load("@vx//stdlib:env.star", "env_prepend", "env_set")

name = "freecad"
description = "FreeCAD - Free and open-source parametric 3D modeler"
homepage = "https://www.freecad.org"
repository = "https://github.com/FreeCAD/FreeCAD"
license = "LGPL-2.1-or-later"
ecosystem = "system"
runtimes = [runtime_def("freecad", test_commands = [
    # --version initializes Qt in the GUI application on some upstream builds.
    {"command": "{executable}", "check_type": "check_file", "name": "installed_application_executable"},
], system_paths = [
    "C:/Program Files/FreeCAD */bin/FreeCAD.exe", "C:/Program Files/FreeCAD*/bin/freecad.exe",
    "/Applications/FreeCAD.app/Contents/MacOS/FreeCAD",
    "/usr/bin/freecad", "/usr/local/bin/freecad", "/opt/homebrew/bin/freecad",
]), runtime_def("freecadcmd", bundled_with = "freecad", executable = "FreeCADCmd", aliases = ["FreeCADCmd", "freecad-cmd"],
    description = "FreeCAD console executable for headless automation",
    version_pattern = "FreeCAD \\d+\\.\\d+", platform_constraint = {"os": ["windows"]},
    system_paths = ["C:/Program Files/FreeCAD*/bin/FreeCADCmd.exe"]),
]
permissions = github_permissions(exec_cmds = ["winget", "brew", "apt"])
fetch_versions = make_fetch_versions("FreeCAD", "FreeCAD")

# FreeCAD used 1.x release tags until 2026, then moved to calendar versions
# such as 26.3. Calendar releases renamed their portable assets: the Python
# tag was dropped and the Windows archive/executables are lowercase.
def _is_calendar_version(version):
    parts = version.split(".")
    return len(parts) > 0 and parts[0].isdigit() and int(parts[0]) >= 20

def _is_supported_version(version):
    parts = version.split(".")
    if len(parts) == 0 or not parts[0].isdigit():
        return False
    return version.startswith("1.") or _is_calendar_version(version)

def _release_prefix(version):
    return "FreeCAD_" + version + ("-conda" if version.startswith("1.0.") else "")

def _portable_suffix(version):
    return "" if _is_calendar_version(version) else "-py311"

def _gui_executable(version):
    return "freecad.exe" if _is_calendar_version(version) else "FreeCAD.exe"

def _console_executable(version):
    return "freecadcmd.exe" if _is_calendar_version(version) else "FreeCADCmd.exe"

def download_url(ctx, version):
    if not _is_supported_version(version):
        return None
    # Legacy 1.x portable builds embed Python 3.11; calendar builds do not.
    suffix = _portable_suffix(version)
    if ctx.platform.os == "windows" and ctx.platform.arch == "x64":
        asset = "{}-Windows-x86_64{}.7z".format(_release_prefix(version), suffix)
    elif ctx.platform.os == "linux" and ctx.platform.arch in ["x64", "arm64"]:
        arch = "x86_64" if ctx.platform.arch == "x64" else "aarch64"
        asset = "{}-Linux-{}{}.AppImage".format(_release_prefix(version), arch, suffix)
    else:
        return None
    return github_asset_url("FreeCAD", "FreeCAD", version, asset)

def install_layout(ctx, version):
    if download_url(ctx, version) == None:
        return None
    if ctx.platform.os == "linux":
        return {"type": "binary", "target_name": "freecad", "target_dir": "bin", "executable_paths": ["bin/freecad"]}
    return {
        "type": "archive",
        "strip_prefix": "{}-Windows-x86_64{}".format(_release_prefix(version), _portable_suffix(version)),
        "executable_paths": ["bin/FreeCAD.exe", "bin/freecad.exe", "bin/FreeCADCmd.exe", "bin/freecadcmd.exe"],
        # Both entry points are needed; a GUI-only cache cannot satisfy freecadcmd.
        "required_paths": ["bin/" + _gui_executable(version), "bin/" + _console_executable(version)],
    }

system_install = system_install_strategies([
    winget_install("FreeCAD.FreeCAD"),
    pkg_strategy("brew", "freecad", install_args = "--cask", platforms = ["macos"]),
    apt_install("freecad"),
])

def store_root(ctx):
    return ctx.vx_home + "/store/freecad"

def get_execute_path(ctx, version):
    if ctx.runtime_name in ["freecadcmd", "FreeCADCmd", "freecad-cmd"]:
        return ctx.install_dir + "/bin/" + _console_executable(version) if ctx.platform.os == "windows" else None
    return ctx.install_dir + ("/bin/" + _gui_executable(version) if ctx.platform.os == "windows" else "/bin/freecad")

def environment(ctx, version):
    ops = [env_prepend("PATH", ctx.install_dir + "/bin")]
    if ctx.platform.os == "windows":
        ops.append(env_set("DCC_MCP_FREECAD_EXECUTABLE", ctx.install_dir + "/bin/" + _console_executable(version)))
    return ops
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
    "freecad",
    published = False,
)
rez_fetch_versions = _REZ_SDK["fetch_versions"]
rez_download_url = _REZ_SDK["download_url"]
rez_install_layout = _REZ_SDK["install_layout"]
rez_bundle = _REZ_SDK["rez_bundle"]