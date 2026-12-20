import hashlib
import json
import subprocess
import sys

REPO = "vx-org/vx"
PR = 1223
BASE = "747785221dfbe3389dabffcbdf4209d85ab23d0c"
HEAD = "0e5708955b6a9b6c43f89bea198ad00935eca2b8"
MERGE = "327d8068e8a830f540266077f0ffc667b7cf6db4"


def gh(argv):
    r = subprocess.run(["gh"] + argv, capture_output=True, text=True, encoding="utf-8")
    if r.returncode != 0:
        print("GH FAIL", argv, r.returncode, r.stderr[:500], file=sys.stderr)
        sys.exit(1)
    return r.stdout


def sha(data: bytes):
    return hashlib.sha256(data).hexdigest()


def line_sort_fp(entries, final_lf):
    """Reproduce: <entries each terminated by \n> | LC_ALL=C sort | sha256sum"""
    raw = "".join(e + "\n" for e in entries)
    lines = raw.split("\n")
    if lines and lines[-1] == "":
        lines = lines[:-1]
    sl = sorted(lines, key=lambda s: s.encode("utf-8"))
    if final_lf:
        data = "".join(l + "\n" for l in sl)
    else:
        data = "\n".join(sl)
    return sha(data.encode("utf-8")), len(sl)


def entry_sort_fp(entries, final_lf):
    sl = sorted(entries, key=lambda s: s.encode("utf-8"))
    if final_lf:
        data = "".join(l + "\n" for l in sl)
    else:
        data = "\n".join(sl)
    return sha(data.encode("utf-8")), len(sl)


# --- source 1: pulls/N/files (canonical per memory) ---
raw = gh(["api", f"repos/{REPO}/pulls/{PR}/files", "--paginate"])
files = json.loads(raw)
pulls_entries = [f["filename"] + "\t" + (f.get("patch") or "") for f in files]
print("== source: pulls/%d/files  (%d files) ==" % (PR, len(files)))
for name, fp, n in [
    ("line-sort+final-LF", *line_sort_fp(pulls_entries, True)),
    ("line-sort NO final-LF", *line_sort_fp(pulls_entries, False)),
    ("entry-sort+final-LF", *entry_sort_fp(pulls_entries, True)),
    ("entry-sort NO final-LF", *entry_sort_fp(pulls_entries, False)),
]:
    print("  %-24s %s  (lines=%d)" % (name, fp, n))

# --- source 2: compare BASE...HEAD (recipe quoted in the dispatch note) ---
raw2 = gh([
    "api", f"repos/{REPO}/compare/{BASE}...{HEAD}", "--paginate",
    "-q", '.files[] | .filename + "\\t" + (.patch // "")',
])
print("== source: compare/%s...%s ==" % (BASE[:8], HEAD[:8]))
compare_entries = raw2.split("\n")
if compare_entries and compare_entries[-1] == "":
    compare_entries = compare_entries[:-1]
print("  raw entries from -q template: %d" % len(compare_entries))
for name, fp, n in [
    ("line-sort+final-LF", *line_sort_fp(compare_entries, True)),
    ("line-sort NO final-LF", *line_sort_fp(compare_entries, False)),
    ("entry-sort+final-LF", *entry_sort_fp(compare_entries, True)),
    ("entry-sort NO final-LF", *entry_sort_fp(compare_entries, False)),
]:
    print("  %-24s %s  (lines=%d)" % (name, fp, n))
print("  raw2 sha (sorted, as-is string): %s" % sha("".join(
    l + "\n" for l in sorted(raw2.split("\n")[:-1], key=lambda s: s.encode("utf-8"))
).encode("utf-8")))

# --- blob identity: landed == reviewed ? ---
print("== blob identity (reviewed head vs landed main) ==")
for f in files:
    path = f["filename"]
    got = {}
    for label, ref in [("base", BASE), ("head", HEAD), ("merge", MERGE), ("main", "main")]:
        try:
            out = gh(["api", f"repos/{REPO}/contents/{path}?ref={ref}", "--jq", ".sha"])
            got[label] = out.strip()
        except SystemExit:
            got[label] = "<err>"
    same_head_main = got["head"] == got["main"]
    same_head_merge = got["head"] == got["merge"]
    print("  %s" % path)
    for k in ("base", "head", "merge", "main"):
        print("    %-6s %s" % (k, got[k]))
    print("    head==main : %s" % same_head_main)
    print("    head==merge: %s" % same_head_merge)
    print("    base==head : %s" % (got["base"] == got["head"]))
