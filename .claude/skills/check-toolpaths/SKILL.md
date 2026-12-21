---
name: check-toolpaths
description: Check planner or G-code changes in SlicerCam against real saved jobs, headless, before and after. Use after changing cam.rs, setups.rs, io.rs post(), tools.rs resolve/auto_ops, or slice_job.
---

# Checking toolpaths on real jobs

1. Make the release build: `cargo build --release` (the script uses `target/release`).
2. Slice each test job (ask the user, or check memory, for where their test jobs are):
   `python scripts/dev/slice_job.py "<job>.scjob" out.nc [--sides] [--set '{"rings":false}']`
   It prints cut length, estimated minutes, warnings and setups. Write `out.nc` to the scratchpad, not the repo.
3. Compare with the same command on `main` (or the numbers in the last PR). A change that isn't meant to touch planning should leave cut length and time the same.
4. Look at a few lines of the G-code with grep (e.g. `grep -n "M0\|T[0-9] M6" out.nc`), not the whole file: files run to 300k+ lines.
5. In the PR, report the numbers per job (before and after) and anything that changed.

Don't open the app or take screenshots for this. The user tries the build in the app themselves.
