---
name: codebase-design
description: Use when designing or reshaping a module's interface, deciding where a seam goes, or making code easier to test; also as the shared design terms.
---

# codebase-design

Type: skill. This file is its only home: edit it here. It grants no authority; the shared
constitution and your role's limits still apply.

**codebase-design: use the design terms exactly.**
Module, interface, implementation, depth, seam, adapter, leverage, locality: their meanings live
in the glossary group "Code design". Do not say component, service, API or boundary instead.

**codebase-design: build deep modules.**
A deep module has much behaviour behind a small interface. A shallow one has an interface nearly
as big as its body. When you design an interface, ask: can it have fewer functions? simpler
arguments? can more hide inside? Depth is leverage at the interface, not a ratio of lines.

**codebase-design: run the deletion test.**
Imagine deleting the module. If complexity vanishes, it only passed calls through. If complexity
comes back in many callers, it earned its place.

**codebase-design: the interface is the test surface.**
Callers and tests cross the same seam. If you want to test past the interface, the module has the
wrong shape. A module may have internal seams for its own tests; do not expose them in the
interface because a test uses them.

**codebase-design: one adapter is a guess, two make a seam.**
Add a trait only when two implementations exist, usually the real one and the test one.
Otherwise it is only indirection.

**codebase-design: design for tests.**
Accept dependencies; do not build them inside. Return results; do not mutate in place. Keep the
surface small: fewer functions, fewer tests; fewer arguments, simpler set-up.

```rust
// Testable.
fn index(doc: &Doc, embedder: &impl Embedder) -> Result<Entry, IndexError>;
fn discount(cart: &Cart) -> Discount;
// Hard to test.
fn index(doc: &Doc) -> Result<Entry, IndexError>; // builds an HTTP embedder inside
fn apply_discount(cart: &mut Cart);               // hides the result in a mutation
```

**codebase-design: test by dependency category.**
Before deepening, sort each dependency.
- In-process (pure logic, memory state, our SQLite store on a test-owned path): merge and test
  through the new interface; no adapter.
- Local stand-in (an in-memory folder or similar, where a real local one is impractical): test
  with the stand-in in the suite; the seam stays internal.
- Remote but ours (a client talking to the core daemon over a transport): the logic sits in one
  deep module in the core; the transport is an adapter; tests use an in-memory adapter. Clients
  hold no logic.
- True external (a remote model provider, a third-party service): take it as an injected trait;
  tests use a stub adapter, and a real tier also runs.

**codebase-design: replace tests, do not layer them.**
Once tests at the deepened interface exist and passed red-before-green, delete the old tests of
the shallow parts in the same improvement. Never in a move. Never delete a foundation test. New
tests check outcomes through the interface, never inner state.

**codebase-design: design it twice.**
For a chosen deepening, write the problem on the piece's card: the constraints any interface must
meet, its dependencies by category, and a rough code sketch of the constraints (not a proposal).
Then start three or more readers with fresh context, each with a technical brief (files, coupling,
dependency category, what sits behind the seam), links to the "Code design" glossary group and the
domain glossary cards, and one constraint:
1. Minimise the interface: one to three entry points, most leverage each.
2. Maximise flexibility: many uses and extension.
3. Make the most common caller's case trivial.
4. If a dependency crosses the transport, use ports and adapters.
Each returns: the interface (types, functions, invariants, order, errors); a caller's example;
what hides behind the seam; the dependency plan and adapters; where leverage is high and thin.
Present each design in turn, compare them by depth, locality and seam placement, and give a firm
recommendation, a hybrid if parts combine well, as "plan: frame choices from the consumer
contract" asks.

Adapted from "codebase-design" in github.com/mattpocock/skills, MIT licence, copyright 2026 Matt Pocock.
