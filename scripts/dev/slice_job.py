"""Slice a saved .scjob headless through `slicercam mcp`, with the release build.

    python scripts/dev/slice_job.py JOB.scjob OUT.nc [--set '{"rings": false}'] [--sides] [--two-sided]

--set   JSON merged into every enabled cutting step (to compare settings)
--sides scan for side setups (holes and openings running sideways)
A job saved at a Careful or Quick pace is sliced at that pace's percentages.
Prints the server's summary: cut length, time, order, warnings, setups.
"""
import argparse, json, pathlib, subprocess, sys

root = pathlib.Path(__file__).resolve().parents[2]
exe = root / "target" / "release" / ("slicercam.exe" if sys.platform == "win32" else "slicercam")

a = argparse.ArgumentParser()
a.add_argument("job")
a.add_argument("out")
a.add_argument("--set", default="{}")
a.add_argument("--sides", action="store_true")
a.add_argument("--two-sided", action="store_true")
args = a.parse_args()

job = json.load(open(args.job, encoding="utf-8"))
over = json.loads(args.set)
ops = [dict({k: v for k, v in o.items() if v is not None and k != "enabled"}, **over) for o in job["ops"] if o.get("enabled", True)]
call = {
    "machine": job["machine"], "material": job["material"], "model": job["model"], "out": args.out, "ops": ops,
    "stock": job["stock"]["size"], "part_at": job["stock"]["part_at"], "tabs": bool(job["tabs"]),
    "two_sided": job.get("two_sided", False) or args.two_sided, "force_through": job["stock"].get("force_through", False),
    "side_setups": args.sides or bool(job.get("setups")),
}
# the pace the job was saved at, as the app cut it then
if job.get("pace_by"):
    call["pace"] = {"feed": job["pace_by"][0], "step_down": job["pace_by"][1]}
msgs = [
    {"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2024-11-05", "capabilities": {}, "clientInfo": {"name": "slice_job", "version": "1"}}},
    {"jsonrpc": "2.0", "method": "notifications/initialized"},
    {"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "slice", "arguments": call}},
]
r = subprocess.run([str(exe), "mcp"], input="\n".join(json.dumps(m) for m in msgs) + "\n", capture_output=True, text=True, timeout=1200)
for line in r.stdout.splitlines():
    j = json.loads(line)
    if j.get("id") == 2:
        res = j.get("result") or {}
        text = res.get("content", [{}])[0].get("text") or json.dumps(j.get("error"))
        # the order line names every pass in full: long and rarely needed
        print("\n".join(l for l in text.splitlines() if not l.startswith("order: ")))
