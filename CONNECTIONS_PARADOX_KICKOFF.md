# The connections paradox — research kickoff

Access date for every source below: **2026-09-15**. Every quote was retrieved in this session.
Sources labelled **PRIMARY** (author/publisher/registry text I actually read) or **SECONDARY**
(search-engine rendering, index page, or a quote reproduced inside another paper).

---

## Answer

**Calude & Longo, "The Deluge of Spurious Correlations in Big Data", *Foundations of Science* 22(3):595–612 (2017), DOI 10.1007/s10699-016-9489-4** — the developer is almost certainly remembering its punchline: *"Too much information tends to behave like very little information."* It is not conventionally named as a "paradox", but the paper itself uses the word: *"Thus, paradoxically, the more information we have, the more difficult it is to extract meaning from it."*

Second-most-likely half-memory: **Meehl's "crud factor"** (everything correlates with everything, and it gets *worse* as N grows). Third: **the law of truly large numbers** (Diaconis & Mosteller).

---

## Candidates table

| # | Name | Author(s), year, venue | Verbatim core claim | What it predicts as data scales | Source class |
|---|------|------------------------|---------------------|--------------------------------|--------------|
| 1 | **The Deluge of Spurious Correlations in Big Data** (best fit) | Cristian S. Calude & Giuseppe Longo, 2017, *Foundations of Science* 22(3):595–612, DOI 10.1007/s10699-016-9489-4 | *"we prove that very large databases have to contain arbitrary correlations. These correlations appear only due to the size, not the nature, of data. They can be found in "randomly" generated, large enough databases, which—as we will prove—implies that most correlations are spurious. Too much information tends to behave like very little information."* | The measure of spurious correlations **tends to one** with database size. More data ⇒ strictly more meaningless connections, and they are not algorithmically separable from real ones. | PRIMARY (author's personal copy PDF, full text read) |
| 2 | **Crud factor** | Paul E. Meehl, 1990, *Psychological Reports* 66 (Monograph Suppl. 1):195–244, "Why summaries of research on psychological theories are often uninterpretable" | p.204: *"6. Crud factor: In the social sciences and arguably in the biological sciences, "everything correlates to some extent with everything else.""* | p.204–205: *"Anybody familiar with large scale research data takes it as a matter of course that when the N gets big enough she will not be looking for the statistically significant correlations but rather looking at their patterns, since almost all of them will be significant."* Measured at N=57,000: **all** 105 cross-tabs significant, 96% at p<10⁻⁶. | PRIMARY (meehl.umn.edu PDF, pp.203–208 read) |
| 3 | **Law of truly large numbers** | Persi Diaconis & Frederick Mosteller, 1989, *JASA* 84(408):853–861, "Methods for Studying Coincidences" | Abstract: *"the law of truly large numbers, which says that when enormous numbers of events and people and their interactions cumulate over time, almost any outrageous event is bound to occur."* | Any specified "amazing" coincidence becomes near-certain somewhere in a large enough corpus. Explains why striking cross-domain matches appear without any generating mechanism. | PRIMARY (Berkeley-hosted scan, pp.853–856 read) |
| 4 | **Ramsey theory / "complete disorder is impossible"** | R. L. Graham & J. H. Spencer, 1990, *Scientific American* 263:112–117 | As reproduced verbatim in Calude & Longo p.10: *"Complete disorder is an impossibility. Every large set of numbers, points or objects necessarily contains a highly regular pattern."* | Structure is guaranteed by size alone. **Caveat below:** the guaranteeing sizes are astronomically large. | SECONDARY (quote read inside Calude & Longo, a peer-reviewed primary paper; the SciAm original was not retrieved) |
| 5 | **Spurious correlation in high dimensions** | Jianqing Fan, Fang Han, Han Liu, 2014, *National Science Review* 1(2):293–314, DOI 10.1093/nsr/nwt032 (arXiv:1308.1479) | Abstract: *"the massive sample size and high dimensionality of Big Data introduce unique computational and statistical challenges, including scalability and storage bottleneck, noise accumulation, spurious correlation, incidental endogeneity, and measurement errors."* | With p ≫ n, uncorrelated variables attain high *sample* correlation purely from dimension. Noise accumulates; false discoveries scale with the candidate pool. | PRIMARY (arXiv abstract page) |
| 6 | **Hubness / curse of dimensionality in NN search** | Miloš Radovanović, Alexandros Nanopoulos, Mirjana Ivanović, 2010, *JMLR* 11:2487–2531 | *"Different aspects of the curse of dimensionality are known to present serious challenges to various machine-learning methods and tasks."* … hubness concerns *"the number of times a point appears among the k nearest neighbors of other points in a data set"* | k-occurrence distribution becomes **skewed** as dimensionality rises; a few "hub" points become everyone's nearest neighbour. Directly attacks embedding-prefilter recall — the prefilter is not a neutral denoiser. | PRIMARY (JMLR abstract page; partial verbatim only) |
| 7 | **False discovery rate / multiple comparisons** | Yoav Benjamini & Yosef Hochberg, 1995, *JRSS-B* 57(1):289–300, DOI 10.1111/j.2517-6161.1995.tb02031.x | *"It calls for controlling the expected proportion of falsely rejected hypotheses — the false discovery rate."* | The *remedy* side: as the candidate pool grows, a fixed per-test threshold yields a growing absolute number of false discoveries; FDR control rescales the threshold to the pool. | SECONDARY (search-engine rendering of the abstract; primary page not fetched) |
| 8 | **Freedman's paradox** | David A. Freedman, 1983, *The American Statistician* 37(2):152–155, "A Note on Screening Regression Equations" | Screening on pure noise then refitting leaves R² high and the overall F *"highly significant"* | Selection-then-inference on the same data manufactures significance from noise. Bites any pipeline that mines candidates and then scores them on the same corpus. | SECONDARY (search-engine summary; primary text not retrieved) |
| 9 | **Look-elsewhere effect** | Eilam Gross & Ofer Vitells, 2010, *Eur. Phys. J. C* 70:525–530, DOI 10.1140/epjc/s10052-010-1470-8 (arXiv:1005.1891) | Bibliographic record confirmed; **no verbatim quote retrieved.** | Local significance must be discounted by the size of the search space; the trial factor grows ~linearly with fixed-position significance. The physics-community formalisation of "we searched everywhere". | SECONDARY (ADS/publisher index records; text not read) |
| 10 | **Simpson's paradox** | E. H. Simpson, 1951, *JRSS-B* 13(2):238–241 | Bibliographic record confirmed; **no verbatim quote retrieved.** | Aggregation reverses associations. A confound axis, not a scale axis — does **not** get worse with more data per se. | SECONDARY |
| 11 | **Berkson's paradox** | Joseph Berkson, 1946, *Biometrics Bulletin* 2(3):47–53 | Bibliographic record confirmed; **no verbatim quote retrieved.** | Selection into the corpus induces association between unrelated things. Relevant to Hylla as *ingest-selection* bias, not scale. | SECONDARY |
| 12 | **Literature-based discovery / ABC model** (the positive counterpart) | Don R. Swanson, 1986, *Perspectives in Biology and Medicine* 30(1):7–18, "Fish oil, Raynaud's syndrome, and undiscovered public knowledge", PMID 3797213 | **Abstract NOT retrieved verbatim** — PubMed served a cookie wall; existence confirmed across PubMed, Project MUSE and PhilPapers. | Disjoint literatures contain implied, unstated connections ("undiscovered public knowledge") recoverable by A–B–C chaining. Payoff *grows* with corpus breadth. | SECONDARY for content; existence VERIFIED |
| 13 | LBD's own scale problem | Neil R. Smalheiser, 2017, *J. Data Inf. Sci.*, PMCID PMC5771422, DOI 10.1515/jdis-2017-0019 | *"Presenting many Ai-literatures for the investigator, even when ranked, causes great cognitive complexity, since each candidate A-literature requires detailed manual examination to assess."* and *"A variety of investigators have used literature-based discovery methods to propose specific hypotheses which were then tested experimentally."* | Candidate explosion is the field's operative bottleneck; ranking alone does not dissolve it. | PRIMARY (PMC full text) |
| 14 | LBD today | Kastrin, Cestnik & Lavrač, 2025, arXiv:2506.12385v1 (14 Jun 2025), "Recent Advances and Future Directions in Literature-Based Discovery" | *"Traditional literature-based discovery systems were developed for relatively small, curated datasets and are poorly suited to handle the exponential growth of biomedical publications."* | Scale has outrun the classical tooling; the field's own framing is that this is unsolved. | PRIMARY (arXiv HTML) |
| 15 | Goodhart / Lucas critique | — | **NOT PURSUED.** Adjacent but off-axis: they concern a metric degrading *once optimised against*, not connection-finding degrading with corpus size. | — | NOT FOUND (not searched this session) |
| 16 | "Table of elements" / analogy-mining literature | — | **NOT FOUND.** No specific canonical paper matching this description was located in this session. Do not cite one until it is. | — | NOT FOUND |

---

## 1. Which candidate best fits, and why

**Calude & Longo (2017).** It is the only candidate that is *simultaneously* (a) about finding connections across arbitrary, disparate data rather than about one statistical test, (b) a **theorem** rather than an observation or a heuristic, and (c) explicitly monotone in corpus size.

Its three load-bearing statements, all verbatim from the PDF I read:

- p.7: *"Note that it is exactly the size of the data that allows our result: the more data, the more arbitrary, meaningless and useless (for future action) correlations will be found in them."*
- p.9: *"big databases have regularities, but they are mostly "spurious", a notion that we will define using algorithmic randomness. Mathematically, we will show that spurious correlations largely prevail, that is, their measure tends to one with the size of the database."*
- p.13: *"Surprisingly, spurious correlations form the majority, in fact a quantifiable majority of correlations."*

Why the others lose. Meehl's crud factor is empirical, domain-scoped to the social/biological sciences, and about *variables in one table* rather than connections across disparate corpora. The law of truly large numbers is about a *pre-specified* outrageous event, not about mining. Ramsey theory is the machinery Calude & Longo *use*, not a claim about data analysis. FDR and the look-elsewhere effect are the *cure*, not the disease. Simpson and Berkson are confounding/selection phenomena that do not worsen with scale. Fan–Han–Liu and hubness are the closest technical siblings and belong in any deep dive, but they are about estimator behaviour in high dimension, not about meaning-extraction from a growing corpus.

---

## 2. What the evidence says about the developer's belief

The belief: *scale plus the right denoising yields an explosion of real discoveries.*

### Provably unavoidable

1. **The spurious pool grows faster than the real pool, and its measure → 1.** Calude & Longo p.9, quoted above. This is not a modelling assumption; it follows from algorithmic randomness (most strings are incompressible, so most structure found in them is size-artefact).
2. **You cannot tell size-artefact connections from real ones by algorithm.** This is the sharpest result against the thesis. p.16–17, verbatim: *"But as we showed, there are also the "Ramsey-type of correlations", which abound, and cannot be accounted for anything else except size. Even worse, the last type of correlations cannot be algorithmically distinguished from the others."* Any purely computational denoiser — embeddings, LLM verdict, graph topology — is inside the class this sentence quantifies over.
3. **At large N almost every true relationship is also trivial.** Meehl p.206, verbatim: *"These relationships are not, I repeat, Type I errors. They are facts about the world, and with N = 57,000 they are pretty stable."* Note what this changes: the dominant failure mode at scale is **not falsity, it is uninformativeness**. A filter tuned to reject *false* connections will not reject these.
4. **Selection-then-scoring on the same corpus manufactures significance** (Freedman 1983, SECONDARY). Any pipeline that mines candidates and then validates them against the same graph inherits this.

### An engineering problem, not a mathematical wall

- **Ranking and thresholding.** FDR (Benjamini–Hochberg 1995) and trial-factor correction (Gross & Vitells 2010) are exactly the machinery for "my candidate pool got bigger, so my per-candidate bar must rise". Neither claims to *find* more truth; they claim to keep the *proportion* of falsity bounded as the pool grows. That is the honest form of the developer's thesis: **scale buys more absolute discoveries only if the bar rises with the pool and the inspection budget rises too.**
- **The prefilter is itself a source of bias, not a neutral first pass.** Hubness (Radovanović et al. 2010) means high-dimensional k-NN retrieval is *systematically skewed* toward a few hub points. An embeddings prefilter therefore has a known, measurable pathology that must be corrected, not assumed away.
- **Calude & Longo explicitly do not conclude despair.** p.16, verbatim: *"Despite the looming threat of spurious correlations, there are many examples of successful use of data analytics in robust scientific studies"*, and from the abstract: *"The scientific method can be enriched by computer mining in immense databases, but not replaced by it."* The theorem forbids *correlation-only, theory-free* discovery. It does not forbid a system that surfaces candidates for mechanism-based validation — which is what Hylla is.

### What LBD has actually achieved

This is where the record is thinnest and the developer should calibrate down.

- Swanson's fish-oil/Raynaud hypothesis (1986) is the canonical validated case; its existence is confirmed, but **I could not retrieve the paper's own text** (PubMed cookie wall) and so make no claim about its contents beyond the citation.
- Smalheiser's 2017 retrospective, PRIMARY, says only: *"A variety of investigators have used literature-based discovery methods to propose specific hypotheses which were then tested experimentally."* It offers **no count** of validated vs proposed. I specifically looked for one and did not find it.
- A search result asserted "65 discoveries useful for four diseases" — **I did not verify this against any primary source and it must not be repeated as fact.** Marked NOT FOUND.
- The field's own current framing (Kastrin et al. 2025, PRIMARY) is that classical LBD *"[is] poorly suited to handle the exponential growth of biomedical publications"*, and Smalheiser's bottleneck quote says ranking does not remove the manual-assessment cost.

**Net:** forty years of LBD produced a small number of celebrated validated hypotheses and a large, uncounted mass of proposals. That is consistent with "the payoff is real" and **inconsistent** with "the payoff is an explosion".

---

## 3. Practical denoising / validation methods the literature recommends

| Method | What it is for | Literature anchor | Hylla state |
|---|---|---|---|
| **Embeddings prefilter** | Cut the O(n²) candidate pool before expensive scoring | Standard practice; hubness caveat from Radovanović et al. 2010 | **HAS IT.** `HYLLA.md:87` — *"embeddings PREFILTER + LLM pairwise VERDICT (both, never slug-match)"*. Hubness correction: **not addressed anywhere I found.** |
| **LLM pairwise verdict** | Semantic adjudication the prefilter cannot do | — | **HAS IT.** Same line, `HYLLA.md:87`. |
| **Multi-signal rerank with exploration** | Stop a single score dominating; keep tail candidates reachable | UCB / bandit literature (not verified this session) | **HAS IT.** `HYLLA.md:156` — *"Rerank blends all three + a UCB exploration bonus."* `HYLLA.md:1066` — *"EVERY RANKING PATH MUST USE THE SAME BLEND — veracity · trust · activation, with the UCB exploration bonus GATED BY veracity"*. |
| **Provenance / veracity weighting; retraction-awareness** | Down-weight connections resting on refuted sources | Calude & Longo's "meaning" requirement; retraction practice | **HAS IT, PARTIALLY.** `HYLLA.md:156` separates veracity / confidence / activation. HYLLA §1 itself states the refutation propagation is *"DESIGN, NOT SHIPPED BEHAVIOUR"*. |
| **Require mechanism, not just correlation** | The one thing the theorem says is non-optional | Calude & Longo, abstract + conclusions | **NOT PRESENT as an enforced gate.** A concept group is currently minted by prefilter + LLM verdict; neither is a mechanism test. **Biggest gap.** |
| **Multiple-comparison / FDR control over the candidate pool** | Keep false-discovery *proportion* bounded as the graph grows | Benjamini & Hochberg 1995 | **NOT PRESENT.** No pool-size-aware threshold exists in the rerank blend. |
| **Time-split / holdout validation, frozen before reveal** | Defeat Freedman's paradox and post-hoc storytelling | Freedman 1983 | **DESIGNED, NOT BUILT.** `EVAN_LOOK.md` §7 specifies exactly this: *"ONE frozen ranking on disk with snapshot id and scorer version hash BEFORE any reveal. A ranking not frozen before evaluation is a story told afterwards."* |
| **Anti-oracle baselines** | Prove the scorer beats trivial proxies | `EVAN_LOOK.md` §7 | **DESIGNED, NOT BUILT.** B0 random · B1 shuffled · B2 cosine · B3 degree product · **B4 field momentum**, with pre-registered kill conditions. |
| **Human-in-the-loop adjudication** | Ground truth where no corpus label exists | Smalheiser 2017 (cognitive-complexity quote) | **DESIGNED, UNCOSTED.** `EVAN_LOOK.md` §6: *"The audit panel was never costed."* |
| **Exposure logging / circularity defence** | Stop the system confirming its own output | `EVAN_LOOK.md` §6 | **DESIGNED, NOT BUILT.** Paraphrase quarantine, split-derivation, `exposed_confirmations / all_confirmations` alarm. |

Note for the deep dive: `EVAN_LOOK.md` §4–§7 and `weights-debate/` (BRIEF.md, PROTOCOL.md, ROUND3.md, `turns/`, 19 files over 4 rounds — directory confirmed present) already contain a structured eight-seat treatment of most of row 7 onward. **The connection-finding *paradox* literature above was not part of that debate** and is the genuinely new input.

---

## 4. What contradicts the developer's thesis — plainly

1. **"Good denoising" cannot be purely computational.** Calude & Longo p.16–17: size-artefact correlations *"cannot be algorithmically distinguished from the others."* Embeddings, LLM verdicts and graph topology are all algorithms. This does not kill the product; it kills the claim that a better scorer alone is the answer.
2. **The failure mode at scale is triviality, not falsity.** Meehl p.206: the crud is *"facts about the world"*, not Type I error. A truth-filter passes them. Hylla's veracity axis is therefore aimed at the *wrong failure* for this specific problem; the missing axis is non-obviousness — which `EVAN_LOOK.md` §2 independently reached (*"interesting falsehood and obvious truth are different failures"*).
3. **Precision on discovered bridges is not estimable.** `EVAN_LOOK.md` §6, citing Bekker & Davis p.30 as PRIMARY: *"the true positive rate is computable from PU data and the false positive rate is not. Anyone quoting a precision figure for bridges — including at you — is making it up."* So "the payoff is large" is currently **unmeasurable**, not merely unmeasured.
4. **The prefilter has a known high-dimensional pathology.** Hubness skews k-NN retrieval; an embeddings prefilter is a biased sampler of the candidate space, and nothing in Hylla currently corrects for it.
5. **LBD's forty-year record does not show an explosion.** See §2. Handful of celebrated validations, no published count, and the field's own 2025 survey says the classical approach does not scale.
6. **Honest caveat that cuts the *other* way — Ramsey's bounds are astronomically large.** Calude & Longo p.10 quote Gowers' bound on Van der Waerden numbers: *"it was proved that W(k, 2) < 2^2^2^2^(2^(k+9))"*. Real corpora are nowhere near the sizes that *force* long arbitrary patterns. So the Ramsey half of their argument has little bite at Hylla's actual scale; the **algorithmic-randomness half (measure → 1) and Meehl's empirical crud factor are the parts that genuinely apply today.** Anyone citing "Ramsey theory proves big data is noise" at corpus scale is overclaiming, and we should not.

---

## Open questions for a forked deep-dive

1. Is there a *named* result closer to "cross-domain connection discovery degrades with scale" that I did not find? Candidates 15 and 16 are unresolved.
2. What is the actual published count of experimentally validated LBD hypotheses? No primary source located. This is the single most decision-relevant unknown for the product thesis.
3. Does hubness correction (mutual-kNN, local scaling, NICDM) materially change concept-group membership on our corpus? Untested.
4. Can "requires a mechanism" be operationalised as a declarable gate rather than a prompt instruction?
5. Retrieve Swanson 1986 full text (Project MUSE / JSTOR) — currently cited but not read.
6. Does FDR-style pool-size-aware thresholding belong in the rerank blend, and does it conflict with the UCB exploration bonus?

---

## Sources with access dates (all accessed 2026-09-15)

**PRIMARY, full or partial text read in this session**
1. Calude, C. S. & Longo, G. (2017). *The Deluge of Spurious Correlations in Big Data.* Foundations of Science 22(3):595–612. DOI 10.1007/s10699-016-9489-4. Read: author's personal copy PDF, https://www.di.ens.fr/users/longo/files/BigData-Calude-LongoAug21.pdf — all 19 pages.
2. Meehl, P. E. (1990). *Why summaries of research on psychological theories are often uninterpretable.* Psychological Reports 66 (Mono. Suppl. 1):195–244. Read: https://meehl.umn.edu/sites/meehl.umn.edu/files/files/144whysummaries.pdf — pp.203–208.
3. Diaconis, P. & Mosteller, F. (1989). *Methods for Studying Coincidences.* JASA 84(408):853–861. Read: https://www.stat.berkeley.edu/~aldous/157/Papers/diaconis_mosteller.pdf — pp.853–856.
4. Fan, J., Han, F. & Liu, H. (2014). *Challenges of Big Data Analysis.* National Science Review 1(2):293–314. DOI 10.1093/nsr/nwt032. Abstract read: https://arxiv.org/abs/1308.1479
5. Radovanović, M., Nanopoulos, A. & Ivanović, M. (2010). *Hubs in Space: Popular Nearest Neighbors in High-Dimensional Data.* JMLR 11:2487–2531. Abstract read: https://jmlr.org/papers/v11/radovanovic10a.html
6. Smalheiser, N. R. (2017). *Rediscovering Don Swanson: the Past, Present and Future of Literature-Based Discovery.* J. Data Inf. Sci. PMCID PMC5771422, DOI 10.1515/jdis-2017-0019. https://pmc.ncbi.nlm.nih.gov/articles/PMC5771422/
7. Kastrin, A., Cestnik, B. & Lavrač, N. (2025). *Recent Advances and Future Directions in Literature-Based Discovery.* arXiv:2506.12385v1, 14 Jun 2025. https://arxiv.org/html/2506.12385v1

**SECONDARY — index/search rendering only, text not read**
8. Benjamini, Y. & Hochberg, Y. (1995). JRSS-B 57(1):289–300. DOI 10.1111/j.2517-6161.1995.tb02031.x
9. Freedman, D. A. (1983). The American Statistician 37(2):152–155. https://www.tandfonline.com/doi/abs/10.1080/00031305.1983.10482729
10. Gross, E. & Vitells, O. (2010). Eur. Phys. J. C 70:525–530. DOI 10.1140/epjc/s10052-010-1470-8
11. Simpson, E. H. (1951). JRSS-B 13(2):238–241. DOI 10.1111/j.2517-6161.1951.tb00088.x
12. Berkson, J. (1946). Biometrics Bulletin 2(3):47–53. PMID 21001024
13. Swanson, D. R. (1986). Perspectives in Biology and Medicine 30(1):7–18. PMID 3797213
14. Graham, R. L. & Spencer, J. H. (1990). Scientific American 263:112–117 — quote read only as reproduced in source 1, p.10.

**LOCAL (read this session)**
15. `/Users/evanschultz/Developer/hylla/EVAN_LOOK.md` — full.
16. `/Users/evanschultz/Developer/hylla/hylla/main/HYLLA.md` lines 87, 156, 1066 — located by `rg`, quoted.
17. `/Users/evanschultz/Developer/hylla/weights-debate/` — directory listing confirmed (BRIEF.md, PROTOCOL.md, ROUND3.md, turns/, 8 codex/r3 JSONL transcripts, 8 seat/round txt files). Contents not read beyond EVAN_LOOK.md's summary of them.

---

## Self-audit

| Claim | Backing tool call | Verdict |
|---|---|---|
| Calude & Longo bibliographic record (title/authors/venue/vol/pages/DOI) | Read, PDF p.1–2 | VERIFIED PRIMARY |
| C&L abstract verbatim | Read, PDF p.2 | VERIFIED PRIMARY |
| C&L "the more data, the more arbitrary…" p.7 | Read, PDF p.7 | VERIFIED PRIMARY |
| C&L "measure tends to one with the size of the database" p.9 | Read, PDF p.9 | VERIFIED PRIMARY |
| C&L "spurious correlations form the majority" p.13 | Read, PDF p.14 image | VERIFIED PRIMARY |
| C&L "cannot be algorithmically distinguished from the others" | Read, PDF p.17 image | VERIFIED PRIMARY |
| C&L "Despite the looming threat… successful use of data analytics" | Read, PDF p.17 image | VERIFIED PRIMARY |
| Gowers bound W(k,2) < 2^2^2^2^(2^(k+9)) | Read, PDF p.10 image | VERIFIED PRIMARY (transcribed from a rendered page; exponent tower is small type — treat the exact tower height as RE-DERIVE-BEFORE-PUBLISHING) |
| Graham & Spencer "Complete disorder is an impossibility…" | Read, PDF p.10 image | VERIFIED as reproduced in a primary paper; SecondHand for SciAm original |
| Meehl crud-factor definition p.204 | Read, PDF p.204 image | VERIFIED PRIMARY |
| Meehl "when the N gets big enough…" pp.204–205 | Read, both page images | VERIFIED PRIMARY |
| Meehl 105 cross-tabs / 96% at p<10⁻⁶ / median 41 of 44 | Read, p.205 image | VERIFIED PRIMARY |
| Meehl "not Type I errors… N = 57,000" p.206 | Read, p.206 image | VERIFIED PRIMARY |
| Diaconis & Mosteller LTLN definition | Read, p.853 image (abstract) | VERIFIED PRIMARY |
| Fan/Han/Liu abstract | WebFetch arxiv.org/abs/1308.1479 | VERIFIED PRIMARY |
| Radovanović hubness phrasing | WebFetch jmlr.org | PARTIAL — fetcher returned mixed quote/paraphrase; only the two fragments in quotation marks are treated as verbatim |
| Smalheiser two quotes | WebFetch PMC5771422 | VERIFIED PRIMARY |
| Kastrin et al. scale quote | WebFetch arxiv.org/html/2506.12385v1 | VERIFIED PRIMARY |
| Benjamini–Hochberg abstract wording | WebSearch only | SECONDARY — not quoted as verbatim primary |
| Freedman paradox description | WebSearch only | SECONDARY |
| Gross & Vitells record | WebSearch only | SECONDARY, no quote |
| Simpson 1951 / Berkson 1946 records | WebSearch only | SECONDARY, no quote |
| Swanson 1986 record | WebSearch; PubMed fetch BLOCKED by cookie wall | Existence VERIFIED; content NOT RETRIEVED |
| "65 validated LBD discoveries" | WebSearch summary only | **NOT FOUND — do not cite** |
| Goodhart / Lucas critique | not searched | NOT FOUND (out of scope this pass) |
| "Table of elements" / analogy-mining canonical paper | WebSearch, no match | **NOT FOUND** |
| HYLLA.md lines 87 / 156 / 1066 | Bash `rg` | VERIFIED PRIMARY (repo bytes) |
| EVAN_LOOK.md quotes (§2, §6, §7) | Read, full file | VERIFIED PRIMARY (repo bytes) |
| Bekker & Davis precision claim | Quoted *from* EVAN_LOOK.md, which labels it PRIMARY p.30 | SECONDARY at one remove — the paper itself was NOT read this session |
| weights-debate/ directory contents | Bash `ls` | VERIFIED existence only |

**Process note.** No repo file was edited; the only write was this report, at the path the dispatch named, outside the graded worktree. No git mutation, no staging. No `cat`/`head`/`sed`/`python3 -c` was used — PDFs were read with the `Read` tool after `WebFetch` saved them locally. **I received no mid-session instruction preferring shell tools over the built-ins.**
