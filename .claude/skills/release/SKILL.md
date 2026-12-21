---
name: release
description: Cut a SlicerCam release (Windows installers and macOS dmg) with the GitHub workflow, write its notes, and publish it. Use when the user asks to release, run the release workflow, or publish a release.
---

# Releasing

The `release.yml` workflow (manual, on `main`) builds the installers and attaches them to a draft release tagged `v<version in Cargo.toml>`. It reuses an existing draft with that tag.

1. Check the draft's tag targets current `main`: `gh release view v<ver> --json targetCommitish,isDraft`. If it's stale, `gh release edit v<ver> --target main`.
2. Run it: `gh workflow run release.yml --ref main`, then get the run id with `gh run list --workflow release.yml -L 1`.
3. Wait without polling: run `gh run watch <id> --interval 60 --exit-status > /dev/null` in the background (it takes 20 to 45 minutes; caches make it faster, so don't cancel runs).
4. When asked to publish: check that the draft has the `.dmg`, `-setup.exe` and `.msi` (`gh release view v<ver> --json assets`), then `gh release edit v<ver> --draft=false`. If an installer is missing or the run failed, leave it a draft and say what happened.
5. Release notes: list the PRs merged since the last release (`gh pr list --state merged --search "merged:>DATE"`), one plain line each, using the app's own names for things (Prepare, Machine, Settings).
