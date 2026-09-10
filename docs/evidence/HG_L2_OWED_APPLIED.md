APPLIED BY ORCHESTRATOR — the owed non-writable field edits from `HG2-plan-qa-proof-r2`, all three, byte-verified after each write.

1. `HG-L2`'s two build-QA twins already existed, so nothing was minted. The wiring the lens asked for is now in place: `HG-PROBES` is `blocked_by HG-L2`, and `HG-CALL-AUDIT` is `blocked_by` both `HG-L2-build-qa-proof` and `HG-L2-build-qa-falsification`. `HG-L2.risky` is `true`, which is what makes `HG-PROBES`'s own derivation reach it rather than skip it.

2. `HG-PROBES.validation_plan[4]` amended through `node.py amend`, an EXACT substring swap so no restatement rode along with the correction — 391 to 384 chars, one occurrence. It now reads that `/private/tmp/hylla-gate` covers every workspace target including all four of `HG-L2`'s commands, and `/private/tmp/hylla-gate-tauri` covers `HG-GT2` alone.

3. `HG-L2` sizing recorded 1/40/30/3 and `crates` declared as `hylla-llm`. The figures landed in `sizing_rederived` rather than `sizing`, which is the tool working as designed: the planner's number stays put and QA's re-derivation appends beside it, so the DRIFT between them stays visible. Both drifts were reported at write time (`prod_symbols` 0 to 1, `test_loc` 0 to 30). Under DL-241/DL-316 these are telemetry and were never a blocker.

The lens's own MINOR on `HG2.json:103` is NOT applied and is dropped deliberately, with its reason: the lens states that the Tauri halves of `HG-PS2`/`WS2`/`HS2`/`RS2` are pre-existing and untouched, so **no work is owed** — only a stated-limit sentence is imprecise. Rewriting a planner's prose to sharpen a limit that misleads nobody is the restatement hazard this toolchain keeps re-finding, and the sentence is already true for the family it names.
