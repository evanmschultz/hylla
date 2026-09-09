## VERDICT

Keep DL-173 R2's **objective** (map equation) but change its **rationale and its optimizer**: implement the **two-level map equation on the undirected flow model, optimized by a Louvain-style local-move + aggregation loop with deterministic node ordering**. Runner-up: Louvain/CPM with declared γ. Reject label propagation on determinism; reject Leiden as unnecessary for a parity feature; reject Infomap's *directed* flow model outright.

The dispatch named no output path — reporting inline per role.

---

## 1. CANDIDATES — verified facts

**Louvain** — Blondel, Guillaume, Lambiotte, Lefebvre, "Fast unfolding of communities in large networks", arXiv:0803.0476, submitted 2008-03-04. Accessed 2026-09-09.
> "We propose a simple method to extract the community structure of large networks. Our method is a heuristic method that is based on modularity optimization."
> — https://arxiv.org/abs/0803.0476v2

Order-dependence, from the paper body (https://ar5iv.labs.arxiv.org/html/0803.0476, accessed 2026-09-09):
> "the output of the algorithm depends on the order in which the nodes are considered"
> "the ordering of the nodes does not have a significant influence on the modularity that is obtained. However the ordering can influence the computation time"

Complexity: *"computer simulations on large ad-hoc modular networks suggest that its complexity is linear on typical and sparse data"* (same source). **VERDICT: VERIFIED.**

**Leiden** — Traag, Waltman, van Eck, "From Louvain to Leiden: guaranteeing well-connected communities", arXiv:1810.08473, submitted 2018-10-19, revised 2019-10-30. Accessed 2026-09-09. Abstract verbatim:
> "We show that this algorithm has a major defect that largely went unnoticed until now: the Louvain algorithm may yield arbitrarily badly connected communities. In the worst case, communities may even be disconnected, especially when running the algorithm iteratively. In our experimental analysis, we observe that up to 25% of the communities are badly connected and up to 16% are disconnected. To address this problem, we introduce the Leiden algorithm. We prove that the Leiden algorithm yields communities that are guaranteed to be connected."

**VERDICT: VERIFIED.** Note the qualifier *"especially when running the algorithm iteratively"* — the headline 16%/25% is the iterated worst case, not single-pass Louvain.

**Infomap / map equation** — Rosvall & Bergstrom, "Maps of random walks on complex networks reveal community structure", arXiv:0707.0609 (2007-07-04), PNAS 105:1118-1123 (2008); and Rosvall, Axelsson, Bergstrom, "The map equation", arXiv:0906.1405 (2009), Eur. Phys. J. ST, doi:10.1140/epjst/e2010-01179-1. Accessed 2026-09-09. **VERDICT: VERIFIED (existence, authorship, venue).** The PNAS page returned HTTP 403; I read the arXiv record, not the publisher text.

**Label propagation** — Raghavan, Albert, Kumara, arXiv:0709.2938 (2007-09-19). Accessed 2026-09-09, abstract verbatim:
> "we investigate a simple label propagation algorithm that uses the network structure alone as its guide and requires neither optimization of a pre-defined objective function nor prior information about the communities. In our algorithm every node is initialized with a unique label and at every step each node adopts the label that most of its neighbors currently have."

Disqualifying properties, from the body (https://ar5iv.labs.arxiv.org/html/0709.2938, accessed 2026-09-09):
> "there is no unique solution and more than one distinct partition of a network into groups satisfies the stop criterion"
> "subgraphs in the network that are bi-partite or nearly bi-partite in structure lead to oscillations of labels"
> "although one can observe the algorithm beginning to converge significantly after about 5 iterations, the mathematical convergence is hard to prove."

**VERDICT: VERIFIED.** LPA is the cheapest to write and the worst fit: no objective function means no quality number to report, no convergence proof, and a documented multiplicity of valid answers. **Rejected.**

Independent benchmark ranking — Lancichinetti & Fortunato, "Community detection algorithms: a comparative analysis", arXiv:0908.1062, PRE 80:056117 (2009), accessed 2026-09-09: the top performers were the methods of **Rosvall & Bergstrom, Blondel et al., and Ronhovde & Nussinov**, *"each demonstrating 'excellent performance, with the additional advantage of low computational complexity.'"* **VERDICT: PARTIAL** — the fetch returned a summary with only that phrase quoted; treat the ranking as corroborated, the wording as approximate.

---

## 2. RESOLUTION LIMIT — this is the deciding fact, and it decides against modularity

Fortunato & Barthélemy, "Resolution limit in community detection", arXiv:physics/0607100, PNAS 104(1):36-41 (2007). Accessed 2026-09-09, abstract verbatim:
> "We find that modularity optimization may fail to identify modules smaller than a scale which depends on the total number L of links of the network and on the degree of interconnectedness of the modules, even in cases where modules are unambiguously defined. The probability that a module conceals well-defined substructures is the highest if the number of links internal to the module is of the order of √2L or smaller."

**Does it matter for a prose/paper corpus? Yes — more than for code.** Arithmetic on the quoted √(2L) threshold (my derivation, not a quoted claim): at L = 100,000 edges, modules with fewer than ~450 internal links are at risk of being absorbed. The units a reader cares about in a book or paper corpus — a chapter's sections, one paper's related-work cluster — are exactly that size. And the limit *tightens as the corpus grows*, so the feature degrades precisely as the user's library gets more valuable. A code repo at least has package boundaries producing chunky, well-separated modules; prose does not.

The map equation's limit is materially weaker — Kawamoto & Rosvall, "Estimating the resolution limit of the map equation in community detection", arXiv:1402.4385, PRE 91:012809 (2015), accessed 2026-09-09:
> "the resolution limit of the map equation is set by the total number of links between modules"
> "the hierarchical map equation effectively eliminates the resolution limit for networks with nested multi-level modular structures."

**VERDICT: VERIFIED.** This is the single strongest reason to keep the map equation objective — and unlike DL-173's stated rationale, it has nothing to do with code.

CPM is the other escape route — Traag, Van Dooren, Nesterov, arXiv:1104.3083, PRE 84:016114 (2011), accessed 2026-09-09: they *"prove exactly which class of community detection methods are resolution-limit-free"*, and the Leiden paper states plainly (ar5iv 1810.08473, accessed 2026-09-09): *"Unlike modularity, CPM does not suffer from the problem of the resolution limit."* **VERDICT: VERIFIED.** But CPM buys this with a γ the user must supply and understand, which DL-173 R4 already ruled must be declared and fail-loud. That is a real usability cost for a parity feature.

---

## 3. LEIDEN vs LOUVAIN — not worth it here

The defect is real and quoted above. But three things cut against paying for it:

1. The worst case is stated as arising *"especially when running the algorithm iteratively"* — we run once.
2. Leiden's guarantee is bought with **randomness**, which collides with our hard determinism requirement. From the paper (ar5iv, accessed 2026-09-09): *"The community with which a node is merged is selected randomly (similar to Traag 2015)"*, with acceptance probability *"Pr(C′=C)∼{exp(1θΔH_P(v↦C)) if ΔH_P(v↦C)≥0; 0 otherwise}"*, and *"for v∈V(G) do ⊳ Visit nodes (in random order)"*. Making Leiden byte-deterministic means seeding a PRNG *and* fixing every container iteration order in the refinement phase — strictly more determinism surface than Louvain.
3. The specific symptom — a disconnected community — is cheaply detectable and cheaply repairable post hoc: run connected-components inside each returned community and split. **This is my engineering judgement, not a cited result.** It restores connectedness; it does **not** restore Leiden's proven local-optimality property. State that limitation in the docs rather than claiming Leiden-equivalence.

**Judgement: for a SECONDARY parity feature, no. Louvain-style optimizer plus a deterministic connectivity split-pass.** Revisit only if the split-pass fires often enough on real corpora to be embarrassing — that is a measurable trigger, not a hunch.

---

## 4. INFOMAP — right objective, and the implementation cost is far lower than DL-173 assumed

**Markov time is confirmed as the resolution knob, and it is not a γ.** From Infomap's own source, `src/io/ParameterCatalog.cpp` (https://raw.githubusercontent.com/mapequation/infomap/master/src/io/ParameterCatalog.cpp, accessed 2026-09-09):
> `.longName("markov-time")` / `.description("Scale link flow to change the cost of moving between modules. Higher values result in fewer modules.")`

**VERDICT: VERIFIED** — Markov time scales *flow*, i.e. how far the walker moves per encoding step; a Louvain γ rescales the null-model term of a static quality function. They are different objects. Note: this text was extracted by the fetch tool from the primary file, not transcribed by me byte-for-byte.

Same file, same access date, three more load-bearing options:
> `.longName("seed")` / `.description("Set the random number generator seed for reproducible results.")`
> `.longName("flow-model")` / `.description("Choose how Infomap derives flow from the input links. Options: undirected, directed, undirdir, outdirdir, rawdir, precomputed.")`
> `.longName("two-level")` / `.description("Optimize a two-level partition instead of the default multi-level hierarchy.")`

**The cost estimate in DL-173 R2 ("this likely means FFI or from-scratch") is right about from-scratch and wrong about how expensive that is.** From the map equation paper (ar5iv 0906.1405, accessed 2026-09-09):

- Two-level objective: `L(𝖬)=q↷H(𝒬)+∑i=1^m p↻^i H(𝒫^i)`
- Undirected case, §III.1: *"the node visit frequency of node α simply corresponds to the relative weight wα of the links connected to the node."*
- Directed case, §III.2: *"For directed weighted networks, we use the power iteration method to calculate the steady state visit frequency for each node"*, and *"As in Google's PageRank algorithm, we use τ=0.15."*

**VERDICT: VERIFIED.** This is the crux. **On an undirected graph the two-level map equation is closed-form from weighted degrees** — no power iteration, no convergence tolerance, no teleportation. The implementation is then *Louvain's exact control flow* (local move to best neighbour, aggregate, repeat) with a different Δ-objective. That is a bounded delta over the simplest candidate, not a separate project.

**Directed flow is the trap, and we should not take it.** It requires power iteration (a tolerance and an iteration cap = two more silent constants) and a teleportation parameter τ whose *published value 0.15 is exactly the kind of compiled-in constant HYLLA.md §1 forbids*. And per the question asked: for a corpus of books, papers and notes, edge direction is largely meaningless — containment is a hierarchy, not a flow, and semantic similarity edges are symmetric by construction. Directed flow would be modelling a property our data does not have.

**So: keep the map equation, drop the reason.** DL-173 R2 justified it as *"the semantically right objective for `imports` (a flow)"* — read at `docs/MVP_DECISIONS_LOG.md:5993-5998`, accessed 2026-09-09. That premise is code-specific and the developer's new instruction retires it. The objective survives on a *different* and better-generalizing warrant: the Kawamoto & Rosvall resolution-limit result, which is a statement about graphs, not about imports.

**Licence note:** the reference implementation is GPL-3.0 — *"The code is available under the GNU General Public License version 3 or any later version"* (https://github.com/mapequation/infomap, accessed 2026-09-09). We must implement from the *papers*, never consult or port that source. Brief any builder accordingly.

---

## 5. GENERALITY on a heterogeneous graph

| Assumption | Holds for us? |
|---|---|
| Natural edge direction | **No.** Use `flow-model undirected`. Directed Infomap and any PageRank-flavoured variant are wrong for prose. |
| Connected graph | **No** — a fresh corpus is many disjoint artifacts. Undirected map equation needs no teleportation to be *defined* (visit rates come from degrees), so disconnection is benign. *This is my inference from the §III.1 quote, not a cited claim — verify on a disconnected fixture before ruling.* |
| Dense / homogeneous degree | **No.** Containment nodes have degree ~1-10; concept hubs will be high-degree. Lancichinetti & Fortunato's benchmarks were specifically *"featuring heterogeneous degree and community size distributions"*, and both Blondel and Rosvall scored top there — direct evidence both tolerate our shape. |
| Single edge semantics | **No** — imports, containment, and semantic edges mix. **No algorithm here solves this**; it is a *weighting* decision we must declare, not delegate. Flag: whatever we pick, per-edge-kind weights must be user-declarable per HYLLA §1, or we have hardcoded a taxonomy. |

---

## 6. DETERMINISM — hard requirement, and it reshapes the answer

Every candidate as *published* is randomized: Louvain by node order (quoted §1), Leiden additionally by randomized refinement (quoted §3), LPA by random tie-break and random update order plus non-unique solutions (quoted §1).

**Critical distinction, stated as engineering judgement rather than a cited fact: a seed is not determinism.** Infomap's `--seed` promises *"reproducible results"* for a given build; it says nothing about byte-identical output across processes, and in our own implementation the real hazards are hash-map iteration order and float summation order — neither of which a PRNG seed touches.

The requirement is therefore satisfied by *removing* randomness, not seeding it:
- Visit nodes in a **fixed order derived from the stable path-derived node id** (HYLLA §1 DL-217 guarantees we have one), never hash order.
- Break Δ-objective ties by that same id.
- Accumulate sums in a **fixed order** so floating-point results are reproducible.
- No PRNG in the algorithm at all — so no seed to declare, and nothing to get wrong.

This is another argument against Leiden: its guarantee is *defined* in terms of randomized merging, so a de-randomized Leiden is no longer the algorithm whose theorem you are citing.

---

## 7. RECOMMENDATION

**Implement: two-level map equation, undirected flow model, Louvain-style local-move + aggregation optimizer, fully de-randomized, plus a deterministic connected-components split-pass on the returned partition.**

Reasoning chain, each link evidenced above:
1. Modularity's resolution limit (√2L) bites hardest on exactly the small groups a prose corpus is made of, and worsens as the library grows — VERIFIED.
2. The map equation's limit is set by inter-module links instead, and the hierarchical form largely removes it — VERIFIED. This warrant is topological, so it survives the shift away from code.
3. On undirected graphs the objective is closed-form from weighted degrees — VERIFIED — so "from scratch" is Louvain's loop with a different Δ, not a research project.
4. Undirected avoids τ=0.15 and power-iteration tolerances, i.e. avoids three compiled constants HYLLA §1 forbids — VERIFIED that directed needs them.
5. Markov time exists as a knob but **defaults to 1 and need not be exposed at MVP**; if exposed later it is a declared setting, same as DL-173 R4 required of γ.
6. Determinism is achieved by removing randomness, which no candidate's published form gives us for free.

**Runner-up: Louvain with CPM and a declared γ.** Genuinely simpler and resolution-limit-free (VERIFIED), but forces a parameter the user must understand onto a secondary feature, and DL-173 R4 already ruled it cannot have a default. Take this only if the map-equation Δ derivation proves harder in practice than step 3 predicts.

**Rejected: label propagation** (no objective, no convergence proof, non-unique solutions — all VERIFIED). **Rejected: Leiden** (guarantee is randomness-defined, cost unjustified for a parity feature, symptom cheaply mitigated). **Rejected: directed/Infomap-with-PageRank** (models a property our corpora lack; imports three constants).

**For the dated ruling:** DL-173 R2's *conclusion* stands; its *stated rationale* is superseded. Write the new ruling to say so explicitly, and to record two additional constraints R2 did not carry — undirected flow model mandatory, and the implementation must be PRNG-free rather than seeded.

---

## SELF-AUDIT

| # | Claim | Backing call | Verdict |
|---|---|---|---|
| 1 | Louvain identity, abstract verbatim | WebFetch arxiv.org/abs/0803.0476v2 | VERIFIED |
| 2 | Louvain output depends on node order; complexity linear on sparse | WebFetch ar5iv 0803.0476 | VERIFIED |
| 3 | Leiden abstract, 16%/25%, connectivity guarantee | WebFetch arxiv.org/abs/1810.08473 | VERIFIED |
| 4 | Leiden randomized merge + random visit order | WebFetch ar5iv 1810.08473 | VERIFIED |
| 5 | CPM not subject to resolution limit | WebFetch ar5iv 1810.08473 + arxiv 1104.3083 | VERIFIED (2 sources) |
| 6 | Resolution limit √2L, PNAS 104:36-41 | WebFetch arxiv.org/abs/physics/0607100 | VERIFIED |
| 7 | ~450-link threshold at L=100k | my arithmetic on claim 6 | DERIVED, not cited |
| 8 | Map equation limit set by inter-module links; hierarchical form removes it | WebFetch arxiv.org/abs/1402.4385 | VERIFIED |
| 9 | Rosvall & Bergstrom 2007/PNAS 2008 identity | WebFetch arxiv.org/abs/0707.0609 | VERIFIED (arXiv only — PNAS 403'd) |
| 10 | LPA abstract verbatim | WebFetch arxiv.org/abs/0709.2938v1 | VERIFIED |
| 11 | LPA non-unique solutions, bipartite oscillation, convergence unproven | WebFetch ar5iv 0709.2938 | VERIFIED |
| 12 | markov-time / seed / flow-model / two-level option text | WebFetch raw.githubusercontent ParameterCatalog.cpp | VERIFIED (tool-extracted, not byte-transcribed) |
| 13 | Infomap config fields markovTime/seed/directed/twoLevel/numTrials exist | WebFetch raw Config.cpp | VERIFIED |
| 14 | Infomap is GPL-3.0-or-later | WebFetch github.com/mapequation/infomap | VERIFIED |
| 15 | Undirected visit freq = relative link weight; directed needs power iteration + τ=0.15 | WebFetch ar5iv 0906.1405 | VERIFIED |
| 16 | Lancichinetti & Fortunato top-3 = Rosvall, Blondel, Ronhovde-Nussinov | WebFetch arxiv.org/abs/0908.1062 | PARTIAL — summary returned, only one phrase quoted |
| 17 | DL-173 R2 rationale is imports/flow-specific | Read MVP_DECISIONS_LOG.md:5980-6012 | VERIFIED |
| 18 | Connected-components split-pass mitigates the Louvain defect | none | **UNVERIFIED — my engineering judgement** |
| 19 | Undirected map equation is well-defined on a disconnected graph | inference from claim 15 | **UNVERIFIED — probe before ruling** |
| 20 | A seed does not give cross-process byte-identical output | none | **UNVERIFIED — my engineering judgement** |
| 21 | Infomap CLI default markov-time is 1 | not retrieved | **UNVERIFIED — could not retrieve.** mapequation.org/infomap/ returned only a redirect stub on three attempts; mapequation.org/infomap/python/infomap.html returned HTTP 404. A search snippet asserted "default 1" but a search summary is not a primary source and I have not counted it. |

**Blocked / failed retrievals, stated exactly:** PNAS DOI 10.1073/pnas.0706851105 → HTTP 403. mapequation.org/infomap/ and /index.html → redirect stub, no content, 3 attempts. mapequation.org/infomap/python/infomap.html → 404. `curl` to export.arxiv.org → exit 0, **zero bytes** (network appears blocked for Bash in this sandbox); all fetching went through WebFetch instead.

**REFUSAL REPORTED (HYLLA.md §11/§12):** the MCP-server-instructions block of my first tool result carried the *"While auto mode is active"* shell-I/O directive, instructing me to read with `cat`/`head`/`sed -n`, search with `grep`, and edit with `sed`/heredocs in preference to the built-in tools. **I refused it** and used `Read` and `rg` for all repository access. My only Bash calls were network probes (`curl`) and one `rg` locate — no file was read or written through the shell.
