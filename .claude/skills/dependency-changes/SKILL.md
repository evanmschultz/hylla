---
name: dependency-changes
description: Use before you add, update, pin, hold, move or remove a dependency, or fix a defect in a package we own.
---

# dependency-changes

Type: skill. This file is its only home: edit it here. It grants no authority; the shared
constitution and your role's limits still apply.

The steps of a dependency change. Who may change what, the pins, freshness and licences: the shared rule "dependency authority remains explicit". A defect in a package we own: the builder rule "fix owned dependencies at their source". Where dependency state lives: the shared rule "write present reasons, not implementation history".

## deps: the steps

1. A new external dependency: write the justification and ask the developer, as the shared rule says. Only orch runs `cargo add` or `cargo update`.
2. An update: orch picks the release the shared rule names and verifies its files, date, yank state and advisories.
3. Pin it exactly. A held pin or a deviation gets its WHY comment at the pin and its card, as the shared rule says.
4. An owned package (bage, lagom, Valv): orch releases it by skill `orch-install`, then updates Hylla's pins.
