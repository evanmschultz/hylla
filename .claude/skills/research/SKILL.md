---
name: research
description: Use when a question must be answered from primary sources: a topic researched, docs or API facts gathered, or the reading sent to a background helper.
---

# research

Type: skill. This file is its only home: edit it here. It grants no authority; the shared
constitution and your role's limits still apply.

**research: send the reading to a background helper.** Start a background helper with a fresh context, so you keep working while it reads. Set its model by its task, as skill `workflows-and-helpers` says. Brief it in full: the question, what is already ruled out, where to look.

**research: read primary sources.** The helper reads primary sources: current code, official docs pinned to our version, specs, first-party APIs. It follows every claim back to the source that owns it, never stopping at a write-up of it.

**research: one helper reads; a workflow debates.** This skill is how one helper reads. A research workflow compares independent alternatives on the same criteria and ends with a refuter.

**research: library facts and source.** Use pinned-version Context7 evidence for library and tool facts; cite the source or query, and explain evidence you could not get. Library source (a crate's or a package's) is read from a public download of the version the lock file names, unpacked in your scratch folder and removed when the work is done; never from `~/.cargo`, `~/.rustup` or another cache in the home folder. Orch says where to download from.

**research: findings go on the card.** The findings go on the work card as one comment, each claim with its source as a link. A claim that could not be traced is marked unverified. The helper posts the comment itself only when its brief says so. No findings file is added to the repository.

Adapted from "research" in github.com/mattpocock/skills, MIT licence, copyright 2026 Matt Pocock.
