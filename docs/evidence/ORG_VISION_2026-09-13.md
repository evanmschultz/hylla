# What Hylla Org is for

**Developer-stated, 2026-09-13. Roadmap, not MVP** — recorded so the MVP is built toward it rather
than away from it. The storage and weighting findings live in `ORG_SCALE_FINDINGS_2026-09-13.md`;
this file is the WHY those serve.

## The six goals

1. **GDD makes code solid.** Agents see the work through the graph and fix the slop — theirs, or a
   human's. Granular code blocks let graph navigation answer questions a file-level view cannot:
   *was this memory block ever freed on every path.*
2. **People find relationships they would not have found.** Concept mapping runs on a declared
   schedule over a declared set of databases — continuously at Org scale, ingesting new weights,
   new data and user input across many shards. Cheap for legitimate researchers, whose feedback is
   weighted more heavily (roadmap). **History is always kept.**
3. **Consume sources that track veracity**, so a newsroom or an ordinary reader can get the best
   known information about a topic or an event minutes old.
4. **Org ingests only legitimate sources**, never the open internet. Users of the OSS and local
   build ingest whatever they like; they can take an API key and mix Org data with their private
   corpus, **and their data is never shared back.**
5. **Open by default.** Nearly everything is open-sourced. Only security-sensitive material is
   closed. The community is expected to make it better.
6. **Revenue is training data and training-data verification for AI labs.** Not a cash grab.

## A concept node is a BRIDGE, not an index

**This was got wrong once and the correction matters.** A concept node is not a routing structure
and not a shard-location table. It is a first-class node that HOLDS A CONCEPT and carries edges to
that concept's expressions across unrelated domains. Its cross-shard reach is a CONSEQUENCE of the
semantics, never the purpose.

The behaviour it exists for: you are looking at a node inside one artifact and ask what connects to
this. You get neighbours in the artifact, some in the same database, **and a bridge** — and crossing
it lands you on a paper that would otherwise have felt irrelevant. That is a human following a
rabbit hole from a word definition, or a researcher finding the disconnected paper and inventing the
blue LED, or Dyson and Montgomery finding quantum mechanics in number theory over lunch.

Worked example: **the distance formula in vector embeddings is Pythagoras' theorem.** A bridge node
for "anything shaped like Pythagoras" maps between every expression of it. LLMs mint these during
the concept-mapping phase, using their own training to propose the bridge.

**The field is Literature-Based Discovery (Swanson linking); the bridge is the ABC model's B-term.**
Bisociation is a method family inside LBD, not a rival. Precedent for the bridge being a NODE rather
than an inferred edge is Fauconnier & Turner's GENERIC SPACE, which "contains what the two inputs
have in common" — and their argument is the operative one: *"the blended space remains connected to
the inputs by the mappings, so that real inferences can be computed in the inputs."* An edge cannot
carry that; a node can.

## Volume first, then reduction — deliberately

The bet, and it is the opposite of what LBD has historically done: **generate overwhelmingly many
bridges, keep every one of them forever, and reduce by weight over time** — through repeated LLM
examination, researcher use, new evidence and user feedback. Trivial bridges like Pythagoras connect
enormous numbers of things and are **down-weighted, never deleted**; Spärck Jones 1972 is the reason
— *"frequently-occurring terms are required for good overall performance."* Researchers then choose
how to navigate, because the weights are a surface they steer with rather than a verdict.

The wager is that volume plus iteration beats precision-at-generation. Generation is cheap and
getting cheaper; **the reduction mechanism is the hard half and is the part nobody has built.**
Query weighting is roadmap and owes its own planning session.

## The two load-bearing risks, named rather than assumed

1. **LBD has never been properly evaluated.** Moreau, *Bioinformatics* 2023: *"the field is built on
   sand due to a lack of appropriate evaluation method."* No defensible precision figure exists for
   anything in the field. **Hylla's native time-travel is the opportunity**: propose bridges from a
   past snapshot and score them against a later one — a real held-out future rather than the
   simulated splits prior work uses. That would be stronger validation than LBD has published in
   thirty years. Storage cost of retaining it is real and is roadmap.
2. **Every validated LBD result rides on UMLS/MeSH**, a hand-curated ontology normalising concepts
   before bridging, and *"no comparably well-developed knowledge resource exists outside the life
   sciences domain"* — which is why LBD never left biomedicine. **Hylla substitutes LLM concept
   mapping plus embeddings for that ontology. That substitution is untested and is the single
   load-bearing assumption of the whole design.** If it holds, it is the contribution.

Confirmed failure mode: LLM-proposed bridges hallucinate plausibly (IJCAI-25 — *"LLMs struggle to
generate truthful hypotheses"*). The published mitigation is to score each hypothesis for
GROUNDEDNESS against the graph and never trust model confidence — which is already the
provider-not-decider rule: findings and flags, never verdicts.

## Ranking novelty: brokerage, not frequency

The intuition — trivial bridges hold everything together, slightly-novel ones are worth routing to —
is **right in conclusion and wrong in mechanism if read as raw frequency.** Burt 2004: value is
NON-REDUNDANCY. A concept with 10,000 edges inside one cluster brokers nothing; three edges across
three disconnected clusters brokers everything. The measure is *how many otherwise-disconnected
regions does this join*, not *how many things does it touch*.

*An eight-seat design debate on the weighting system is running outside this repository; its
deliverable is `EVAN_LOOK.md` at the orchestration root. The multi-weight system OWES A DEDICATED
PLANNING SESSION and is not settled here.*

## Disclosure

The repository is local and unpublished, so recording this carries no disclosure risk today. **When
to reveal what is a publish-time decision, not a record-time one** — and the alternative to
recording is that the reasoning survives only in a conversation.
