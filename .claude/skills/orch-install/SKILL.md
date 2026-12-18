---
name: orch-install
description: Use when an orch installs after a green merge, bumps a version, builds or uploads the phone app, or releases an owned package.
---

# orch-install

Type: skill. This file is its only home: edit it here. It grants no authority; the shared
constitution and your role's limits still apply.

The install duty and the versions.

## install: what the change reaches

After a green merge, any orch installs what changed, at any hour, without asking the developer. Find the parts the change reaches (the `hylla` program the sessions run, the Mac app, the phone app) and build and install exactly those, from one commit. The `hylla` program and the Mac app share database files: they go together. Name for each install what changed and what did not. Back up stable data first. Install with `scripts/stable-install.sh`; it keeps each install's log in `~/Library/Logs/Hylla/stable-install/` and removes logs older than 30 days. This duty allows no other build procedure or process stop.

## install: versions

Each app update built on this Mac bumps the shared version (the `hylla` program and the Mac app) by one patch step. Orch makes the bump in its own version bump commit, before it builds the parts. The steps are 0.0.2, 0.0.3, and so on. At release, when the repository moves to the hylla-up organisation, every version, the phone app's too, goes back to 0.0.1. (card build-each-build-bumps-its-version-reset-to-0-0-1-at-release-2026-11-23)

A build that GitHub makes (`.github/workflows/app-update.yml`) needs no bump by orch. It sets the shared version at build time to the committed patch number plus GitHub's count of that workflow's runs, and commits nothing; so its numbers rise and may skip. At the release reset the workflow gets a new name, so its count starts again. `scripts/update-from-github.sh` installs a build only when its commit is newer than the installed one. (card f1b39cc3-aad4-402a-833d-fd9d139e553b)

The phone app has its own version; it moves one patch step only when the phone app is built and uploaded to TestFlight. It is built and uploaded only when a change reaches it: a file it is built from changed since its last upload, or no record says when it was last uploaded. (cards progress-where-we-are-and-how-we-move-again-2026-11-19, q-orch-phone-app-build-bump-and-upload-only-when-the-phone-changed-2026-11-24)

## install: owned-package releases

For bage/lagom, and Valv when applicable, perform the authorized package release flow, watch its result and update Hylla pins. Re-read actual origins, release workflows and required assets at execution. This never permits unrelated publication or rewriting history.
