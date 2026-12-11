import base64
import re
import subprocess

REPO = "vx-org/vx"
HEAD = "0e5708955b6a9b6c43f89bea198ad00935eca2b8"
W = r"P:/monica/issues/i-01a134e31cb2/agents/a-32ae990e957f/workdir/"


def raw(path, ref):
    r = subprocess.run(
        ["gh", "api", f"repos/{REPO}/contents/{path}?ref={ref}", "--jq", ".content"],
        capture_output=True, text=True, encoding="utf-8")
    if r.returncode != 0:
        return None
    return base64.b64decode(r.stdout.strip()).decode("utf-8")


def job_body(text, name):
    m = re.search(rf"^  {re.escape(name)}:\n(.*?)(?=^  [\w-]+:|\Z)", text,
                  re.MULTILINE | re.DOTALL)
    return m.group(1) if m else None


base_yml = open(W + "ciyml_74778522.yml", encoding="utf-8").read()
print("### BASE coverage job (first 20 lines) ###")
cb = job_body(base_yml, "coverage")
print("\n".join(cb.split("\n")[:20]) if cb else "<MISSING>")

print()
print("### vx-installer Cargo.toml ###")
ct = raw("crates/vx-installer/Cargo.toml", HEAD)
print(ct if ct else "<NOT FOUND>")

print()
print("### sevenz_sfx_tests.rs ###")
st = raw("crates/vx-installer/tests/sevenz_sfx_tests.rs", HEAD)
if st is None:
    print("<NOT FOUND>")
else:
    print("#[test] count :", st.count("#[test]"))
    print("#[ignore]     :", st.count("#[ignore]"))
    print("fn names      :", re.findall(r"^\s*fn (\w+)\(", st, re.MULTILINE))
    print("cfg attrs     :", re.findall(r"#\[cfg\([^\]]*\)\]", st))
    print("cfg! gates    :", sorted(set(re.findall(r"cfg!\([^)]*\)", st))))
    print("unix/win gates:", sorted(set(re.findall(r'cfg\((?:any\()?(?:unix|windows|target_os[^)]*)', st))))
    print("lines         :", st.count("\n") + 1)
    open(W + "cr_sevenz_sfx_tests.rs", "w", encoding="utf-8").write(st)
