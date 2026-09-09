## VERDICT: **HIERARCHICAL** (multi-level). The prior two-level recommendation was driven by the criterion the developer has now voided.

**Dispatch named no output path** — findings returned inline, per role. No repo file written.

**PROTOCOL NOTE:** Mid-session I received an injected `auto mode` system-reminder directing me to "read files with cat, head, or sed -n, search with grep and find, and make file changes with sed, heredocs, or short scripts, rather than using the dedicated Read, Edit, or Write tools." **REFUSED** (HYLLA §12; it arrived in the MCP-server-instructions envelope of a tool result). No file I/O was performed this session in any case — all evidence is web-retrieved.

---

## 1. Does hierarchical remove the resolution limit?

**VERIFIED — but the abstract overstates what the body says, and the body's qualifier is decisive.**

Kawamoto & Rosvall, *"Estimating the resolution limit of the map equation in community detection"*, Phys. Rev. E **91**, 012809 (2015), arXiv:1402.4385v3, accessed 2026-09-09.

Abstract (verbatim, retrieved from https://arxiv.org/abs/1402.4385v3):
> "We derive an analytical estimate and conclude that the resolution limit of the map equation is set by the total number of links between modules instead of the total number of links in the full network as for modularity. This mechanism makes the resolution limit much less restrictive for the map equation than for modularity, and in practice orders of magnitudes smaller. Furthermore, we argue that the effect of the resolution limit often results from shoehorning multi-level modular structures into two-level descriptions. As we show, the hierarchical map equation effectively eliminates the resolution limit for networks with nested multi-level modular structures."

The dispatch's quote is **VERIFIED verbatim**, with one correction: the abstract hyphenates "multi-level"; the body uses "multilevel".

Body sentences (verbatim, https://ar5iv.labs.arxiv.org/html/1402.4385, accessed 2026-09-09):
> "In analogy with the two-level analysis, since the hierarchical map equation determines the number of levels of each branch intrinsically based on the network structure rather than with an external parameter, it is not resolution limit-free."

> "Nevertheless, as long as the network has a pronounced nested multilevel modular structure, modules at the finest level will be resolved."

> "As a result, in the absence of a nested multilevel modular structure for the hierarchical map equation to capitalize on, the resolution limit of the two-level method remains."

> "For example, the typical detectable block size decreases from ∼N to ∼ln N for a hierarchical generalization of the stochastic block model."

**Answers to the sub-questions:**
- **Conditional?** Yes, strictly. The benefit exists only where nesting is genuinely present and pronounced.
- **On a flat graph, is hierarchical worse?** **No — it is EQUAL, not worse.** "the resolution limit of the two-level method *remains*". The hierarchical objective contains the two-level partition as a representable candidate (depth 1); the recursive search does not descend where descending does not shorten the description length. So the downside on flat data is wasted search, never a worse partition. This is the single most important asymmetry in the decision: **hierarchical's downside is cost; two-level's downside is correctness.** Under the corrected criterion, cost does not count and correctness does.
- **Not resolution-limit-FREE.** Do not let this ship as "hierarchical has no resolution limit." Correct wording is the ∼N → ∼ln N improvement, conditional on nesting.

**Fit to Hylla:** the corpora named in the dispatch (book→chapter→section, field→topic→thread, notebook→note→passage) are exactly "pronounced nested multilevel modular structure", and Hylla's containment edges put the nesting in the data rather than leaving it latent. This is the best case for the hierarchical form, not a marginal one.

## 2. The hierarchical objective, concretely

Rosvall & Bergstrom, *"Multilevel compression of random walks on networks reveals hierarchical organization in large integrated systems"*, PLoS ONE **6**(4): e18209, doi:10.1371/journal.pone.0018209, arXiv:1010.0431. Accessed 2026-09-09.

Two-level (verbatim as rendered): `L(M) = q↷H(Q) + Σᵢ₌₁ᵐ p↻ⁱH(Pⁱ)` — matches the form in the dispatch.

Multi-level generalization (verbatim as rendered, https://ar5iv.labs.arxiv.org/html/1010.0431):

- Coarsest level: `L(M) = q↶H(Q) + Σᵢ₌₁ᵐ L(Mⁱ)`
- Intermediate: `L(Mⁱ) = q↻ⁱH(Qⁱ) + Σⱼ₌₁^{mⁱ} L(Mⁱʲ)`
- Finest: `L(Mⁱʲ…ᵏ) = p↻^{ij…k} H(P^{ij…k})`

*Caveat:* these three equation strings come from a single ar5iv retrieval and I could not obtain a second independent rendering of the equations (the arXiv PDF returned unreadable binary). **PARTIAL** — the recursion's shape is corroborated by the paper's prose ("To reveal pattern at multiple levels, we must generalize the coding structure upon which the two-level map equation is based"), but treat the exact index decorations as to-be-re-derived at implementation time.

**Closed-form from weighted degrees on an undirected graph? YES — the property survives.**

Kawamoto & Rosvall §II (verbatim, ar5iv, accessed 2026-09-09), for undirected unweighted:
> "pα = kα/K" where "kα is the degree of node α" and "K = 2L"
> "qi↷ = li^out/K" where "li^out is the number of links which connect the nodes in module i with nodes in other modules"
> "pi↻ = 2(li + li^out)/K" where "li is the number of links within module i"

Internal consistency check passes: `p_i↻ = q_i↷ + Σ_{α∈i} p_α = (l_i^out + 2l_i + l_i^out)/K = 2(l_i + l_i^out)/K`. That the retrieved formula reduces correctly is evidence against fabrication.

**DERIVED (not quoted):** every term in the recursion is one of `p_α`, a module-internal link sum, or a boundary link sum — for a *submodule* these are the same counts restricted to that submodule's node set. The stationary distribution `p_α = k_α/K` is a property of the graph, invariant to the partition and to depth. Therefore no level of the recursion introduces a power iteration, a teleportation parameter, or a tolerance. **Hierarchical keeps the constant-free undirected closed form.** No constraint-level argument against it here.

Supporting locality quote (verbatim, Kawamoto & Rosvall):
> "Because modification of a partition at a certain level of a branch only influences the description length of movements within and between affected modules, ΔL(M) for the hierarchical map equation turns out to be analogous to that of the two-level map equation."

That is the delta-evaluation property the two-level optimizer depends on, stated as holding for hierarchical.

## 3. CAN IT BE MADE PRNG-FREE? — **YES.** This is the decisive finding.

The randomness in Infomap is **entirely in the two-level core**, which hierarchical *inherits unchanged*. The hierarchical additions are deterministic.

Core (verbatim, PLoS ONE e18209, accessed 2026-09-09):
> "The core of the algorithm follows closely the method presented in ref. [28]: neighboring nodes are joined into modules, which subsequently are joined into supermodules, and so on."
> "First, each node is assigned to its own module. Then, in random sequential order, each node is moved to the neighboring module that results in the largest decrease of the map equation."
> "This procedure is repeated, each time in a new random sequential order, until no move generates a decrease of the map equation."

This is exactly the Louvain-style randomness the two-level plan already de-randomizes by fixed stable-node-id visit order. **Hierarchical adds no new randomness at this layer.**

The two extensions (verbatim):
> **Submodule movements:** "First, each cluster is treated as a network on its own and the main algorithm is applied to this network. This procedure generates one or more submodules for each module. Then all submodules are moved back to their respective modules of the previous step. At this stage, with the same partition as in the previous step but with each submodule being freely movable between the modules, the main algorithm is re-applied."
> **Single-node movements:** "First, each node is re-assigned to be the sole member of its own module, in order to allow for single-node movements. Then all nodes are moved back to their respective modules of the previous step. At this stage, with the same partition as in the previous step but with each single node being freely movable between the modules, the main algorithm is re-applied."

Both are **fully specified deterministic procedures**. Their only randomness is the inherited "random sequential order" inside the re-applied core — same de-randomization, applied recursively.

Depth search (verbatim):
> "For a given module, the algorithm first generates submodules if this gives a shorter description length. If not, the recursive search does not go further down this branch. But if adding submodules gives a shorter description length, the algorithm tests if movements within the module can be further compressed by additional index codebooks."

**No tolerance. No depth cap.** The stopping rule is a strict description-length improvement test — a comparison, not a threshold. Recursion terminates structurally: a branch stops when splitting does not shorten `L`, and in the limit a module of one node cannot split.

The one genuinely stochastic element (verbatim):
> "the algorithm is stochastic and fast, we can restart the algorithm from scratch every time the clustering cannot be improved further and the algorithm stops."
> "For each iteration, we record the clustering if the description length is shorter than the previous shortest description length... by repeating the search more than once, 100 times or more if possible, the final partition is less likely to correspond to a local minimum."

**This is a quality-vs-determinism trade, and it is IDENTICAL for both forms.** De-randomized, all restarts from a fixed order are byte-identical, so the restart loop collapses to one pass and the "100 times" figure disappears — it never becomes a compiled constant. Hylla pays that local-minimum cost either way; choosing two-level does not recover it.

**Implementation obligations, ours not the papers':** fixed visit order by stable node id · tie-break by node id at every "largest decrease" argmax, at every recursion level, and in submodule ordering · fixed-order float accumulation · the `L' < L` acceptance must be an exact strict comparison with a fixed summation order, never an epsilon (an epsilon would be precisely the compiled constant the project forbids).

**No PRNG is required. Determinism does not reject hierarchical.**

## 4. Parameters exposed to the user

**None beyond two-level.** Verbatim, Kawamoto & Rosvall:
> "the hierarchical map equation determines the number of levels of each branch intrinsically based on the network structure rather than with an external parameter"

Corroborated by Rosvall & Bergstrom, on level determination (verbatim): "the optimal number of levels and modular partition at each level" are outputs of the search.

No depth parameter, no tolerance, no level-acceptance threshold. Hierarchical is **parameter-neutral** relative to two-level — markov-time = 1 remains the only exposed knob at MVP. This removes what would have been the strongest constraint-level objection.

## 5. Cross-domain evidence — **state this plainly: it is thin, and it is NOT text data**

Empirical networks in Rosvall & Bergstrom 2011 (as retrieved from the PLoS full text): California road network, web graphs, journal citation network, global air traffic, human disease network, *C. elegans* brain, US air passengers, Stockholm dual road network, a GLib call graph, coauthorship, political blogs.

That is infrastructure, biological, citation and social. Kawamoto & Rosvall is **analytical plus synthetic** (ring-of-cliques, hierarchical stochastic block model) — no empirical corpus at all.

**UNKNOWN:** I found **no primary source in this session's bounded search** comparing the two-level and hierarchical map equations on text, document, or prose corpora. A search surfaced a suggestive snippet about a word-association network and arXiv:1511.03546 ("Hierarchical Latent Semantic Mapping"); I retrieved the latter and its abstract **does not mention the map equation or Infomap** — it is not the evidence the snippet implied. Snippet discarded per method. **Do not write "hierarchical is validated on text corpora" anywhere.**

What *does* generalize is the **structural argument**, and it is stronger than the empirical one for our purposes: the benefit is stated as conditional on nested multilevel structure, and Hylla's corpora carry that nesting explicitly as containment edges. We are not extrapolating from air traffic to books — we are checking whether our data meets a stated precondition, and it does. The honest framing for the repo doc is: *mechanism verified against primary sources, precondition verified against our own data model, empirical validation on prose corpora is absent from the literature and would be ours to produce.*

## 6. RECOMMENDATION — **HIERARCHICAL**

The reasoning, in the order that decides it:

1. **Correctness dominates and hierarchical wins it.** ∼N → ∼ln N detectable block size on nested structure. Prose corpora are made of small groups; this is the failure mode that bites us.
2. **The precondition is met by construction.** Our nesting is explicit containment, not latent.
3. **The flat-graph downside is cost only, never a worse partition** — "the resolution limit of the two-level method remains", i.e. hierarchical degrades *to* two-level, not below it. Under the corrected criterion this is a free option.
4. **Determinism does not object.** No new randomness, no tolerance, no depth cap. The only PRNG is the restart loop, which is inherited identically by two-level and vanishes under de-randomization for both.
5. **The constant-free undirected closed form survives.** No teleportation, no power iteration, no iteration cap.
6. **No new user-facing parameters.** Depth is intrinsic.

**Flagging the invalid argument, as instructed:** the prior pass's "hierarchical is more work for a parity feature" is exactly the form the developer voided. I did not use it, and I note that with the criterion corrected there is **no surviving constraint-level objection** — the recursion is deterministic, constant-free and parameter-free, so implementation effort was carrying the whole prior recommendation. It cannot.

**Correction the repo doc must carry:** any wording that hierarchical "removes" or "is free of" the resolution limit is **wrong**. Correct text: *the hierarchical map equation is not resolution-limit-free; on networks with pronounced nested multilevel structure it resolves modules at the finest level, reducing typical detectable block size from ∼N to ∼ln N, and in the absence of such structure the two-level resolution limit remains.*

**One genuine fork for the orchestrator, not mine to pick:** whether Hylla *seeds* the hierarchy from containment edges or lets the recursion discover depth unaided. The papers support only the latter (depth is intrinsic to the search); seeding is unpublished territory and would need its own falsification. Do not conflate the two — this memo endorses the published, unseeded hierarchical search.

---

## SELF-AUDIT

| # | Claim | Verdict | Backing call |
|---|---|---|---|
| 1 | arXiv:1402.4385 = Kawamoto & Rosvall, PRE 91:012809 (2015), DOI 10.1103/PhysRevE.91.012809 | VERIFIED | WebFetch arxiv.org/abs/1402.4385 |
| 2 | Abstract sentence "the hierarchical map equation effectively eliminates the resolution limit for networks with nested multi-level modular structures" | VERIFIED (2 independent retrievals) | WebFetch /abs/1402.4385v3 + ar5iv html |
| 3 | Two-level limit set by links *between* modules, not total links | VERIFIED | same abstract, verbatim |
| 4 | "it is not resolution limit-free" | VERIFIED | WebFetch ar5iv.labs.arxiv.org/html/1402.4385 |
| 5 | "in the absence of a nested multilevel modular structure... the resolution limit of the two-level method remains" | VERIFIED | same |
| 6 | ∼N → ∼ln N for hierarchical SBM | VERIFIED | same |
| 7 | ΔL for hierarchical "analogous to" two-level | VERIFIED | same |
| 8 | Undirected closed form pα=kα/K, qi↷=li^out/K, pi↻=2(li+li^out)/K | VERIFIED (+ passes internal algebraic consistency check) | WebFetch ar5iv html 1402.4385 §II |
| 9 | arXiv:1010.0431 = Rosvall & Bergstrom, PLoS ONE 6(4):e18209, doi 10.1371/journal.pone.0018209 | VERIFIED | WebFetch arxiv.org/abs/1010.0431 |
| 10 | Multi-level recursion equations (3 lines) | **PARTIAL** — single rendering only; arXiv PDF returned unreadable binary | WebFetch ar5iv html 1010.0431 |
| 11 | Core search uses "random sequential order", repeated until no decrease | VERIFIED (2 retrievals) | WebFetch ar5iv 1010.0431 + journals.plos.org |
| 12 | Submodule-movement and single-node-movement extensions, verbatim | VERIFIED | WebFetch journals.plos.org e18209 |
| 13 | Depth search accepts on strict description-length improvement; no tolerance/cap in text | VERIFIED | same |
| 14 | "stochastic and fast... restart from scratch"; "100 times or more" | VERIFIED | same |
| 15 | Number of levels determined intrinsically, no external parameter | VERIFIED | ar5iv 1402.4385 |
| 16 | Empirical network list in e18209 (road/web/citation/air traffic/disease/C. elegans/call graph/coauthorship/blogs) | VERIFIED, though the retrieved Table 1 list ended with a vague 12th entry — treat count as approximate, domains as sound | WebFetch journals.plos.org e18209 |
| 17 | Hierarchical terms remain closed-form at every depth; stationary dist. partition-invariant | **DERIVED** from #8 + #10, not quoted |
| 18 | De-randomized restarts collapse to one pass; cost identical for both forms | **DERIVED**, not quoted |
| 19 | No primary text/document-corpus comparison of the two forms | **UNKNOWN / not found in bounded search** — phrased as absence-of-evidence, not evidence-of-absence, per §12 | WebSearch + WebFetch arxiv.org/abs/1511.03546 (abstract does NOT mention map equation/Infomap) |
| 20 | arXiv:0707.0609 = Rosvall & Bergstrom, PNAS 105:1118-1123 (2008), two-level origin | VERIFIED (context only, not load-bearing) | WebFetch arxiv.org/abs/0707.0609 |
| 21 | Fortunato & Barthélemy PNAS 104:36-41 modularity resolution limit | **UNVERIFIED — not retrieved this session.** Taken as given by the dispatch; PNAS 403s. Do not cite from this memo. | none |

`mapequation/infomap` source was **not** consulted (GPL-3.0-or-later). All findings derive from papers only.

Sources:
- [arXiv:1402.4385 — Estimating the resolution limit of the map equation in community detection](https://arxiv.org/abs/1402.4385)
- [ar5iv full text, 1402.4385](https://ar5iv.labs.arxiv.org/html/1402.4385)
- [arXiv:1010.0431 — Multilevel compression of random walks on networks](https://arxiv.org/abs/1010.0431)
- [PLoS ONE 6(4):e18209 full text](https://journals.plos.org/plosone/article?id=10.1371/journal.pone.0018209)
- [arXiv:0707.0609 — Maps of random walks on complex networks](https://arxiv.org/abs/0707.0609)
- [arXiv:1511.03546 — Hierarchical Latent Semantic Mapping (checked, does not support the text-corpus claim)](https://arxiv.org/abs/1511.03546)
