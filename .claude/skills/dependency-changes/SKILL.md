---
name: dependency-changes
description: Use before you add, update, pin, hold, move or remove a dependency, or fix a defect in a package we own.
---

# dependency-changes

Type: skill. This file is its only home: edit it here. It grants no authority; the shared
constitution and your role's limits still apply.

The steps of a dependency change. The pins and who adds: the shared rule "code". Dependency state lives in manifests and lock files, never in a prose list.

## deps: the steps

1. A new external dependency: write the justification and ask the developer. Only orch runs `cargo add` or `cargo update`. A builder may add a workspace-internal path dependency.
2. An update: orch picks the latest stable release older than 72 hours, a named security patch aside. It verifies the release's files, date, yank state and advisories; green CI does not prove freshness.
3. Pin it exactly. A held pin has a WHY comment beside it, with the condition for looking again. A deviation gets a card with its evidence (failure or security, rejected alternatives, when to look again), linked from a WHY at the pin. Never downgrade silently.
4. Licences: prefer Rust and MIT or Apache dependencies; justify a non-Rust one. No strong copyleft in the shipped binary. Permitted weak copyleft is no blocker; do not modify its files.
5. A defect in a package we own (bage, lagom, Valv): fix it at the package, never by a workaround in Hylla. Check upstream first and keep credits. Prove the fix; orch releases it by skill `orch-install`, then updates Hylla's pins. Owned releases skip the 72-hour wait.
