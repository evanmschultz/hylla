---
name: orch-install
description: Use when an orch installs after a green merge, bumps a version, builds or uploads the phone app, or releases an owned package.
---

# orch-install

Type: skill. This file is its only home: edit it here. It grants no authority; the shared
constitution and your role's limits still apply.

The install duty and the versions.

## install: what the change reaches

Who installs, when, the limits of the duty, and which parts go together from one commit: the orch rule "install after a green merge". Where the install logs live: AGENTS.md "Code: no new debt, no trash".

## install: versions

The bump of the shared version on each app update built on this Mac: AGENTS.md "Versions". The steps are 0.0.2, 0.0.3, and so on. At release, when the repository moves to the hylla-up organisation, every version, the phone app's too, goes back to 0.0.1. (card build-each-build-bumps-its-version-reset-to-0-0-1-at-release-2026-11-23)

A build that GitHub makes (`.github/workflows/app-update.yml`) needs no bump by orch. It sets the shared version at build time to the committed patch number plus GitHub's count of that workflow's runs, and commits nothing; so its numbers rise and may skip. At the release reset the workflow gets a new name, so its count starts again. `scripts/update-from-github.sh` installs a build only when its commit is newer than the installed one. (card f1b39cc3-aad4-402a-833d-fd9d139e553b)

The phone app has its own version; it moves one patch step only when the phone app is built and uploaded to TestFlight. When it is built and uploaded: the orch rule "install after a green merge". (cards progress-where-we-are-and-how-we-move-again-2026-11-19, q-orch-phone-app-build-bump-and-upload-only-when-the-phone-changed-2026-11-24)

## install: owned-package releases

For bage/lagom, and Valv when applicable, perform the authorized package release flow, watch its result and update Hylla pins. Re-read actual origins, release workflows and required assets at execution. The limit of release authority: the orch rule "install after a green merge".
