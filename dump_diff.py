import json

W = r"P:/monica/issues/i-01a134e31cb2/agents/a-32ae990e957f/workdir/"
d = json.load(open(W + "pr1223_files.json", encoding="utf-8"))
out = []
for e in d:
    out.append("=" * 20 + " " + e["f"] + " " + "=" * 20)
    out.append(e["p"])
open(W + "pr1223.diff.txt", "w", encoding="utf-8").write("\n".join(out))
print("written", len(d))
