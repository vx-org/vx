"""Print the active Rez release pins and existing install routes of built-in providers."""

import ast
import json
from pathlib import Path

PROVIDERS = Path(__file__).resolve().parents[1] / "crates" / "vx-providers"


def literal(node, assignments):
    if isinstance(node, ast.Name):
        node = assignments[node.id]
    return ast.literal_eval(node)


def rez_source(assignments):
    hook = assignments["rez_bundle"]
    if not isinstance(hook, ast.Subscript) or ast.literal_eval(hook.slice) != "rez_bundle":
        raise ValueError("unrecognized rez_bundle hook")
    call = assignments[hook.value.id]
    if not isinstance(call, ast.Call) or ast.unparse(call.func) != "rez_bundle_source":
        raise ValueError("unrecognized Rez source")
    owner, repo, tool = [literal(arg, assignments) for arg in call.args[:3]]
    options = {kw.arg: kw.value for kw in call.keywords}
    published = literal(options.get("published", ast.Constant(True)), assignments)
    tags = literal(options.get("release_tags", ast.Constant(None)), assignments)
    if not published or tags == {}:
        activation = "disabled"
    elif tags is None:
        activation = "all-versions"
    else:
        activation = "pinned"
    return tool, {
        "activation": activation,
        "declared_repository": f"{owner}/{repo}",
        "release_tags": tags if published else {},
    }


def install_route(assignments, functions):
    alias = assignments.get("package_alias")
    if alias is not None:
        package = literal(alias, assignments)
        return "ecosystem-alias", f"{package['ecosystem']}:{package['package']}", alias

    download = functions.get("download_url")
    if download is not None:
        returns = [node.value for node in ast.walk(download) if isinstance(node, ast.Return)]
        if returns and all(value is None or isinstance(value, ast.Constant) and value.value is None
                           for value in returns):
            return "no-direct-download", "download_url returns None", download
        return "custom-download", "download_url", download

    hook = assignments["download_url"]
    if not isinstance(hook, ast.Subscript) or ast.literal_eval(hook.slice) != "download_url":
        raise ValueError("unrecognized download_url hook")
    template = ast.unparse(assignments[hook.value.id].func)
    route = "host-managed" if template == "system_provider" else "template-download"
    return route, template, hook


def inspect_provider(path):
    tree = ast.parse(path.read_text(encoding="utf-8"), filename=str(path))
    assignments = {
        target.id: statement.value
        for statement in tree.body if isinstance(statement, ast.Assign)
        for target in statement.targets if isinstance(target, ast.Name)
    }
    functions = {node.name: node for node in tree.body if isinstance(node, ast.FunctionDef)}
    tool, rez = rez_source(assignments)
    route, evidence, node = install_route(assignments, functions)
    companions = [
        literal(call.args[0], assignments)
        for call in ast.walk(assignments["runtimes"])
        if isinstance(call, ast.Call) and ast.unparse(call.func) == "bundled_runtime_def"
    ]
    return {
        "provider": path.parent.name,
        "rez_tool": tool,
        "rez": rez,
        "existing_route": route,
        "evidence": evidence,
        "source": f"crates/vx-providers/{path.parent.name}/provider.star:{node.lineno}",
        "bundled_runtimes": sorted(companions),
        "declares_script_install": "script_install" in functions or "script_install" in assignments,
    }


def main():
    paths = sorted(PROVIDERS.glob("*/provider.star"))
    if not paths:
        raise SystemExit(f"No providers under {PROVIDERS}")
    rows = []
    for path in paths:
        try:
            rows.append(inspect_provider(path))
        except (AttributeError, IndexError, KeyError, TypeError, ValueError) as error:
            raise SystemExit(f"{path}: {error}") from error
    print(json.dumps(rows, indent=2))


if __name__ == "__main__":
    main()
