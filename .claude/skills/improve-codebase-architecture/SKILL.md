---
name: improve-codebase-architecture
description: Use only when the developer or orch asks for a scan of an area for deepening candidates. It proposes; it starts no change.
---

# improve-codebase-architecture

Type: skill. This file is its only home: edit it here. It grants no authority; the shared
constitution and your role's limits still apply.

**improve-codebase-architecture: start only on request.**
Run it only when the developer or orch asks. It reads; it changes no code and starts no work. Use
the codebase-design terms exactly. Use the domain names from the glossary cards: say "the card
intake module", not "the FooHandler" or "the card service".

**improve-codebase-architecture: scope before you scan.**
A deeper module pays off in easier future change, so weigh recent change. If the asker named an
area, take it. Otherwise read a good stretch of `git log --oneline` for hot spots and look there
first; if changes are scattered, widen. Read the glossary cards and the ruling cards for the area
first.

**improve-codebase-architecture: explore by friction.**
Start one reader with fresh context to walk the area, located through graphify and read in the
current bytes. Note friction, not a checklist:
- Where does one idea need hops through many small modules?
- Where is a module shallow, its interface nearly as big as its body?
- Where were pure functions pulled out for tests while the bugs hide in how they are called?
- Where do coupled modules leak across their seams?
- What is untested, or hard to test through its interface?
Apply the deletion test to each suspect. "Deleting it would gather complexity in one place" is the
signal.

**improve-codebase-architecture: check each candidate against our rules.**
- If it moves code between crates, or splits or merges a crate, it is a move: a separate small
  piece, agreed with orch, read by a verifier, with no behaviour change, proven by the unchanged
  tests. Any deepening after it is a second piece. Never one commit.
- If it changes the crate map, it is a proposal: the session and orch bring it to the developer
  together. The session posts the Q card, orch adds its view. He rules the map.
- Logic goes toward the core daemon, never into a client crate (`hylla-cli`, `hylla-mcp`,
  `hylla-fe-api`, the app's or the phone's Rust).
- If it goes against a ruling card, list it only when the friction is real, and mark it: "goes
  against [the ruling card, as a link], worth reopening because…". Do not list every refactor a ruling forbids.

**improve-codebase-architecture: write the candidates on one card.**
Make one card `ARCH: <area>` in Backlog, owned by you. One section per candidate:
- Title: short, names the deepening ("Gather the card intake path").
- Strength: Strong, Worth exploring or Speculative. Dependency category: in-process, local
  stand-in, remote but ours, or true external.
- Files: the paths, each a link.
- Problem: one sentence; what hurts.
- Solution: one sentence; what changes.
- Wins: short bullets in design terms ("locality: bugs gather in one module"; "leverage: one
  interface, many callers"). Not "cleaner code".
- Before and after: a small text sketch.
- Kind: a move, an improvement, or both (two pieces). A ruling it goes against, if any.
End with a top recommendation: the one to do first, in one sentence. Propose no interfaces yet.
Then ask the asker which to explore: a `Q:` card in Discussions for the developer, a comment to
orch for orch.

**improve-codebase-architecture: grill the chosen candidate.**
Use grilling to walk its decisions: constraints, dependencies, the shape of the deeper module,
what sits behind the seam, which tests survive. Keep the domain current with domain-modeling as
you go: a new concept name gets its glossary entry; a sharpened term is updated where it lives. If
the developer rejects a candidate for a reason a later scan would need, offer to record it as a
ruling card through orch, so no scan proposes it again. Skip reasons that are passing ("not now")
or obvious. To compare interfaces, use design it twice in codebase-design. Each agreed piece
becomes its own card with an owner, and the orch that owns the queue gives it its queue row.

Adapted from "improve-codebase-architecture" in github.com/mattpocock/skills, MIT licence, copyright 2026 Matt Pocock.
