# Escalation ruling vs existing plans — coverage report

Read-only survey. Answers whether the developer's escalation ruling (comment-on-own-node carrying a
RECEIVER key; escalation = SAME node in a DIFFERENT STATE; travels up to the developer; both
orchestrator and user see it) is already expressed in Hylla's ratified plans and shipped code.
DL entries resolved by NUMBER, highest wins.

## Verdict table

| # | Question | Verdict | Load-bearing citation |
|---|---|---|---|
| 1 | Escalation modelled as a node/step STATE | **PARTIAL — for workflow STEPS only** | `crates/hylla-workflow/src/board.rs:38`, `:65`; `docs/MVP_DECISIONS_LOG.md:11761` |
| 2 | RECEIVER / recipient / responder concept | **PARTIAL — two different concepts, neither is a comment-level receiver** | `docs/MVP_DECISIONS_LOG.md:13207`, `:12706`, `:12725` |
| 3 | COMMENTS on a work item as a PRODUCT concept | **ABSENT** | no table in `crates/hylla-settings/src/migrate.rs`; zero hits in SPEC.md |
| 4 | Notify N parties, one of whom is the human | **ABSENT as a simultaneity guarantee; PARTIAL as plural recipients** | `docs/cascades/45-2026-09-08-workflow-autonomy/WA-8.json:9-10,24` |
| 5 | Seeded kanban column meaning "needs a human" | **PLANNED and SHIPPED (as a seed, per DL-312)** | `crates/hylla-workflow/src/board.rs:21-45`; `app/src/features/kanban/board.ts:29-41` |
| 6 | @-mentions / multi-user / teams / Discord / Jira as roadmap rows | **ABSENT — no row ids exist** | `docs/DEFERRED.md` (RM9–RM33, EG1–EG3, OQ1–OQ8) |

---

## 1. Escalation as a node/step STATE

**PARTIAL.**

What EXISTS — a step state, reached by an event, folded onto a board column:

`crates/hylla-workflow/src/board.rs:36-38`
```
    /// Held by a (non-human) gate.
    Blocked,
    /// Held awaiting human approval.
    WaitingOnHuman,
```

`crates/hylla-workflow/src/board.rs:65-67`
```
            EventName::HumanGateWaiting => Some(Column::WaitingOnHuman),
            // A resumed human gate puts the step back to running.
            EventName::HumanGateResumed => Some(Column::Running),
```

This IS "the same step in a different state" — `Board` is `step_key → its single current column`
(`board.rs:88-90`), so a step moving to `WaitingOnHuman` mints no new artifact. The state is a
projection of an append-only event log, not a mutable field.

The general principle is ratified, in DL-292:

`docs/MVP_DECISIONS_LOG.md:11760-11762`
> **Every terminal state and every cap owes a DEFINED EXIT.
> "Escalate to a human" is a legitimate exit but it must be a MODELLED STATE with an owner — the
> absence of one is not an exit.**

**WHAT IS MISSING.**
- **No `escalate` state on a WORK ITEM.** `WaitingOnHuman` is a column on a workflow STEP INSTANCE,
  driven by a `HumanGateWaiting` event. There is no work-item/node entity in the product at all, so
  there is nothing for the ruling's "same node, different state" to attach to. The only node-with-
  status entity in this repo is our Python tooling, and its status set has no escalate value:
  `.claude/skills/cascade/node.py:28` — `STATUSES = {"pending", "in_progress", "complete", "failed", "blocked"}`.
- **DL-292's own prescribed exit is the OPPOSITE pattern.** Its exit from `failed` is to MINT A NEW
  NODE: `docs/MVP_DECISIONS_LOG.md:11754-11756` — *"The fix is to extend the SUPERSEDE path to every
  node kind, never to add `failed -> pending`: superseding keeps the failed record visible for
  audit"*. So the ratified escalation exit today is *a successor artifact*, not *a state change on
  the same artifact*.
- **SPEC.md contains zero occurrences of "escalat".** No INV governs escalation state.
- **DL-311 never names escalation as a STATE.** It names it as a declared BEHAVIOUR:
  `docs/MVP_DECISIONS_LOG.md:12710` — *"**WHAT OUR CASCADE DEFINITION DECLARES:** that escalation
  SUSPENDS until a human answers."* Suspension is a run property, not a node status.

---

## 2. RECEIVER / recipient / responder

**PARTIAL.** Two distinct concepts exist. Neither is a receiver key on a comment.

**(a) DL-311, exact text** — `docs/MVP_DECISIONS_LOG.md:12705-12707`
> **R2 — WHAT THE ENGINE OWES: suspend/resume as declarable primitives.**
> Durable continuation state a run resumes FROM, a resume surface, and a timeout whose value, recipient
> and expiry action all come from the DECLARATION. **None of the three exists today, and that is the
> real scope this ruling adds — accepted, not smuggled.**

and `docs/MVP_DECISIONS_LOG.md:12724-12726`
> **(b) MVP OWES SUSPEND/RESUME. All three pieces land before dogfood** — durable continuation state,
> a resume surface, and a timeout whose value, recipient and expiry action are DECLARED.

Note precisely what this `recipient` is: it is **the recipient of the TIMEOUT**, i.e. who gets told
when a suspension expires. It is not the receiver of the escalation itself, and it is singular.

**(b) DL-327, exact text** — `docs/MVP_DECISIONS_LOG.md:13207`
> **THE RESPONSE-AUTHORITY COLLECTION LIVES ON EACH WAIT NODE.** Asked where the user-declared set of
> principals permitted to answer a suspended wait is declared — on the wait node, on the workflow
> definition, or in a settings relation — the developer took the recommendation: on each wait node.
> It is pinned with the definition the run suspended under, so the permitted set cannot change during
> a suspension, and different waits in one workflow may name different sets.

with its falsifier — `docs/MVP_DECISIONS_LOG.md:13209`
> *Falsifiable: … a response-authority set read from anywhere but the suspended run's pinned wait node.*

This is a **collection**, user-declared, per-wait-node — the closest existing thing to the ruling's
receiver key, and it already carries the multi-principal shape the ruling wants for teams later.

**WHAT IS MISSING — the gap is a permission set vs an addressee.**
- DL-327's collection answers **WHO MAY ANSWER** (authorization). The ruling's receiver key answers
  **WHO IS BEING ASKED** (addressing). Those are different clauses; nothing in the record makes them
  the same field or states that one implies the other.
- It attaches to a **WAIT NODE**, not to a comment or a message. There is no comment entity to put a
  key on (see §3).
- **No principal/identity model** exists to hold values like `"user"`, a team, or an OSS contributor.
  No `principals`, `users`, or `teams` table exists in `crates/hylla-settings/src/migrate.rs`.
- Neither record admits the value `"user"` as a seeded default with an open registry behind it; DL-312's
  open-registry treatment (below) covers event names, columns and MAST modes only.

**Planned implementation state, not shipped:** `docs/cascades/45-2026-09-08-workflow-autonomy/WA-R3-13L.json:10-11`
carries the objective *"author the user-declared response-authority set ON EACH WAIT NODE in
crates/hylla-workflow/src/def.rs"* at `"status": "pending"`; its consumer `WA-R3-13G.json:10-11` is
also `pending`. Byte-check: `crates/hylla-workflow/src/def.rs` `pub enum Node` (`:107-149`) has
variants `Agent | Parallel | Pipeline | Conditional | Loop` — **there is no wait node in the shipped
type at all**, so DL-327's field has nothing to sit on yet.

---

## 3. Comments on a work item, as a PRODUCT concept

**ABSENT. Plainly: comments do not exist as a product concept anywhere in Hylla.**

Evidence, all negative and each derived from the owning artifact:
- **No storage.** `crates/hylla-settings/src/migrate.rs` creates: `settings`, `harness_profiles`,
  `prompt_templates`, `workflow_defs`, `trusted_paths`, `workflow_events`, `lsp_servers`,
  `gdd_sessions`, `usage_skills`, `agent_routes`, `summary_granularity`, `prompt_groups`,
  `workflow_composites`. No comment, annotation, message, thread or note table.
- **No type.** No `struct Comment` / `enum Comment` in any crate. Every `comment` hit under
  `crates/*/src` is either a source-code comment or an unrelated domain term (TOML comment parsing in
  `hylla-config`, `UnusableBoundary::NotComment` in `crates/hylla-mcp/src/lib.rs:2038`, doc-comment
  extraction).
- **No SPEC concept.** SPEC.md has no comment/annotation-on-work-item invariant. The nearest thing is
  a graph-node metadata bag, which is explicitly NOT a work-item comment — `SPEC.md:247`:
  > `metadata` is the open key/value bag for HUMAN-CURATED or ad-hoc annotation — payload the CLIENT
  > filters after the call. It qualifies for a blob because Hylla never queries it, not because a
  > user wrote it.
  "Hylla never queries it" disqualifies it as a carrier for a routable receiver key.
- **No event.** The closest are annotation-class events (`QaFailedRepeated`, `AuditDiscrepancy`,
  `FusionPanelCompleted`, `FusionDegraded`) which `board.rs:73-76` maps to `None` — they annotate
  without moving a step. An `Event` carries `payload: Json` (`crates/hylla-workflow/src/event.rs:319`)
  but has no author, no body, no addressee field.

**Where comments DO exist: our Python tooling only**, and without a receiver —
`.claude/skills/cascade/node.py:1766-1771` registers `comment` with exactly `--author`, `--body` /
`--body-file`, `--ts`. No receiver, no audience, no routing.

**Missing clause:** everything. A comment entity, its attachment to a work item, its author, its
receiver key, and the open registry of receiver values.

---

## 4. Notify N parties, one of whom is the human

**ABSENT as a simultaneity guarantee. PARTIAL as declared plural recipients — and only as a pending plan.**

What is planned — `docs/cascades/45-2026-09-08-workflow-autonomy/WA-8.json:9-11`
```
  "title": "Deliver escalation to declared recipients",
  "objective": "Execute declared delivery actions using their declared transport and recipients and
  record the actual transport acknowledgement boundary. Neither orchestrator nor user is an
  engine-defined recipient. Delivery acknowledgement does not constitute a human answer or resume a
  wait; WA-12, WA-R3-13A and WA-R3-14T own waiting, authorized resume and timeout behavior.",
  "status": "pending",
```

Its oracle — `WA-8.json:24`
> `escalation_delivery_receipt: a declared delivery action produces a receipt joining the causing
> event to the actual acknowledged transport delivery and exact declared recipient; changing only the
> recipient redirects delivery, and a failed or unauthorized delivery produces no success receipt.`

**WHAT THIS DOES AND DOES NOT COVER.**
- COVERS: recipients are DECLARED, not compiled — *"Neither orchestrator nor user is an
  engine-defined recipient"* is exactly the ruling's policy/mechanism split.
- COVERS: a causing-event → delivery join, which is DL-311's causal-traceability primitive applied to
  delivery.
- **DOES NOT COVER the ruling's core clause.** The oracle grades **"exact declared recipient"**,
  singular, and its discriminator is **"changing only the recipient REDIRECTS delivery"** — redirect
  semantics, i.e. one addressee at a time. **Nothing grades fan-out to N recipients, and nothing
  states the invariant "any escalation the orchestrator sees, the user also sees."** A declaration
  naming two recipients is not refused by anything, but neither is it required, tested, nor named as
  an invariant anywhere.
- **DOES NOT COVER simultaneity or non-interception.** There is no clause forbidding a delivery that
  reaches an intermediate tier and stops there. The upward-travel-until-the-developer property is
  stated nowhere in the log, SPEC, execution plan, or code.
- Shipped state: `crates/hylla-runtime/tests/workflow_notification_delivery.rs` (WA-8's named path)
  does not exist; WA-8 is `pending`.

The related declarative half is also pending — `WA-R3-11W.json:10`
> "AUTHOR the escalation stanza of our shipped cascade declaration - the delivery recipient, the
> suspension, and the expiry action - as editable data in packaging/workflows/cascade.json"

singular *"the delivery recipient"* again. `packaging/workflows/` does not exist on disk.

---

## 5. Kanban column registry — is there a seeded "needs a human" column?

**YES. `waiting_on_human` / `Column::WaitingOnHuman` is a seeded default column, and DL-312 already
converted the set from a closed enum into seed data for an open registry.**

Rust seed set — `crates/hylla-workflow/src/board.rs:21-45`, all eight in order:
`Backlog` · `Ready` · `Running` · `Blocked` · `WaitingOnHuman` · `Failed` · `Skipped` · `Done`,
with `#[serde(rename_all = "snake_case")]` giving the FE wire tokens. Docstrings at `:35-38`:
```
    /// Held by a (non-human) gate.
    Blocked,
    /// Held awaiting human approval.
    WaitingOnHuman,
```
Only two events reach it: `HumanGateWaiting → WaitingOnHuman` and `HumanGateResumed → Running`
(`board.rs:65-67`). `Backlog` is engine-seeded only and unreachable by the fold (`board.rs:25-29`).

FE mirror — `app/src/features/kanban/board.ts:29` `export const KANBAN_COLUMNS = [ … ]` with
`"waiting_on_human"` at `:34`, `export type Column = (typeof KANBAN_COLUMNS)[number]` at `:41`, and
the event mapping at `:86-89`. Byte-mirror is locked by `app/src/features/kanban/board.test.ts:58`
(*"places each step in its terminal column (byte-mirror of board.rs)"*) and `:185-186`.
Display labels: `app/src/features/kanban/KanbanPage.tsx:52` (`COLUMN_LABELS`), rendered with the
stable snake_case token on `data-column` (`KanbanPage.tsx:268`).

The registry ruling — `docs/MVP_DECISIONS_LOG.md:12751-12759`
> **WHAT IS SUPERSEDED:** that the event taxonomy, the kanban column set, and the MAST failure-mode set
> are CLOSED compiled enums. Closure is the violation. Fail-loud remains RIGHT and moves to where it
> belongs: **an event name, column or failure mode absent from the DECLARATION is refused loudly** …
> **WHAT SURVIVES INTACT — this is a repeal of CLOSURE, never of CONTENT.** The 20 event names, the
> eight columns, and the 14 MAST modes verified from arXiv 2503.13657v3 remain exactly as researched
> and become **the DEFAULT DEFINITION's seed data**, shipped as downloadable user-editable rows.

**WHAT IS MISSING.**
- **The conversion has not happened.** DL-312 names the shipped defect it authorizes fixing at
  `docs/MVP_DECISIONS_LOG.md:12746-12748`: *"a compiled `QaFailedRepeated` event variant, a CLOSED
  20-name event enum locked by a golden test, eight compiled kanban columns including
  `WaitingOnHuman`"*. Byte-check: `board.rs:24` is still `pub enum Column`, `event.rs:39` still
  `pub enum EventName` with `pub const ALL: [EventName; 20]` at `:85`. Both are still compiled enums.
  So `WaitingOnHuman` is today a **hardcoded** column, ruled to become a seed row.
- **`WaitingOnHuman` means "held awaiting human APPROVAL", not "a question is addressed to you".** It
  carries no addressee and no question payload. There is no column, and no ruling for one, that
  distinguishes *escalated-to-X* from *awaiting-approval*.
- **No per-card receiver.** `Board.columns` is `BTreeMap<String, Column>` (`board.rs:90`) — step_key
  to column, nothing else. The fold cannot carry a receiver even if an event supplied one.

---

## 6. @-mentions / multi-user / teams / Discord / Jira in docs/DEFERRED.md

**ABSENT. No roadmap row ids exist for any of them.**

Full row inventory of `docs/DEFERRED.md`: `RM9`–`RM33` (roadmap), `EG1`–`EG3` (eval-gated),
`OQ1`–`OQ8` (open questions). Searched case-insensitively across DEFERRED.md, PLATFORM_VISION.md,
SPEC.md and MVP_EXECUTION_PLAN.md for `mention`, `@-mention`, `@mention`, `discord`, `jira`,
`linear.app`, `github issue`, `slack`, `team`, `multi-user`, `multi-tenant`, `contributor`:

- **Zero hits** for `@-mention`, `@mention`, `discord`, `jira`, `slack`, `multi-user`, `github issue`.
- `team` matches only inside `RM19`'s *"RED-TEAM capability"* (`docs/DEFERRED.md:17`) — unrelated.
- `multi-tenant` matches once, at `docs/DEFERRED.md:664`, as a RE-OPEN TRIGGER for a `check_nodes.py`
  path-containment deferral (*"CI on untrusted forks, a shared multi-tenant checkout, or the checker
  being lifted into the PRODUCT"*) — a security re-open trigger, **not** a multi-user roadmap row.

The nearest adjacent planned work is `docs/PLATFORM_VISION.md:130`, and it is an OUTBOUND notify
hook, not an identity or mention model:
> openai-compat adapter (§2). Harness integration = (a) OSC-777 notify hooks written idempotently

**Missing clause:** the developer's ruling names @-mentions as a roadmap item. **No such row exists.**
Neither do rows for teams, multiple users, multiple agent sets, open-source contributors, or any
external delivery transport by name. WA-8's *"declared transport"* is the only transport concept, and
it is generic and unbuilt.

---

## Summary of what the ruling adds that no record contains

1. A **comment entity on a work item** — nothing exists, at any layer (§3).
2. A **receiver metadata key on a comment**, distinct from DL-327's response-AUTHORITY set and from
   DL-311's timeout recipient (§2).
3. **Escalation as a state transition on the SAME work item**, where the ratified exit from a stuck
   state today is to mint a SUCCESSOR node (DL-292, §1).
4. **Multi-party visibility as an invariant** — "any escalation the orchestrator sees, the user also
   sees". WA-8 grades a single "exact declared recipient" with redirect semantics (§4).
5. **Upward travel** through the workflow hierarchy until it reaches the developer — stated nowhere.
6. Roadmap rows for **@-mentions, teams, multiple users, OSS contributors** (§6).

What the ruling can build ON, already ratified: DL-312's open-registry treatment of columns and event
names (§5), DL-327's per-wait-node user-declared principal COLLECTION (§2), DL-311's declared-
recipient/expiry timeout and the causal event→activation join (§2), and DL-292's *"escalate to a human
must be a MODELLED STATE with an owner"* (§1).
