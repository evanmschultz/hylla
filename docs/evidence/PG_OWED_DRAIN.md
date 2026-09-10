OPUS FALLBACK PLANNER

**Checker, cascade `docs/cascades/37-2026-09-07-prompt-groups`:** `problems=46` → `problems=21`. Owed-field-edit FAILs: **34 → 9**. Still `RESULT: RED` (remaining 12 non-owed FAILs are pre-existing: `PG-SEAL-r2` DL-212 barrier ×8, two plan-QA SPLIT VERDICTs, one UNRUN build-QA, one ESCALATED).

**Verbs called: only `replace` and `comment`.** No `set`, `create`, `outcome`, `sizing`, `block`, `unblock`, `anchor`, `rerun`, `supersede`. No source/doc/git write. No cargo/pnpm.

**Per node** — `<id> | disposition | field | why`

| id | | field | why |
|---|---|---|---|
| PG-B4 | discharged | context_blocks | Edit already in the record — refs byte-verified at `mod.rs:400/:255/:344/:308`, anchor_text unchanged. No write needed. |
| PG-C1a | applied+discharged | unknowns | 3-element JSON array, verbatim |
| PG-C2c | applied+discharged | unknowns | 3 elements, verbatim |
| PG-C3b | applied+discharged | unknowns | 3 elements, verbatim |
| PG-D1 | applied+discharged | unknowns | 3 elements; seams DROPPED (below) |
| PG-D2 | applied+discharged | unknowns | 3 elements; seams DROPPED |
| PG-D3 | applied+discharged | unknowns | 2 elements; seams DROPPED |
| PG-D4 | applied+discharged | unknowns | 2 elements; seams DROPPED |
| PG-D5 | applied+discharged | unknowns | 2 elements; seams DROPPED; **separate uncounted owed: clippy line into validation_plan** |
| PG-D5b | applied+discharged | unknowns | 4 elements; seams DROPPED |
| PG-D6 | applied+discharged | unknowns | 3 elements; seams DROPPED; **separate uncounted owed: clippy line** |
| PG-D7 | applied+discharged | unknowns | 3 elements; seams DROPPED |
| PG-D8 | applied+discharged | unknowns | 3 elements; seams DROPPED |
| PG-D9 | applied+discharged | unknowns | numbered prose `[1]`–`[4]` → 4 elements, index markers stripped, wording unchanged; seams DROPPED |
| PG-E1 | applied+discharged | unknowns | `[1]`–`[3]`; seams DROPPED |
| PG-E2 | applied+discharged | unknowns | `[1]`–`[3]`; seams DROPPED |
| PG-E3 | applied+discharged | unknowns | later comment SUPERSEDES earlier; `[1]`–`[2]`; seams DROPPED |
| PG-E4 | applied+discharged | unknowns | `[1]`–`[3]`; seams DROPPED |
| PG-E5 | applied+discharged | unknowns | superseding comment; `[1]`–`[2]`; seams DROPPED |
| PG-E6 | applied+discharged | unknowns | `[1]`–`[4]`; seams DROPPED |
| PG-E7 | applied+discharged | unknowns | superseding comment; `[1]`–`[2]`; seams DROPPED |
| PG-E8 | applied+discharged | unknowns | `[1]`–`[3]`; seams DROPPED |
| PG-E9 | applied+discharged | unknowns | `[1]`–`[2]`; seams DROPPED |
| PG-H6 | applied+discharged | unknowns | `[1]`–`[3]`; seams DROPPED |
| PG-H7 | applied+discharged | unknowns | `[1]`–`[4]`; seams DROPPED. **Live unresolved design fork in element 1** — the checked-render property PG-H4/PG-B7 land on `ChatAnalogyJudge` dies with the deletion unless migrated onto PG-H3's `AgentAnalogyJudge`. |
| PG-C1 | applied, NOT discharged | unknowns | seams half is well-formed and **unwritable** (below) |
| PG-C2 | applied, NOT discharged | unknowns | well-formed seams + canonical sizing |
| PG-C2b | applied, NOT discharged | unknowns | well-formed seams |
| PG-C3 | applied, NOT discharged | unknowns | well-formed seams + canonical sizing `{3,85,240,1}` |
| PG-G3 | applied, NOT discharged | unknowns | canonical sizing `{3,70,60,2}` owed |
| PG-G8b | applied, NOT discharged | unknowns | canonical sizing `{3,65,110,2}` owed |
| PG-C4 | reported | sizing | canonical-only: `{2,55,80,3}` |
| PG-H2a | reported | sizing | canonical-only: `{3,35,150,2}` |
| PG-B5a1-build-qa-proof | reported | — | not a field edit; `outcome` verb |

**Why seams were DROPPED on the D/E/H nodes (21 nodes).** Those owed texts are a single bare prose string (e.g. `MCP tools/call to settings.db prompt storage, read direction`). `check_nodes.py:891-902` requires every `seams` entry to be an **object** carrying `producer_ref`/`consumer_ref`/`wire_ref`. Writing the prose would have added a *new* FAIL; synthesising three refs would be authoring, not transcription. Each discharge comment names the dropped text verbatim and states the residual.

**Why seams could NOT be applied on PG-C1/C2/C2b/C3 — a `node.py` defect, and these four are left undischarged.** Their owed seams arrays *are* well-formed (two entries each, all three refs plus a `note`). But `node.py` cannot store them: `cmd_replace` line 543 —

```python
vals = [v if isinstance(v, str) else json.dumps(v, ensure_ascii=False) for v in raw]
```

— stringifies every non-string element on the `--values-json` path (and `--value` is string-only), so `--field seams` can only ever write a `str`, which `rule_seam_carries_three_refs` then rejects. **`replace --field seams` is currently unusable for its stated purpose.** Fixing it needs a `seams` branch beside the `context_blocks` branch at :534. I also hold no file-write tool, so `--values-json` was unreachable regardless.

**Verbs I do not hold — exact commands owed:**

1. `PG-B5a1-build-qa-proof` — verbatim from its comment:
```
python3 -B .claude/skills/cascade/node.py outcome docs/cascades/37-2026-09-07-prompt-groups \
    --id PG-B5a1-build-qa-proof --verdict supported --status complete --ts <UTC> \
    --evidence "RANGES not enumerates: population = every s with s.split_once('.')==Some((\"code\",_)); prompts.rs:97-100 derives the fallback key by string split with no list, prompts.rs:238-261 never inspects the suffix, so totality is uniform over the population rather than sampled" \
    --evidence "premise re-derived at bytes, not inherited: crates/hylla-ingest/src/builder/code.rs:700 and :1004 emit code.{kind}; doc.* are closed literals at builder/doc.rs:315,:355 and builder/docload.rs:203,:228" \
    --evidence "nextest -p hylla-config: 204 tests run, 204 passed, 0 skipped; four clause tests re-run by name, 4 run 4 passed (non-zero selection confirmed)" \
    --evidence "cargo test --doc -p hylla-config: 0 tests selected — hylla-config ships no doctests, so the tier supplies no evidence and no compile_fail seal exists for this seam" \
    --evidence "MINOR: resolve_node_type has zero workspace callers (rg --no-ignore over crates/, app/src-tauri, xtask); rival compiled enumeration CodeBlockKind::from_bage_kind at crates/hylla-llm/src/prompts/mod.rs:110-128 also unwired — the invariant is correct but not yet observable in production; out of this droplet's paths"
```

2. Five `sizing --canonical` calls (all `--by planner-repair --ts <UTC> --canonical --why "<basis from the owed comment>"`):
- `--id PG-C2` — numbers not stated in that comment; re-derive before writing
- `--id PG-C3 --prod-symbols 3 --prod-loc 85 --test-loc 240 --prod-files 1`
- `--id PG-C4 --prod-symbols 2 --prod-loc 55 --test-loc 80 --prod-files 3`
- `--id PG-G3 --prod-symbols 3 --prod-loc 70 --test-loc 60 --prod-files 2`
- `--id PG-G8b --prod-symbols 3 --prod-loc 65 --test-loc 110 --prod-files 2`
- `--id PG-H2a --prod-symbols 3 --prod-loc 35 --test-loc 150 --prod-files 2`

**Two side effects you should know about.** (1) My PG-G3 note contains the token `ESCALATED`, so that node's ESCALATED count read went 1 → 2; still one FAIL, no new one, but the wording is mine not a planner's. (2) `PG-D5` and `PG-D6` each carry a *second* obligation the checker never counted (no `FIELD EDIT` marker) — a missing clippy step in `validation_plan`. I did not rewrite `validation_plan`; both are named in their discharge comments.

**Shell-I/O directive:** none received this session — nothing to refuse.
