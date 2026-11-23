---
name: to-tickets
description: Use when a contract card, plan or conversation must be cut into child cards, each one small piece that lands alone through the gate.
---

# to-tickets

Type: skill. This file is its only home: edit it here. It grants no authority; the shared
constitution and your role's limits still apply.

**to-tickets: gather context.** Work from the conversation. If given a contract card, read its whole text and thread (`hylla_card_get` with `include_threads` true).

**to-tickets: know the code.** If you have not explored, do it: graphify, then current bytes. Use the glossary cards' terms. Respect the developer's answers on the board for the area. Look for a prefactor that makes the work easy: make the change easy, then make the easy change.

**to-tickets: cut vertical slices.** Each child is a tracer bullet: a narrow but complete path through every layer it needs (schema, core, API, UI, tests), not one layer. Each child lands alone through the gate, green, and shows its behaviour. Each fits one fresh context window. A prefactor comes first, as its own child, with no behaviour change. A move of code is its own child, never joined with an improvement; a move between crates is agreed with orch first.

**to-tickets: size a child by what it is.** No line counts and no size labels. Ask three things: how much does it touch, is it one idea, can one session do it without trouble? A builder is a small orchestrator with its own Claude Code workflows; it may take several related children that together fit one session. If a child is more than one idea, split it.

**to-tickets: give each child its blockers.** Name the children that must be Done before it can start. A child with none starts at once. Each child names the crates and paths it touches. Builders work in separate worktrees, so two children may touch the same crate side by side when a merge conflict is clearly unlikely. Two children that change the same files, or the same function or type, get a blocker between them. Blockers are set on the board queue's rows (`blocked_by`). A parent is not Done while a child is not.

**to-tickets: wide refactors are the exception.** A wide refactor is one mechanical change (rename a column, retype a shared symbol) whose blast radius breaks callers across the code, so no slice can land green. Use expand-contract:
- Expand: add the new form beside the old, so nothing breaks.
- Migrate: move callers in batches sized by blast radius (per crate, per folder), each its own child blocked by the expand, each green because the old form still exists.
- Contract: delete the old form once no caller remains, in a child blocked by every batch.
If even the batches cannot stay green alone, keep the order, but they share one integration branch that orch holds. All of them block a final integrate-and-verify child. Only that child promises green.

**to-tickets: get the breakdown approved.** Show a numbered list. For each child: title, blocked by, what it delivers end to end. Ask: is the size right (too coarse, too fine)? Does each child depend only on children that truly gate it? Should any merge or split? Ask whoever asked for the breakdown: the developer in chat if he is directing you, otherwise orch on the contract card. A change of scope is the developer's: one complete question on a `Q:` card. Iterate until approved.

**to-tickets: publish the children.** Create each as a child card of the contract, in dependency order, blockers first, so every link has a card to point at. Title: `<NN> <short title>`, numbered from 01. The text is the triage brief (owner role, proof red first, verifier read yes or no) plus "Blocked by" with a titled link to each blocker, or "None: can start now". Every child goes to Ready with a queue row; a child with blockers has them on its row, and the queue offers it only when they are Done. Do not close or change the contract card. Write no code and touch no git.

**to-tickets: work the frontier.** A child is startable when every blocker is Done; the queue then offers it. A session claims a child by putting its name as owner and the card in Running. It stays with its children until all are closed and, where a verifier is set, until the verifier approves. Tests run once; the verifier reads those results and runs more only if needed. In a straight chain, the order is top to bottom.

**to-tickets: keep it durable.** No file paths as instructions, no line numbers, no code. A file you must name is a titled link. One exception: a prototype snippet that states a decision better than prose (state machine, reducer, schema, type shape), trimmed to the decision and marked as from a prototype.

Adapted from "to-tickets" in github.com/mattpocock/skills, MIT licence, copyright 2026 Matt Pocock.
