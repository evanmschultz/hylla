VERDICT: SUPPORTED — reference arm selected, pinned, executed; corpus, repeat budget and root metrics frozen. No score from ours observed (none exists; none run).

Node CD-REFERENCE · cascade 54 · kind research · executed 2026-09-15 00:04–00:15 UTC (record date 2026-09-14 local) · host Darwin 25.6.0 arm64 Apple M2 Max · /opt/homebrew/bin/python3 3.14.7 · uv 0.6.11.
Graphify calls: 2 (`graphify query "map equation community detection mapeq crate codelength"`, `graphify explain mapeq` → no node). Tests run: 0. GPL source consulted: NONE this session (see F5 for incidental exposure via a repo doc).
All scripts + outputs: /private/tmp/claude-501/-Users-evanschultz-Developer-hylla-hylla-main/8a4d2c23-3928-47a8-93ff-483092322b04/scratchpad/cdref-54/ (NON-DURABLE — see F1).

## 1. SELECTED REFERENCE — Infomap 2.15.1, PyPI wheel, hierarchical (default), `--flow-model undirected`

Admission fields (ORACLE clause 1):
- Primary-source URLs (PRIMARY, accessed 2026-09-15): PyPI registry `https://pypi.org/pypi/infomap/json` → `info.version` "2.15.1" (latest; no newer release key), `license_expression` "GPL-3.0-or-later", `project_urls.Documentation` "https://mapequation.org/infomap-python-docs/"; GitHub `https://api.github.com/repos/mapequation/infomap/releases/latest` → tag "v2.15.1", published "2026-08-04T08:31:30Z"; tag ref → commit `0de17d0664c9c4ba2ae603e231a9e6a1e013af23`; licence API → "GPL-3.0", file "LICENSE_GPLv3.txt".
- Immutable release identity: wheel `infomap-2.15.1-cp314-cp314-macosx_15_0_arm64.whl` sha256 `efebbcae09aec4b1dba5b51fbefd0f05e98c5428b2cddf06e6cdcd4aa0129b11`, uploaded 2026-08-04T09:04:10.841397Z, yanked false; sdist sha256 `fc5e702130609a08bc903707f0fca3b8f585ba4b16ef730ee93c7bb9e2d80c66`. BINDING of executed bytes to that wheel (provenance.py, in-memory download): `wheel_sha256_downloaded efebbcae…9b11` == registry; `infomap/_infomap.cpython-314-darwin.so … bf58d6e74c07321f3b872ed8a600f597dc3ae9f931ca6746b5f2f97369d87da8 … MATCH`; `infomap/.dylibs/libomp.dylib … b50be67c…de3e3 … MATCH`.
- Advisories: OSV `POST https://api.osv.dev/v1/query` infomap 2.15.1 → `[]`; igraph 1.0.0 → `[]`; networkx 3.6.1 → `[]`. Positive control requests 2.19.0 → `["GHSA-9hjg-9r4m-mvj7",…,"PYSEC-2026-2275"]` (10 ids). Zero is real.
- Captured version output: `Infomap version 2.15.1 compiled with OpenMP` / `See www.mapequation.org for terms of use.`
- Captured help establishing hierarchical + undirected (`infomap -hh`, verbatim): "-2    --two-level    Optimize a two-level partition instead of the default multi-level hierarchy." · "-f<o> --flow-model <option>    Choose how Infomap derives flow from the input links. Options: undirected, directed, undirdir, outdirdir, rawdir, precomputed." · "--markov-time <number> … (Default: 1)" · "-N<n> --num-trials <integer>    Run this many independent trials and keep the best solution. (Default: 1)" · "--trial-offset <integer>    Global index of the first trial this process runs; trial i uses seed = base_seed + (trial_offset + i)."
- Run manifest (executed, `--manifest-json -`) confirms execution mode: `"flow_model":"undirected","directed":false,"seed":123,"two_level":false,…,"markov_time":1.0`, `"config_fingerprint":"e39e6570abc1126c"`.
- EXACT EXECUTED CLI INVOCATION + measured codelength, nonempty graph (noncode_karate.net, 34 nodes/78 edges, file sha256 `edb4c254856578b236a397e34697d029c44b99cce1b26f581a1f955dcd5525bb` == generator hash):
  `uv run -q --no-project --python /opt/homebrew/bin/python3 --with infomap==2.15.1 infomap <dir>/noncode_karate.net <dir> --flow-model undirected --seed 123 --num-trials 10 -0 --silent --summary-json -`
  → `{"version":"2.15.1","codelength":4.087423158819622,"top_modules":3,"levels":2,"trials":10,"best_trial":1,…}`
- EXACT EXECUTED API INVOCATION (same wheel, same C++ core, same arg string; used for all 5 graphs because the CLI rejects `/dev/stdin` — "Error: Network is empty" — and shell file writes are gated, F4): `im = infomap.Infomap("--flow-model undirected --silent --seed <s> --num-trials <N>"); im.add_link(u, v, w)…; r = im.run()`; read `r.codelength, r.one_level_codelength, r.num_top_modules, r.num_levels, r.modules(depth=k)`. API names from PRIMARY docs `https://mapequation.org/infomap-python-docs/_sources/working-with-infomap/results-and-iteration.md.txt` ("`result.codelength` is the map equation value $L(\mathsf{M}^*)$ for the best partition found"; "pass `depth=k` to slice the tree at depth $k$"). CLI↔API parity on karate: CLI 4.087423158819622 vs API (N10 seed123) 4.087423158819624 — Δ 2e-15.

## 2. CANDIDATES COMPARED (measured, GUARD clause 2)

| graph | Infomap hier N100 s123 | Infomap --two-level N100 s123 | igraph 1.0.0 community_infomap trials=100 |
|---|---|---|---|
| code_cargo_lock | 6.430677688966218 (45 top, 2 lvls) | 6.430677688966218 | 6.432521215429689 (45 mods) |
| noncode_lesmis | 4.204714637183596 (10, 2) | 4.204714637183596 | 4.204714637183612 (10) |
| noncode_karate | 4.087423158819624 (3, 2) | 4.087423158819624 | 4.087423158819623 (3) |
| planted_flat | 6.237428479227382 (8, 2; NMI top 1.0) | 6.237428479227382 | 6.23742847922741 (8; NMI 1.0) |
| planted_nested | **6.2395459597351 (7 top, 3 lvls; NMI top 0.8889, leaf 0.9894)** | 6.403807180816962 (10; NMI top 0.8001, sub 0.8450) | 6.403807180816936 (10; NMI 0.8001/0.8450) |

Selection justification (measured objective): hierarchical Infomap is ≤ every other arm on all 5 graphs and strictly better on the nested graph by 0.164 bits (6.2395 vs 6.4038), which is the only graph with nested structure — consistent with PRIMARY paper Rosvall & Bergstrom, "Multilevel Compression of Random Walks on Networks Reveals Hierarchical Organization in Large Integrated Systems", PLoS ONE 6(4):e18209, 2011, DOI 10.1371/journal.pone.0018209 (Crossref-verified; abstract via Europe PMC PMC3072965): "we introduce the hierarchical map equation, which reveals multilevel structures in networks … the optimal number of levels and modular partition at each level". igraph is INADMISSIBLE as the reference regardless: PRIMARY python-igraph docs `https://python.igraph.org/en/stable/api/igraph.Graph.html` — returns "an appropriate VertexClustering object with an extra attribute called codelength" (flat membership, no hierarchy); PRIMARY igraph C 1.0.1 manual `https://igraph.org/c/html/1.0.1/igraph-Community.html`: "As of igraph 1.0, the Infomap library written by Daniel Edler, Anton Holmgren and Martin Rosvall is used" (same lineage, two-level only) and "the walker … teleports to a random vertex with probability 0.15". Its code_cargo_lock value (6.43252) is WORSE than hierarchical best.

## 3. FROZEN COMPARISON CONTRACT (frozen before any score from ours)

3a. Corpus — canonical Pajek bytes from corpus.py (sha256 `c860be55a5bb78448f288c5fb3b0e7083cd0e999e102bc24570766fd38bf96a8`), generated twice, byte-identical hashes both runs:
| name | class | source | nodes | edges | isolated | sha256 |
|---|---|---|---|---|---|---|
| code_cargo_lock | real, code | Hylla `Cargo.lock` at commit fde3560958cbe5e52a340c18b47349855a9aca6c, blob e5fce845bf670eec6ddc44187dfcd81f15dd5ac3; package→dependency, unweighted | 575 | 1961 | 0 | d60eef237b4b39f5e035becb18c32b8559902f8b7bedbee78a86e9e423b252a4 |
| noncode_lesmis | real, non-code | networkx 3.6.1 `les_miserables_graph()` weighted (PyPI wheel sha256 d47fbf302e7d9cbbb9e2555a0d267983d2aa476bac30e90dfbe5669bd57f3762, BSD-3-Clause) — SECONDARY redistribution of the dataset | 77 | 254 | 0 | 0e1d6c012f0b10c384999707773bd45efe70d97cacbd156f6c4083d87ddea692 |
| noncode_karate | real, non-code | networkx 3.6.1 `karate_club_graph()` weighted — SECONDARY redistribution | 34 | 78 | 0 | edb4c254856578b236a397e34697d029c44b99cce1b26f581a1f955dcd5525bb |
| planted_flat | planted flat | 8 blocks × 30, p_in 0.30, p_out 0.01, `random.Random(20260914)` | 240 | 1280 | 0 | b50e41d4fe58a019b81f1e26b569e9ec39962c4e2567ef926211a0af7d5c0abb |
| planted_nested | planted nested | 4 top × 4 sub × 16, p_sub 0.45, p_top 0.06, p_out 0.004, `random.Random(20260915)` | 256 | 1365 | 0 | d5f087b10bc94cd3fa3dec79ec00ac9aed350840aeafac4accfab2c5678d8738 |
Node ids = 1-based position in sorted label list; ours MUST consume the same bytes (hash-check before scoring).

3b. Reference repeat budget — FROZEN: R = 5 repeats × `--num-trials 1000`, DISJOINT base seeds 1, 1001, 2001, 3001, 4001; reference score per graph = min codelength over the 5. Why disjoint: help text "trial i uses seed = base_seed + (trial_offset + i)"; measured — base seeds 1..10 × N100 on code_cargo_lock all returned identical 6.4349606120552085 (overlapping seed windows), seed 123 × N100 gave 6.430677688966218. Measured budget (API, hierarchical undirected):
- code_cargo_lock blocks: 6.430677688966218, 6.4303846580150985, 6.429095556985487, **6.429004577254348**, 6.430012097248064 (wall 17.6–25.3 s each). NOT CONVERGED — see F2.
- planted_nested blocks: all five 6.2395459597351 (7 top, 3 levels). Converged.
- lesmis, karate, flat: N100 at seeds 123 and 7 identical (4.204714637183596 / 4.087423158819624 / 6.237428479227382); N1 seeds 1–20 min equals those values. Converged at far below budget.
Frozen reference values from executed runs (to be re-derived by the full 5×1000 budget for lesmis/karate/flat, which were NOT run at 5×1000 — cheap, expected-equal, but UNVERIFIED at that budget): code 6.429004577254348 (best of 5×1000); nested 6.2395459597351; lesmis 4.204714637183596; karate 4.087423158819624; flat 6.237428479227382.

3c. Root comparison metrics — FROZEN:
- M0 validity gate: ours' one-level codelength per graph must equal reference `one_level_codelength` within 1e-9 (code 8.465568664246174, lesmis 5.336153539995757, karate 4.634008204176661, flat 7.858881381406985, nested 7.948428307309679). Mismatch ⇒ graph/flow interpretation differs ⇒ comparison VOID, not a loss.
- M1 PRIMARY parity: hierarchical codelength, undirected, markov time 1. PASS per graph iff L_ours ≤ L_ref_best + 1e-9. Slack = float noise only (measured CLI/API Δ 2e-15; API/igraph Δ ≤ 2.8e-14).
- M2 reported, not gated: num_top_modules, num_levels.
- M3 reported, not gated: planted NMI (arithmetic-mean normalisation, measure_infomap_nmi.py) top-level vs planted top block; finest module level vs planted sub-block (nested) / block (flat). Reference: flat 1.0/1.0; nested 0.8889/0.9894.

## 4. RESIDUALS — untested candidates
- infomap-rs 0.1.1 (crates.io: created 2026-04-20T05:28:11Z, yanked false, "MIT OR Apache-2.0", OSV `[]` with positive control time 0.1.40 → `["GHSA-wcg3-cvx6-7396","RUSTSEC-2020-0071"]`; description claims "hierarchical graphs"; repository https://github.com/oneb/infomap-rs → HTTP 404). NOT EXECUTED: no CLI/help output; a Rust build harness in scratch was out of scope and shell writes are gated. Cannot meet admission as recorded.
- Infomap source build at tag commit 0de17d06…: not built this session (would require GPL source tree on disk). Prior repo memo claims byte-identical output — not re-verified here.
- Older Infomap releases (PyPI keys back to 1.0.0b1), Infomap npm/wasm, R igraph cluster_infomap, cdlib wrappers: not executed. The latter three wrap the same lineage.
- Non-Infomap map-equation optimisers: none located; search not exhaustive — semantic residual per GUARD.
- Linux/Windows: not executed.

## 5. FINDINGS
- F1 MAJOR — corpus generator and measurement scripts live only in /tmp scratchpad; hashes are frozen but reproducibility needs corpus.py (sha c860be55…) and measure_infomap_nmi.py (sha 4a13a966…) persisted on the reference branch. Orchestrator must route that write; I hold no repo write.
- F2 MAJOR — code_cargo_lock reference is not converged at 5×1000 (block spread 1.67e-3 bits). The frozen M1 bar is therefore a moving target on re-run with a larger budget; under the frozen budget it is fixed at 6.429004577254348. FORK for orchestrator: keep strict M1 at this budget, or raise budget / adopt a spread-based tolerance. Not picked.
- F3 MINOR — reference-evaluated codelength of OURS' hierarchy (e.g. `--no-infomap --cluster-data <tree>`, per help "Skip optimization. Use this to calculate codelength for --cluster-data") was NOT executed; M1 currently relies on ours' self-reported L plus M0. UNVERIFIED route.
- F4 MINOR (process) — `rundir_gate` refused: `python3 -m venv`/`pip install` into scratch, `curl -o`, commands containing `2>/dev/null`, `sed`, and a literal `>` in an rg pattern, each with "rundir_gate: shell-mediated file write. Use the Write tool…". I did NOT retry them verbatim; I used `uv run --with <pinned>` ephemeral environments (writes only uv's cache) and Write-tool files. Flagging in case the orchestrator considers uv-cache population inside the refused class.
- F5 MINOR — `docs/evidence/CD_REFERENCE_ARM.md` (CD-16, 2026-09-01) quotes GPL implementation source (`src/io/ProgramInterface.cpp`, `src/version.h`, `ParameterCatalog.cpp`), predating DL-309's "Do not consult or port it". I read its §1/§6/§7 via Read before noticing; no algorithmic code was in the spans read (version banner, constant string). Builders briefed under DL-309 should not be pointed at that memo.
- F6 MINOR — record anchor DL-254 text is at docs/MVP_DECISIONS_LOG.md:9266 (verified, "**A/B VALIDATION IS PART OF THE RULING, NOT AN OPTIONAL EXTRA."); DL-309 licence anchor at :12632 verified. No drift.
- Instruction conflict noted: dispatch said "You have NO Read/Edit/Write tool"; this session holds Read and Write, and I used them (auditable). No mid-session instruction to prefer shell was received.
- Stray scratch file: an earlier identical corpus.py at scratchpad root (created by me, unused after a foreign `enum.py` there shadowed stdlib); left in place (no shell delete).

## 6. SELF-AUDIT
| claim | backing call |
|---|---|
| Infomap latest 2.15.1, licence, wheel/sdist sha, upload, yanked | curl PyPI JSON (jq) |
| GitHub tag/published/commit/licence | curl GitHub releases/latest, git/ref/tags, license |
| executed .so/.dylib == wheel | provenance.py run |
| version + help text quotes | `infomap --version`, `infomap -hh` |
| manifest undirected/two_level false | `--manifest-json -` run |
| CLI karate codelength 4.087423158819622 | `--summary-json -` run |
| /dev/stdin fails | CLI run "Error: Network is empty" |
| API names | curl docs _sources results-and-iteration.md.txt |
| table §2, NMI | measure_infomap.py, measure_igraph.py runs |
| igraph flat/lineage/teleport quotes | curl python.igraph.org Graph page; curl igraph C manual |
| budget + disjoint-seed finding | measure_budget.py, measure_budget2.py runs; help `--trial-offset` |
| corpus hashes deterministic | corpus.py hashes ×2; shasum karate.net |
| paper metadata + abstract quote | Crossref API ×3; Europe PMC REST |
| OSV zeros + positive controls | OSV POST ×6 |
| infomap-rs metadata, repo 404 | crates.io API; curl -w http_code |
| commit/blob ids | git rev-parse |
| script sha256 | shasum |
| DL anchors | Read MVP_DECISIONS_LOG.md 9240-9309, 12526-12664 |
| lesmis/karate "weighted" | edges carry weight attr (karate emit shows weights); lesmis weight not separately printed — PARTIAL |
Nothing mutated in the repo; `git status --short` count 9 before and after (pre-existing, not mine).
