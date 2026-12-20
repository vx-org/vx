import json, subprocess, sys
out, argv = sys.argv[1], sys.argv[2:]
p = subprocess.run(argv, capture_output=True, text=True, encoding="utf-8", errors="replace")
with open(out, "w", encoding="utf-8") as f:
    json.dump({"rc": p.returncode, "stdout": p.stdout, "stderr": p.stderr, "argv": argv},
              f, ensure_ascii=False)
print(p.returncode)
