### DES-140 — Topological community detection

In MVP scope (DL-309). Objective = the hierarchical map equation over undirected flow, implemented in the crate `mapeq`; edge set = imports-weighted; Markov time is 1; a split-pass runs on the partition; the edge weights are declared.

Research-backed constraints a code reader cannot recover: modularity carries a **resolution limit** — it cannot resolve communities below a size that scales with total edge count, so a fixed γ is not a neutral default. Leiden exists specifically because Louvain can produce **internally badly connected** communities; choosing Louvain re-imports that defect. **No Rust crate implements SBM inference** — that absence is a hard input to the objective choice, not a packaging detail. Containment-only edges make the partition informationally near-tautological, so the edge-set choice is load-bearing. Cost/scale claims are extrapolated, not measured at Hylla scale; a real probe precedes any number in a doc (INV-007).

Open and deliberately not designed away: how communities interact with versioning (recompute per snapshot, cache, or model versions as first-class nodes), and cross-validating topological communities against semantic concept groups.

### DES-141 — Concept row fields
