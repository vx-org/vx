import json, subprocess, sys

def gh(args):
    p = subprocess.run(["gh"] + args, capture_output=True, text=True, encoding="utf-8", errors="replace")
    return p.returncode, p.stdout, p.stderr

if __name__ == "__main__":
    out = sys.argv[1]
    res = gh(sys.argv[2:])
    with open(out, "w", encoding="utf-8") as f:
        f.write("RC=%s\nSTDOUT:\n%s\nSTDERR:\n%s\n" % (res[0], res[1][:200000], res[2][:5000]))
    print(res[0], len(res[1]), len(res[2]))
