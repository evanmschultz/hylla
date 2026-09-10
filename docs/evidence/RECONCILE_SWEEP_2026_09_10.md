Swept all **11 ready droplets behind passed seals** at HEAD `ebed9a65`: **4 LANDED, 7 REAL, 0 UNDECIDABLE**. Both population scripts were run; MD-50 was outside the live set.

| Droplet | Cascade | Verdict | Evidence |
|---|---|---|---|
| TG-EXPAND-P | 09-toolgate | REAL | `02077788` implements `@P`, but clause 2 requires **every parameter-expansion operator**; the enumeration and ALLOW table cover only `@` transforms. |
| TG-F26 | 09-toolgate | REAL | Clause 1 unmet: `_carrier_payloads` handles shell commands and `eval`, but neither `source` nor `.` feeds its file payload into the unreadable-script refusal. |
| MD-21 | 17-mv-defects | REAL | Clause 1 unmet: `app/playwright.config.ts` still spells embedding-declaration leaves as TypeScript literals instead of importing the committed JSON. |
| MD-27p5 | 17-mv-defects | LANDED | `e045f336`: distinct escaped-string/character fixtures discharge clause 1; partial-invisibility prose and retained bare backend floors discharge clauses 2–3. Existing evidence records both compiled mutation reds. |
| MD-36 | 17-mv-defects | LANDED | `d7d2b74e`: shell-token oracle replaces the substring check (1), hostile arguments retain exact tokens (2), and real `LibsqlError` Display has hostile-key coverage (3). |
| CW-N29k | 23-cascade-writes | REAL | Oracle missing: no test extracts and locks the two docstrings’ shell examples; `_paren_words` still makes the unlocked whitespace claim. |
| CW-N29o | 23-cascade-writes | REAL | Required function-substitution position table and shared substitution-body masking are absent; the existing mask covers other substitution forms. |
| CW-N51 | 23-cascade-writes | LANDED | `e2c51ca4`: computed verdict cases (1), prefix-derived future-persona coverage (2), explicit exemptions (3), and isolated predicate change (4). |
| EV-2-CORRELATION | 29-endpoint-validity | REAL | `94dcc233` covers candidate correlation, but clause 1 also requires verification-correlation discrimination: the target embedding is retired before that query, leaving its weakening unobserved. |
| EV-2-SCOPE-AXES | 29-endpoint-validity | LANDED | `b54d256a`: independently varied artifact/branch/kind fixtures (2), recorded separate mutation reds (1), and test-only change (3). |
| HC-1 | 44-hardcode-conformance | REAL | `80923418` supplies the trace and schema oracle, but acceptance explicitly says the resolver residual is listed in `unknowns`; that field remains empty. **Record-only gap.** |

**REAL dispatch order**

1. **TG-F26** — close the unreadable file-payload enforcement gap.
2. **CW-N29o** — close the required function-substitution coverage gap; serialize after TG-F26.
3. **EV-2-CORRELATION** — add an instrument that actually observes verification-correlation loss.
4. **MD-21** — eliminate the cross-language declaration duplication.
5. **TG-EXPAND-P** — complete the required operator enumeration; preserve the already-landed fix.
6. **CW-N29k** — lock documentation claims to executable cases.
7. **HC-1** — route to the orchestrator for the record discrepancy, **not another code builder**.

EV-2-CORRELATION and MD-21 can proceed alongside one hook droplet.

**Unordered shared-file conflicts:** all six pairs among TG-F26, TG-EXPAND-P, CW-N29k, and CW-N29o share both hook files without ordering between them:

- TG-F26 ↔ TG-EXPAND-P / CW-N29k / CW-N29o
- TG-EXPAND-P ↔ CW-N29k / CW-N29o
- CW-N29k ↔ CW-N29o

**UNDECIDABLE:** none. **Acceptance naming no observable:** none. Additional planning defects: CW-N29k and CW-N29o each store several clauses inside one JSON-encoded string; HC-1 contradicts its empty `unknowns`.

Evidence comments were appended through absolute-path `node.py` for all four LANDED nodes using existing evidence files. **One recording requirement remains incomplete:** MD-36’s existing evidence file contains clause evidence but no SHA. The SHA is verified above; adding it to the comment awaits resolution of your conflicting evidence-file instructions. No status or outcome was changed. Existing execution reports were inspected, not rerun.

No instruction directing shell reads **and heredoc writes over dedicated tools** was received; historical reports describing that directive were not treated as current instructions.

May I add MD-36’s SHA-and-clause comment using safely quoted `node.py comment --body`, since `node.py` cannot create the required evidence file and your rules forbid other writers under `docs/`?

Automatic approval rejected creation of a scratch probe file as outside the project. No probe ran or file was created; this did not prevent the static sweep.
