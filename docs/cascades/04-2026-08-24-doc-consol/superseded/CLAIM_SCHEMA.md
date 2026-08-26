# The claim extraction schema — shared by every `DC-R*` inventory lane

> Pre-declared shared abstraction per `docs/CASCADE_METHODOLOGY.md` §2.2.1. Every inventory lane
> emits THIS schema and nothing else, so `DC-C1` can merge seventeen streams mechanically instead of
> by judgment. A lane that invents its own fields breaks the merge.

## What counts as a claim — the INCLUSION TEST

Include any statement whose alteration would change **implementation, safety, verification,
sequencing, scope, dependency choice, or published capability.**

**Split** a sentence into multiple claims when it carries clauses with independently falsifiable
predicates. **Do not** merge two facts into one row because one sentence happened to hold both.

**Exclude:** section headers carrying no assertion · pure cross-references (`see X`) · rhetorical
framing · restatements of an adjacent claim with no new predicate.

### Hard cases — RULES, because two lanes must classify these the same way

| shape | rule |
|---|---|
| **anaphora** (subject is a pronoun or "it") | resolve the referent; emit under the RESOLVED subject. Never emit `it` as a subject |
| **restatement** | emit ONCE at the FIRST occurrence in the file; note later spans in `restated_at[]`. A restatement in a DIFFERENT file is a DUPLICATE, not a restatement |
| **epistemic recommendation** ("treat X as Y", "prefer X") | INCLUDE, `modality: MAY`, `claim_type: process` |
| **compound sentence** | split on independently falsifiable predicates, one row each. A conjunction is not one claim |
| **list items** | one row per item carrying its own predicate; the list stem supplies the subject |
| **table cells** | a cell asserting EXACTLY ONE predicate is one row. **A cell asserting several predicates takes the compound-sentence rule INSIDE the cell** — one row per predicate. The row/column headers supply the subject. (Measured: `HYLLA.md:635` is a single TOON cell carrying ~15 independently falsifiable predicates. A flat one-row-per-cell rule would lose fourteen of them) |
| **a stale `file:line` INSIDE the claim text** | the claim's ASSERTION and its embedded citation are separate. Judge `status` on the assertion. If the embedded citation does not resolve, keep the row and record the drift in `evidence` as `cited <X>, actual <Y>`. Do NOT mark the row `KNOWN FALSE` for citation drift alone, and do NOT emit a second row |

**Residual, stated honestly:** these rules narrow divergence but are NOT adjudicated fixtures. A
positive/negative fixture set is an OWED BUILD UNIT (plan-QA finding 5), not delivered here. Treat
`confidence: low` as the escape hatch; `DC-C1` arbitrates. When unsure, INCLUDE and mark `low`.

## Required fields, per claim

| field | meaning |
|---|---|
| `source_span` | `path:line` or `path:line-line`, **re-derived from real bytes**, never copied from the doc's own cross-reference |
| `subject` | from the CONTROLLED VOCABULARY below |
| `predicate` | what is asserted, one telegraphic line |
| `modality` | `MUST` \| `IS` \| `WILL` \| `MAY` \| `WAS` — assigned by the rule below |
| `as_of` | temporal scope the claim asserts (date, DL, version, SHA) — else `null` |
| `claim_type` | `code` \| `normative` \| `process` \| `research` \| `dependency` \| `project-state` (see precedence) |
| `dup_key` | `<subject>::<predicate-slug>` — see construction, and read its LIMITS |
| `status` | see the status tables |
| `evidence` | `file:line` of the production symbol, test, command output, or refuting bytes |
| `confidence` | `high` \| `low` — `low` flags a judgment call for `DC-C1` |

**Optional:** `decision_id` (a `DL-NNN` this row belongs to — a DL asserting five predicates emits
FIVE rows sharing one `decision_id`) · `restated_at[]` · `compare_to` (a `path` this claim is checked
against) · `agreement` (`agrees` \| `contradicts` \| `absent-there`, only with `compare_to`).

### `modality` — ASSIGNMENT RULE, because most sentences carry no modal verb

Take the FIRST that applies:
1. explicit `MUST`/`MUST NOT`/`REQUIRED`/"is forbidden" → **`MUST`**
2. explicit `MAY`/`can`/"is allowed"/a recommendation → **`MAY`**
3. future tense, "will", "eventually", "is planned", "roadmap" → **`WILL`**
4. explicitly superseded, "was", "formerly", "no longer" → **`WAS`**
5. **no modal verb at all → `IS`.** A bare declarative is `IS`, never `MUST`, even in a normative
   document. If the doc's own framing makes it a requirement, the `claim_type` carries that, not the
   modality

### `subject` — CONTROLLED VOCABULARY

A free-text subject makes duplicate BUCKETING fail. Use, in this precedence:
1. a **crate name** (`hylla-storage`), or `crate/path` for a file-scoped claim. **External crates
   qualify** — `bage`, `libsql`, `rquickjs` are valid subjects
2. a **fully-qualified symbol** (`Storage::apply`, `reconcile_working_band`)
3. a **wire/tool name** (`hylla_gdd_commit`)
4. a **`DL-NNN`** — ONLY for a META-claim ABOUT a ruling: that it supersedes another, is
   append-only, is protected, was ratified on a date. **The CONTENT a ruling asserts takes the
   SEMANTIC subject of that content, never the DL number.** Otherwise `DL-212::no-builder-before-seal`
   and `seal::both-lenses-pass-before-dispatch` state one fact in two buckets and never meet —
   a measured miss
5. a **process noun from the fixed list**: `dispatch` · `plan-qa` · `build-qa` · `seal` · `gate` ·
   `commit` · `push` · `sizing` · `graph-refresh` · `audit` · `worktree` · `model-policy` ·
   `deletion` · `handoff`
6. otherwise free text, and `confidence: low` is MANDATORY

**FORM-5 TIE-BREAK — REQUIRED, because the list overlaps.** When a fact scopes more than one process
noun, use the **BROADEST**. `dispatch` is broader than `plan-qa` and `build-qa`; `gate` is broader
than `seal`. Worked case: `HYLLA.md:472` ("Adversarial review = parallel pair … after EVERY dispatch")
and `docs/CASCADE_METHODOLOGY.md:399` ("every dispatch gets proof ∥ falsification") both scope planner
nodes AND droplets, so both take **`dispatch`**, not `plan-qa`.

### `dup_key` construction — AND WHAT IT DOES NOT DO

`<subject>::<predicate-slug>`, subject verbatim, predicate lowercased with non-alphanumerics
collapsed to `-`.

**READ THIS: the vocabulary buys ONE BUCKET, NOT ONE KEY.** Because the key appends a free-text
predicate slug, two true statements of one fact in different words produce DIFFERENT keys. The worked
pair above lands in the same `dispatch` bucket but yields
`dispatch::adversarial-review-parallel-pair-…` and `dispatch::every-dispatch-gets-proof-falsification`
— which do **not** collide.

**So key collision is NOT the duplicate-detection mechanism.** It is a cheap pre-pass. The mechanism
is `DC-C1`'s all-pairs reconciliation. A row whose `dup_key` collides is a duplicate; a row whose key
does NOT collide is **undetermined**, never "distinct".

**THE RECONCILIATION IS A LEDGER, NOT A PROMISE.** "Compare the pairs" is unfalsifiable; this is the
executable form:
1. Every merged row gets a STABLE id: `<lane-id>#<zero-based index in that lane's array>`.
2. The candidate set is every unordered pair within each `subject` bucket, PLUS every pair formed by
   a `confidence: low` row against every other bucket's rows. Bucketing exists to bound this; it is
   not itself the check.
3. `DC-C1` emits `PAIR_LEDGER.json`: one entry per candidate pair — `{a, b, verdict, rationale}`
   with `verdict` ∈ `same-fact | distinct | contradiction | unresolved`.
4. It asserts the PROCESSED PAIR COUNT equals the candidate count and reports both numbers. A ledger
   shorter than its own candidate set is an INCOMPLETE merge and fails.
5. `unresolved` is a legal verdict and routes to the dev. Silence is not.

### Status — `claim_type: code`

| token | bar |
|---|---|
| `IN CODE + E2E-CONFIRMED` | production code exists **and** the E2E oracle was EXECUTED and passed |
| `IN CODE, NOT E2E-CONFIRMED` | production symbol found; no executed end-to-end evidence |
| `PLANNED / NOT IN CODE` | `modality: WILL` — asserted as future work, correctly absent today. **Not** a defect, **not** `UNVERIFIED` |
| `UNVERIFIED` | could not be established either way from real bytes |
| `KNOWN FALSE` | real bytes refute the ASSERTION — cite them |

### Status — every non-`code` `claim_type`

`CURRENT` · `STALE` · `CONTRADICTED` (name the contradicting doc) · `UNENFORCED` (a stated rule with
no mechanism that makes it fail) · `PARTIALLY-ENFORCED` (a mechanism exists but does not cover the
whole rule — say which part) · `UNVERIFIED`.

`UNENFORCED` is load-bearing: DL-203's one-fact-one-file rule is exactly this shape.
A `project-state` row uses this same set; `STALE` is its most common honest value.

### `claim_type` PRECEDENCE

First match wins: `project-state` → `dependency` → `code` → `research` → `process` → `normative`.

**`project-state` is FIRST.** It covers a dated assertion about THIS repository's condition — a SHA,
a commit count, a gate result, a measured size, "nothing is unpushed". Such a claim is neither
shipped code nor a rule, it is a SNAPSHOT, and it rots fastest of anything in the corpus. Its
dispositions are the non-code set, and `STALE` is the expected value for most of them. Measured
example: `HYLLA.md:678` asserts *"Measured 2026-08-09: ~80 GiB across NINE `hylla-*` gate dirs; after
reclaim, ~58 GB across the TWO standing dirs"* — a dated measurement whose own next line says
*"do not expect these figures to hold"*. That is the shape: a number, a date, and a rot horizon.

> The previous worked example here cited a HANDOFF line asserting a specific SHA. That line no longer
> says it — `docs/HANDOFF.md` now refuses to quote commit numbers at all and tells the reader to
> re-derive. An example that has itself gone stale is worse than no example, because seventeen lanes
> pattern-match against it.

**`dependency` is FIRST, deliberately.** A manifest pin, version, yank, or advisory is ALWAYS
`dependency`, even though it is also "about shippable code" — otherwise `code` swallows every pin and
`dependency` is unreachable. `code` = asserts something about shipped or shippable Hylla code.
`research` = an external finding or benchmark. `process` = how WE work. `normative` = what Hylla MUST
be. Record the runner-up when `confidence: low`.

### The E2E oracle — you almost certainly CANNOT apply it

`IN CODE + E2E-CONFIRMED` requires ALL of: a named PRODUCTION entrypoint command · real dependencies
(real libsql, real bage, real configured model where model behaviour is the subject) · run at the
CURRENT SHA · exit 0 · **zero relevant skips** · a RETAINED output artifact.

**Inventory lanes are READ-ONLY and MUST NOT execute builds or e2e runs.** (`docs/CASCADE_METHODOLOGY.md`
§5.1's role table has NO row for a research lane — this constraint comes from the lane's own node
record, not from that table.) A lane emits `IN CODE, NOT E2E-CONFIRMED` and names, in `evidence`, the
command that WOULD establish it. Execution is reserved to `DC-P1` or the orchestrator.
**Never emit `IN CODE + E2E-CONFIRMED` from an inventory lane.**

## Absence claims

Any claim of the form "X is absent / impossible / unsupported" is governed by
`docs/CASCADE_METHODOLOGY.md` §11.2 — it needs an accept-vs-control probe AND a second lens. A lane
records such a claim `UNVERIFIED` and routes it, never confirming it. **"zero callers" unqualified is
banned (DL-200): write "zero PRODUCTION callers" and name the test sites that exist.**

## Output

ONE JSON array per lane at `docs/cascades/04-2026-08-24-doc-consol/inventory/<lane-id>.json` — that exact path.
`DC-P1` is NOT an inventory lane and writes elsewhere. The array IS the deliverable.
