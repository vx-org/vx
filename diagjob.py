import json, subprocess

OUT = r"P:\monica\issues\i-01a0e3e6d434\agents\a-ce3a0e3300ad\workdir"
msgs = []

def sh(args):
    r = subprocess.run(args, capture_output=True, text=True,
                       encoding="utf-8", errors="replace")
    return r.returncode, (r.stdout or "")[-2000:], (r.stderr or "")[-2000:]

# 1) does the job object still exist? what run / head_sha is it?
for jid in (108791124655, 108973895736):
    rc, so, se = sh(["gh", "api", f"repos/loonghao/vx/actions/jobs/{jid}",
                     "--jq", "{id,name,status,conclusion,run_id,head_sha,started_at}"])
    msgs.append(f"--- job {jid} rc={rc}\nSTDOUT: {so}\nSTDERR: {se}")

# 2) list Test Targeted jobs for the two runs we care about
for run in (18531969464, 18546230327):
    rc, so, se = sh(["gh", "api", f"repos/loonghao/vx/actions/runs/{run}/jobs?per_page=100",
                     "--jq", "[.jobs[]|{id,name,conclusion}]"])
    msgs.append(f"--- run {run} rc={rc}\nSTDOUT: {so}\nSTDERR: {se}")

open(f"{OUT}/diagjob.out", "w", encoding="utf-8").write("\n\n".join(msgs))
print("\n\n".join(msgs))
