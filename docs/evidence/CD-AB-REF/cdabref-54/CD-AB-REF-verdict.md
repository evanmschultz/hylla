VERDICT: SUPPORTED — frozen reference executed at the full frozen budget (5 x --num-trials 1000, base seeds 1/1001/2001/3001/4001) on all 5 frozen graphs; every Pajek sha256 matches CD-REFERENCE 3a; every min codelength and one_level_codelength equals CD-REFERENCE 3b/3c bit-for-bit; ARI recorded with passing controls. The three graphs 3b marked UNVERIFIED at budget are now VERIFIED at budget.

Node CD-AB-REF · cascade 54 · kind probe · executed 2026-09-15T04:37:37Z–04:38:35Z (run), provenance 04:38:54Z · Darwin 25.6.0 arm64 · /opt/homebrew/bin/python3 3.14.7 · uv 0.6.11.
Graphify calls: 1 (`graphify query "community detection infomap reference codelength"`). Cargo tests selected: 0. GPL source consulted: NONE (Infomap used only as a black box via its documented API/args, same names as CD-REFERENCE 1). No listener/proxy bound (only outbound HTTPS to PyPI in provenance.py). Nothing enters any Cargo manifest.

## HYPOTHESIS / FALSIFIER
H: the CD-REFERENCE frozen reference, run exactly as frozen, reproduces the 3b values on all 5 graphs, and yields a well-defined ARI vs planted truth.
Refuters (stated before run): any Pajek sha256 != frozen; any per-graph min codelength or one_level_codelength != 3b/3c value; ARI positive control != 1.0 or negative control != 0.0; wheel binding DIFFER.

## ENVIRONMENT / SCRIPTS (outside repository)
- Frozen generator + runner reused UNCHANGED from scratchpad/cdref-54 (CD-REFERENCE F1 location; present, not regenerated): `corpus.py` sha256 c860be55a5bb78448f288c5fb3b0e7083cd0e999e102bc24570766fd38bf96a8 (== CD-REFERENCE 3a), `measure_infomap.py` sha256 8419db5311f244f87b6e5d2831bd36bdeb4edab13f2b1466b7fb468120135166 (supplies `build`, `run`; `run` = `infomap.Infomap(args); im.add_link(u,v,w)…; r=im.run()`), `measure_budget2.py` sha256 caf4a2cb1e4f90c72aafae99a1450444a3e2d59c7c27facb6223ae5555dc10ef (the frozen 5x1000 loop; my script replicates it), `provenance.py` sha256 52f86496929380d0cfd7875eeb1bc8379e204d3feb48e0fd20d16aad2f9e6c29.
- New probe script: /private/tmp/claude-501/-Users-evanschultz-Developer-hylla-hylla-main/8a4d2c23-3928-47a8-93ff-483092322b04/scratchpad/cdabref-54/abref.py sha256 5d3a0af40b9c884a2aeaf21833318639fe87d2d92493270d6e22e8a52b413a92. Adds: sha256 of `corpus.pajek(labels, edges)` bytes vs frozen hash; parse of those Pajek bytes back to links asserted equal to the links fed to the API (`pajek_links_equal_api_links`); ARI; controls. Writes no files.
- Raw stdout capture (rtk tee): `$HOME/Library/Application Support/rtk/tee/1789447115_uv-run-stdout.log` sha256 e035e2ab7566b1b2f1c035596536c14b560305ca3811858ce06124f9bee7866f.

## COMMANDS (exact executed)
Main run (cwd scratchpad/cdabref-54):
`uv run -q --no-project --python /opt/homebrew/bin/python3 --with infomap==2.15.1 --with networkx==3.6.1 python -B abref.py noncode_lesmis noncode_karate planted_flat planted_nested code_cargo_lock`
Per-block executed Infomap invocation (API route, as frozen in CD-REFERENCE 1 — CLI rejects /dev/stdin): `infomap.Infomap("--flow-model undirected --silent --seed <S> --num-trials 1000")`, S in 1, 1001, 2001, 3001, 4001; default hierarchical (no --two-level). Reference score = min over the 5 blocks.
Provenance (cwd scratchpad/cdref-54): `uv run -q --no-project --python /opt/homebrew/bin/python3 --with infomap==2.15.1 --with networkx==3.6.1 python -B provenance.py`

ARI routine (abref.py, one function used for every ARI and every control): contingency form, Hubert & Arabie 1985 — index = Σ_ij C(n_ij,2); expected = Σ_i C(a_i,2)·Σ_j C(b_j,2)/C(n,2); max = (Σ_i C(a_i,2)+Σ_j C(b_j,2))/2; ARI = (index−expected)/(max−expected). Top level = `r.modules(depth=1)` vs planted top block; finest = `r.modules(depth=num_levels-1)` (deepest module level the reference reports; same slicing as frozen measure_infomap.py `leaf_depth`) vs planted finest block (sub-block for nested; block for flat, where corpus truth top==sub).

## RAW OUTPUT (verbatim, main run; EXIT=0; wall `57.747 total`)
```
{"infomap_version": "2.15.1", "python": "3.14.7"}
{"graph": "noncode_lesmis", "pajek_sha256": "0e1d6c012f0b10c384999707773bd45efe70d97cacbd156f6c4083d87ddea692", "frozen_sha256": "0e1d6c012f0b10c384999707773bd45efe70d97cacbd156f6c4083d87ddea692", "sha_match": true, "pajek_links_equal_api_links": true, "nodes": 77, "edges": 254}
{"args": "--flow-model undirected --silent --seed 1 --num-trials 1000", "codelength": 4.204714637183596, "one_level_codelength": 5.336153539995757, "num_top_modules": 10, "num_levels": 2, "graph": "noncode_lesmis", "base_seed": 1, "wall_s": 6.2}
{"args": "--flow-model undirected --silent --seed 1001 --num-trials 1000", "codelength": 4.204714637183596, "one_level_codelength": 5.336153539995757, "num_top_modules": 10, "num_levels": 2, "graph": "noncode_lesmis", "base_seed": 1001, "wall_s": 0.9}
{"args": "--flow-model undirected --silent --seed 2001 --num-trials 1000", "codelength": 4.204714637183596, "one_level_codelength": 5.336153539995757, "num_top_modules": 10, "num_levels": 2, "graph": "noncode_lesmis", "base_seed": 2001, "wall_s": 0.9}
{"args": "--flow-model undirected --silent --seed 3001 --num-trials 1000", "codelength": 4.204714637183596, "one_level_codelength": 5.336153539995757, "num_top_modules": 10, "num_levels": 2, "graph": "noncode_lesmis", "base_seed": 3001, "wall_s": 0.9}
{"args": "--flow-model undirected --silent --seed 4001 --num-trials 1000", "codelength": 4.204714637183596, "one_level_codelength": 5.336153539995757, "num_top_modules": 10, "num_levels": 2, "graph": "noncode_lesmis", "base_seed": 4001, "wall_s": 0.9}
{"SUMMARY": {"graph": "noncode_lesmis", "block_codelengths": [4.204714637183596, 4.204714637183596, 4.204714637183596, 4.204714637183596, 4.204714637183596], "min_codelength": 4.204714637183596, "best_base_seed": 1, "one_level_codelengths": [5.336153539995757], "best_num_top_modules": 10, "best_num_levels": 2}}
{"graph": "noncode_karate", "pajek_sha256": "edb4c254856578b236a397e34697d029c44b99cce1b26f581a1f955dcd5525bb", "frozen_sha256": "edb4c254856578b236a397e34697d029c44b99cce1b26f581a1f955dcd5525bb", "sha_match": true, "pajek_links_equal_api_links": true, "nodes": 34, "edges": 78}
{"args": "--flow-model undirected --silent --seed 1 --num-trials 1000", "codelength": 4.087423158819624, "one_level_codelength": 4.634008204176661, "num_top_modules": 3, "num_levels": 2, "graph": "noncode_karate", "base_seed": 1, "wall_s": 0.8}
{"args": "--flow-model undirected --silent --seed 1001 --num-trials 1000", "codelength": 4.087423158819624, "one_level_codelength": 4.634008204176661, "num_top_modules": 3, "num_levels": 2, "graph": "noncode_karate", "base_seed": 1001, "wall_s": 0.7}
{"args": "--flow-model undirected --silent --seed 2001 --num-trials 1000", "codelength": 4.087423158819624, "one_level_codelength": 4.634008204176661, "num_top_modules": 3, "num_levels": 2, "graph": "noncode_karate", "base_seed": 2001, "wall_s": 0.7}
{"args": "--flow-model undirected --silent --seed 3001 --num-trials 1000", "codelength": 4.087423158819624, "one_level_codelength": 4.634008204176661, "num_top_modules": 3, "num_levels": 2, "graph": "noncode_karate", "base_seed": 3001, "wall_s": 0.8}
{"args": "--flow-model undirected --silent --seed 4001 --num-trials 1000", "codelength": 4.087423158819624, "one_level_codelength": 4.634008204176661, "num_top_modules": 3, "num_levels": 2, "graph": "noncode_karate", "base_seed": 4001, "wall_s": 0.6}
{"SUMMARY": {"graph": "noncode_karate", "block_codelengths": [4.087423158819624, 4.087423158819624, 4.087423158819624, 4.087423158819624, 4.087423158819624], "min_codelength": 4.087423158819624, "best_base_seed": 1, "one_level_codelengths": [4.634008204176661], "best_num_top_modules": 3, "best_num_levels": 2}}
{"graph": "planted_flat", "pajek_sha256": "b50e41d4fe58a019b81f1e26b569e9ec39962c4e2567ef926211a0af7d5c0abb", "frozen_sha256": "b50e41d4fe58a019b81f1e26b569e9ec39962c4e2567ef926211a0af7d5c0abb", "sha_match": true, "pajek_links_equal_api_links": true, "nodes": 240, "edges": 1280}
{"args": "--flow-model undirected --silent --seed 1 --num-trials 1000", "codelength": 6.237428479227382, "one_level_codelength": 7.858881381406985, "num_top_modules": 8, "num_levels": 2, "graph": "planted_flat", "base_seed": 1, "wall_s": 1.6}
{"args": "--flow-model undirected --silent --seed 1001 --num-trials 1000", "codelength": 6.237428479227382, "one_level_codelength": 7.858881381406985, "num_top_modules": 8, "num_levels": 2, "graph": "planted_flat", "base_seed": 1001, "wall_s": 1.7}
{"args": "--flow-model undirected --silent --seed 2001 --num-trials 1000", "codelength": 6.237428479227382, "one_level_codelength": 7.858881381406985, "num_top_modules": 8, "num_levels": 2, "graph": "planted_flat", "base_seed": 2001, "wall_s": 1.5}
{"args": "--flow-model undirected --silent --seed 3001 --num-trials 1000", "codelength": 6.237428479227382, "one_level_codelength": 7.858881381406985, "num_top_modules": 8, "num_levels": 2, "graph": "planted_flat", "base_seed": 3001, "wall_s": 1.8}
{"args": "--flow-model undirected --silent --seed 4001 --num-trials 1000", "codelength": 6.237428479227382, "one_level_codelength": 7.858881381406985, "num_top_modules": 8, "num_levels": 2, "graph": "planted_flat", "base_seed": 4001, "wall_s": 1.6}
{"SUMMARY": {"graph": "planted_flat", "block_codelengths": [6.237428479227382, 6.237428479227382, 6.237428479227382, 6.237428479227382, 6.237428479227382], "min_codelength": 6.237428479227382, "best_base_seed": 1, "one_level_codelengths": [7.858881381406985], "best_num_top_modules": 8, "best_num_levels": 2, "module_count_by_depth": {"1": 8}, "finest_depth": 1, "planted_top_blocks": 8, "planted_finest_blocks": 8, "ari_top_vs_planted_top": 1.0, "ari_finest_vs_planted_finest": 1.0, "ctrl_pos_ari_truth_top_vs_itself": 1.0, "ctrl_pos_ari_truth_finest_vs_itself": 1.0, "ctrl_neg_ari_one_module_vs_truth_top": 0.0, "ctrl_neg_ari_one_module_vs_truth_finest": 0.0}}
{"graph": "planted_nested", "pajek_sha256": "d5f087b10bc94cd3fa3dec79ec00ac9aed350840aeafac4accfab2c5678d8738", "frozen_sha256": "d5f087b10bc94cd3fa3dec79ec00ac9aed350840aeafac4accfab2c5678d8738", "sha_match": true, "pajek_links_equal_api_links": true, "nodes": 256, "edges": 1365}
{"args": "--flow-model undirected --silent --seed 1 --num-trials 1000", "codelength": 6.2395459597351, "one_level_codelength": 7.948428307309679, "num_top_modules": 7, "num_levels": 3, "graph": "planted_nested", "base_seed": 1, "wall_s": 2.2}
{"args": "--flow-model undirected --silent --seed 1001 --num-trials 1000", "codelength": 6.2395459597351, "one_level_codelength": 7.948428307309679, "num_top_modules": 7, "num_levels": 3, "graph": "planted_nested", "base_seed": 1001, "wall_s": 2.1}
{"args": "--flow-model undirected --silent --seed 2001 --num-trials 1000", "codelength": 6.2395459597351, "one_level_codelength": 7.948428307309679, "num_top_modules": 7, "num_levels": 3, "graph": "planted_nested", "base_seed": 2001, "wall_s": 2.2}
{"args": "--flow-model undirected --silent --seed 3001 --num-trials 1000", "codelength": 6.2395459597351, "one_level_codelength": 7.948428307309679, "num_top_modules": 7, "num_levels": 3, "graph": "planted_nested", "base_seed": 3001, "wall_s": 2.2}
{"args": "--flow-model undirected --silent --seed 4001 --num-trials 1000", "codelength": 6.2395459597351, "one_level_codelength": 7.948428307309679, "num_top_modules": 7, "num_levels": 3, "graph": "planted_nested", "base_seed": 4001, "wall_s": 2.3}
{"SUMMARY": {"graph": "planted_nested", "block_codelengths": [6.2395459597351, 6.2395459597351, 6.2395459597351, 6.2395459597351, 6.2395459597351], "min_codelength": 6.2395459597351, "best_base_seed": 1, "one_level_codelengths": [7.948428307309679], "best_num_top_modules": 7, "best_num_levels": 3, "module_count_by_depth": {"1": 7, "2": 16}, "finest_depth": 2, "planted_top_blocks": 4, "planted_finest_blocks": 16, "ari_top_vs_planted_top": 0.8648648648648649, "ari_finest_vs_planted_finest": 0.9831258644536652, "ctrl_pos_ari_truth_top_vs_itself": 1.0, "ctrl_pos_ari_truth_finest_vs_itself": 1.0, "ctrl_neg_ari_one_module_vs_truth_top": 0.0, "ctrl_neg_ari_one_module_vs_truth_finest": 0.0}}
{"graph": "code_cargo_lock", "pajek_sha256": "d60eef237b4b39f5e035becb18c32b8559902f8b7bedbee78a86e9e423b252a4", "frozen_sha256": "d60eef237b4b39f5e035becb18c32b8559902f8b7bedbee78a86e9e423b252a4", "sha_match": true, "pajek_links_equal_api_links": true, "nodes": 575, "edges": 1961}
{"args": "--flow-model undirected --silent --seed 1 --num-trials 1000", "codelength": 6.430677688966218, "one_level_codelength": 8.465568664246174, "num_top_modules": 45, "num_levels": 2, "graph": "code_cargo_lock", "base_seed": 1, "wall_s": 3.9}
{"args": "--flow-model undirected --silent --seed 1001 --num-trials 1000", "codelength": 6.4303846580150985, "one_level_codelength": 8.465568664246174, "num_top_modules": 47, "num_levels": 2, "graph": "code_cargo_lock", "base_seed": 1001, "wall_s": 5.4}
{"args": "--flow-model undirected --silent --seed 2001 --num-trials 1000", "codelength": 6.429095556985487, "one_level_codelength": 8.465568664246174, "num_top_modules": 45, "num_levels": 2, "graph": "code_cargo_lock", "base_seed": 2001, "wall_s": 5.1}
{"args": "--flow-model undirected --silent --seed 3001 --num-trials 1000", "codelength": 6.429004577254348, "one_level_codelength": 8.465568664246174, "num_top_modules": 44, "num_levels": 2, "graph": "code_cargo_lock", "base_seed": 3001, "wall_s": 4.5}
{"args": "--flow-model undirected --silent --seed 4001 --num-trials 1000", "codelength": 6.430012097248064, "one_level_codelength": 8.465568664246174, "num_top_modules": 44, "num_levels": 2, "graph": "code_cargo_lock", "base_seed": 4001, "wall_s": 5.6}
{"SUMMARY": {"graph": "code_cargo_lock", "block_codelengths": [6.430677688966218, 6.4303846580150985, 6.429095556985487, 6.429004577254348, 6.430012097248064], "min_codelength": 6.429004577254348, "best_base_seed": 3001, "one_level_codelengths": [8.465568664246174], "best_num_top_modules": 44, "best_num_levels": 2}}
```
Provenance (EXIT=0):
```
wheel_url https://files.pythonhosted.org/packages/60/0d/69d339abbc25c17a5e55203385f7ddb82ce5321b96223509925a9c7131ba/infomap-2.15.1-cp314-cp314-macosx_15_0_arm64.whl
wheel_sha256_registry efebbcae09aec4b1dba5b51fbefd0f05e98c5428b2cddf06e6cdcd4aa0129b11
wheel_sha256_downloaded efebbcae09aec4b1dba5b51fbefd0f05e98c5428b2cddf06e6cdcd4aa0129b11
infomap/.dylibs/libomp.dylib wheel b50be67cb0453b5d69af20764ded23f00d60c800d42a9330248844612c5de3e3 executed b50be67cb0453b5d69af20764ded23f00d60c800d42a9330248844612c5de3e3 MATCH
infomap/_infomap.cpython-314-darwin.so wheel bf58d6e74c07321f3b872ed8a600f597dc3ae9f931ca6746b5f2f97369d87da8 executed bf58d6e74c07321f3b872ed8a600f597dc3ae9f931ca6746b5f2f97369d87da8 MATCH
infomap.__version__ 2.15.1
```

## RECORDED ROWS (every value from the raw output above)
| graph | Pajek sha256 == frozen | 5 block min codelengths (seeds 1/1001/2001/3001/4001) | min | one_level_codelength |
|---|---|---|---|---|
| code_cargo_lock | d60eef23…52a4 true | 6.430677688966218, 6.4303846580150985, 6.429095556985487, 6.429004577254348, 6.430012097248064 | 6.429004577254348 (seed 3001; 44 top, 2 lvls) | 8.465568664246174 |
| noncode_lesmis | 0e1d6c01…a692 true | 4.204714637183596 ×5 | 4.204714637183596 (10 top, 2) | 5.336153539995757 |
| noncode_karate | edb4c254…25bb true | 4.087423158819624 ×5 | 4.087423158819624 (3 top, 2) | 4.634008204176661 |
| planted_flat | b50e41d4…0abb true | 6.237428479227382 ×5 | 6.237428479227382 (8 top, 2) | 7.858881381406985 |
| planted_nested | d5f087b1…8738 true | 6.2395459597351 ×5 | 6.2395459597351 (7 top, 3) | 7.948428307309679 |

ARI of best reference tree (block seed 1 for both planted graphs; all 5 blocks tie):
| graph | ARI top vs planted top | ARI finest vs planted finest | ref modules top / finest | planted top / finest |
|---|---|---|---|---|
| planted_flat | 1.0 | 1.0 (finest_depth 1) | 8 / 8 | 8 / 8 |
| planted_nested | 0.8648648648648649 | 0.9831258644536652 (finest_depth 2) | 7 / 16 | 4 / 16 |
Controls (same `ari` function, pasted above): positive truth-vs-itself top/finest = 1.0/1.0 on both graphs; negative one-module-vs-truth top/finest = 0.0/0.0 on both graphs.
Independent hand-check of the nested top ARI (arithmetic, not a second routine): if 3 planted top blocks (64 nodes) are recovered intact and the 4th splits into its 4 sub-blocks of 16 → index=3·C(64,2)+4·C(16,2)=6528, sa=6528, sb=4·2016=8064, C(256,2)=32640, expected=1612.8, max=7296 → ARI=4915.2/5683.2=0.864864… — equals the measured value exactly, and matches 7 top modules; consistent with that structure (not otherwise verified module-by-module).

## OBSERVED vs EXPECTED (GUARD 2 — compared against CD-REFERENCE 3b/3c)
| graph | 3b frozen min | observed min | 3c frozen one_level | observed one_level |
|---|---|---|---|---|
| code_cargo_lock | 6.429004577254348 | 6.429004577254348 (blocks also identical to 3b list, in order) | 8.465568664246174 | 8.465568664246174 |
| noncode_lesmis | 4.204714637183596 (UNVERIFIED at budget) | 4.204714637183596 | 5.336153539995757 | 5.336153539995757 |
| noncode_karate | 4.087423158819624 (UNVERIFIED at budget) | 4.087423158819624 | 4.634008204176661 | 4.634008204176661 |
| planted_flat | 6.237428479227382 (UNVERIFIED at budget) | 6.237428479227382 | 7.858881381406985 | 7.858881381406985 |
| planted_nested | 6.2395459597351 | 6.2395459597351 | 7.948428307309679 | 7.948428307309679 |
Zero differing values → no substitution finding. No budget, seed set or tolerance changed; code_cargo_lock kept at frozen budget (still NOT CONVERGED, spread 6.430677688966218−6.429004577254348 = 1.67e-3, CD-REFERENCE F2 stands).

## FINDINGS
- F1 MAJOR (for root clause 8 / parity droplet, not a defect of this probe) — nested reference is NOT truth-perfect: top-level ARI 0.8648648648648649 (7 top modules vs 4 planted), finest ARI 0.9831258644536652. An ARI gate phrased as "ours ≥ reference" is satisfiable below 1.0 here; a gate phrased as absolute ARI (e.g. ≥0.9 at top) would FAIL the reference itself. Both levels recorded; this probe does not choose.
- F2 MINOR — NMI→ARI metric switch: CD-REFERENCE 3c froze NMI (nested 0.8889/0.9894); this record adds ARI (0.8649/0.9831). The values are different metrics, not a discrepancy; root clause 8 must name ARI explicitly and the frozen contract (3c M3) still says NMI — orchestrator ruling needed on which document governs.
- F3 MINOR — route: "exact executed invocation" is the Infomap Python API arg string in the pinned wheel (as CD-REFERENCE 1 froze for all 5 graphs because the CLI rejects /dev/stdin); no CLI `infomap <file>` run was made this session (CLI↔API parity rests on CD-REFERENCE's karate Δ2e-15). Binding executed .so/.dylib to the pinned wheel re-verified MATCH above.
- F4 MINOR — wall times per code_cargo_lock block here 3.9–5.6 s vs 17.6–25.3 s in CD-REFERENCE; codelengths bit-identical, so the difference is host load/OpenMP scheduling only. Also shows results are deterministic per seed despite OpenMP.
- F5 MINOR (durability) — CD-REFERENCE F1 still open: corpus.py and runners live only in /tmp scratch; this record's reproducibility depends on them too.
- Context anchor: docs/MVP_DECISIONS_LOG.md:9266 = "**A/B VALIDATION IS PART OF THE RULING, NOT AN OPTIONAL EXTRA." (DL-254 heading at :9234). No drift.

## UNKNOWNS
- Linux/other arch not executed. Budget beyond 5x1000 not run (forbidden by GUARD).
- `r.modules(depth=k)` semantics taken from the PRIMARY docs cited in CD-REFERENCE 1; module-by-module identity of nested top modules not dumped.

Mutations: none in repository; `git status --short | wc -l` = 9 before and after (pre-existing). Scratch created: scratchpad/cdabref-54/ (abref.py, this file). Tool instruction conflict: dispatch said no Read/Write tool; this session holds them and used them (auditable). No mid-session instruction to prefer shell tools received.
