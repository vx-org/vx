import hashlib, io, json, os, subprocess, tarfile, urllib.request

OUT = r"P:\monica\issues\i-01a0e3e6d434\agents\a-ce3a0e3300ad\workdir"
UA = {"User-Agent": "vx-triage/1.0"}
VERS = ["1.27.1", "1.26.6"]          # failing version + the version that PASSED
NEED = ["compile", "vet", "link", "asm", "cgo"]

msgs = []
srv = None
try:
    req = urllib.request.Request("https://go.dev/dl/?mode=json&include=all", headers=UA)
    srv = json.load(urllib.request.urlopen(req, timeout=60))
except Exception as e:
    msgs.append(f"go.dev meta failed: {e}")

for v in VERS:
    url = f"https://dl.google.com/go/go{v}.linux-amd64.tar.gz"
    fn = os.path.join(OUT, f"go{v}.linux-amd64.tar.gz")
    msgs.append(f"\n=========== go{v} ===========")

    # release metadata (timestamp) if available
    if srv:
        for rel in srv:
            if rel.get("version") == f"go{v}":
                for f in rel.get("files", []):
                    if f.get("os") == "linux" and f.get("arch") == "amd64" and f.get("kind") == "archive":
                        msgs.append(f"  go.dev: sha256={f.get('sha256')} size={f.get('size')}")
                break

    if not os.path.exists(fn) or os.path.getsize(fn) < 10_000_000:
        try:
            req = urllib.request.Request(url, headers=UA)
            with urllib.request.urlopen(req, timeout=300) as r:
                data = r.read()
            open(fn, "wb").write(data)
            msgs.append(f"  downloaded {len(data):,} bytes")
        except Exception as e:
            msgs.append(f"  DOWNLOAD FAILED: {e}")
            continue
    else:
        msgs.append(f"  cached {os.path.getsize(fn):,} bytes")

    raw = open(fn, "rb").read()
    msgs.append(f"  sha256={hashlib.sha256(raw).hexdigest()}")
    msgs.append(f"  size={len(raw):,}")

    # Does the archive end cleanly? A truncated download fails to open or hit EOF.
    try:
        tf = tarfile.open(fileobj=io.BytesIO(raw), mode="r:gz")
        names = tf.getnames()
    except Exception as e:
        msgs.append(f"  !! ARCHIVE UNREADABLE (truncated?): {type(e).__name__}: {e}")
        continue
    msgs.append(f"  members={len(names):,}")

    prefix = "go/pkg/tool/linux_amd64/"
    tools = sorted(n[len(prefix):] for n in names if n.startswith(prefix) and "/" not in n[len(prefix):])
    msgs.append(f"  pkg/tool/linux_amd64 -> {tools if tools else '*** ABSENT ***'}")
    for t in NEED:
        msgs.append(f"    {'OK ' if t in tools else 'MISSING'} {t}")

    for top in ("go/bin/go", "go/VERSION", "go/pkg/include", "go/src/runtime"):
        msgs.append(f"    {'OK ' if top in names else 'MISSING'} {top}")

open(os.path.join(OUT, "go_tar.out"), "w", encoding="utf-8").write("\n".join(msgs))
print("\n".join(msgs))
