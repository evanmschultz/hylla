---
name: dependency-changes
description: Use before you add, update, pin, hold, move or remove a dependency, or fix a defect in a package we own.
---

# dependency-changes

Type: skill. This file is its only home: edit it here. It grants no authority; the shared
constitution and your role's limits still apply.

How a dependency changes.

## deps: dependency authority remains explicit

A new external dependency needs developer approval on written justification. Only orch runs cargo add or cargo update. A builder may add a workspace-internal path dependency. Moving an existing dependency within the ruled pin/freshness/licence policy needs no new approval.

Pin every manifest exactly. Dependency state belongs in manifests/locks, not a prose pin ledger.

A dependency deviation requires a card with the evidence, linked from a WHY at the pin. Record the failure or security evidence, rejected alternatives and reevaluation trigger. Never downgrade silently.

For a dependency update, orch selects the latest stable release older than 72 hours, except a named security patch. Verify the release and its files, its date, whether it was yanked, and its advisories; do not infer freshness from green CI. A held pin has a WHY comment beside it, with the condition for looking again.

Prefer Rust and MIT/Apache dependencies with current credit; justify non-Rust. No strong copyleft in the shipped binary and no licence violation. Permitted weak copyleft is not itself a blocker; do not modify its files.

## deps: fix owned dependencies at their source

Fix owned-package defects at the package, prove it, and have orch release it by skill `orch-install`; then orch updates Hylla's pins. Do not work around it in Hylla. Owned releases are exempt from the 72-hour wait.

Check upstream before a fork fix, adopt selectively and keep credits. Outward contributions follow the shared rule "require scoped approval for outward or destructive acts".
