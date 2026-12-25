"""Offline checks for the English and Chinese entry points, including README links."""

import re
from pathlib import Path
from urllib.parse import unquote, urlsplit

ROOT = Path(__file__).resolve().parents[1]


def check_docs(root: Path) -> list[str]:
    errors = []
    for name in ("README.md", "README_zh.md", "docs/index.md", "docs/zh/index.md"):
        path = root / name
        if not path.is_file() or not path.read_text(encoding="utf-8").strip():
            errors.append(f"Missing or empty {name}")
    for path in root.glob("README*.md"):
        content = path.read_text(encoding="utf-8")
        # VitePress owns site links. Check only repository-relative README
        # destinations, skipping examples, anchors and remote URLs.
        content = re.sub(r"^```.*?^```", "", content, flags=re.M | re.S)
        for target in re.findall(r"\]\(([^\s)]+)", content):
            url = urlsplit(target)
            if not url.scheme and not url.netloc and url.path:
                if not (root / unquote(url.path).lstrip("/")).exists():
                    errors.append(f"{path.name} links to missing {target}")
    return errors


if __name__ == "__main__":
    problems = check_docs(ROOT)
    if problems:
        raise SystemExit("\n".join(problems))
    print("Bilingual entry points and local README links verified.")
