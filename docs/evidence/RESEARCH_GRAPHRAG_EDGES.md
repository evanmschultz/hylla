# Edge construction for unstructured content — primary-source findings

Access date for EVERY item below: **2026-09-12**. All quotes retrieved this session.
Source label: **PRIMARY** = project's own repo/docs/paper. No secondary source is used as evidence anywhere in this file.

Paper artifact used: the PDF served at `https://www.arxiv.org/pdf/2404.16130v1` (retrieved this session, 6.5 MB, read with the PDF reader; page numbers below are the paper's printed page numbers). Quotes marked "paper p.N" are transcribed from that render. The arXiv **abstract** page was also fetched and contains none of §2 — it is not the source of any quote here.

---

## 1. Microsoft GraphRAG

Repo existence + license verified via GitHub API: `microsoft/graphrag`, "A modular graph-based Retrieval-Augmented Generation (RAG) system", `pushed_at 2026-09-08T18:54:12Z`, `MIT`.

### F1 — VERIFIED. Edges come from ONE multipart LLM prompt per chunk; the "edge" is a natural-language description plus a numeric strength, not a typed predicate.
PRIMARY · `packages/graphrag/graphrag/prompts/index/extract_graph.py` (GitHub contents API, main):
> "2. From the entities identified in step 1, identify all pairs of (source_entity, target_entity) that are *clearly related* to each other.
> For each pair of related entities, extract the following information:
> - source_entity: name of the source entity, as identified in step 1
> - target_entity: name of the target entity, as identified in step 1
> - relationship_description: explanation as to why you think the source entity and the target entity are related to each other
> - relationship_strength: a numeric score indicating strength of the relationship between the source entity and target entity"

Output is delimiter-separated, not JSON:
> "Format each relationship as (\"relationship\"<|><source_entity><|><target_entity><|><relationship_description><|><relationship_strength>)"

The prompt ships three fabricated-world few-shot examples (Verdantis / TechGlobal / Firuzabad), retrieved verbatim in the same fetch.

PRIMARY · paper p.3, §2.2:
> "The baseline requirement for this step is to identify and extract instances of graph nodes and edges from each chunk of source text. We do this using a multipart LLM prompt that first identifies all *entities* in the text, including their name, type, and description, before identifying all *relationships* between clearly-related entities, including the source and target entities and a description of their relationship."

### F2 — VERIFIED. Domain adaptation is by swapping few-shot examples, not by a schema.
PRIMARY · paper p.3, §2.2:
> "The primary opportunity to tailor this prompt to the domain of the document corpus lies in the choice of few-shot examples provided to the LLM for in-context learning"

`entity_types` is the only structural knob in the prompt string (`[{entity_types}]`), and there is no relation-type vocabulary in the prompt at all (read of the full prompt file).

### F3 — VERIFIED. "Gleanings": recall is bought with extra LLM rounds, forced by a logit bias.
PRIMARY · paper p.4:
> "To balance the needs of efficiency and quality, we use multiple rounds of \"gleanings\", up to a specified maximum, to encourage the LLM to detect any additional entities it may have missed on prior extraction rounds. This is a multi-stage process in which we first ask the LLM to assess whether all entities were extracted, using a logit bias of 100 to force a yes/no decision. If the LLM responds that entities were missed, then a continuation indicating that \"MANY entities were missed in the last extraction\" encourages the LLM to glean these missing entities. This approach allows us to use larger chunk sizes without a drop in quality (Figure 2) or the forced introduction of noise."

Implemented, PRIMARY · `packages/graphrag/graphrag/index/operations/extract_graph/graph_extractor.py` (lines cited from the fetched file):
`101: if self._max_gleanings > 0:` / `102: for i in range(self._max_gleanings):` / `103: messages_builder.add_user_message(CONTINUE_PROMPT)` / `112: if i >= self._max_gleanings - 1:` / `115: messages_builder.add_user_message(LOOP_PROMPT)`.

### F4 — VERIFIED. Chunk size is an explicit recall/precision dial, and the paper states the tradeoff rather than a precision number.
PRIMARY · paper p.3, §2.1:
> "Longer text chunks require fewer LLM calls for such extraction, but suffer from the recall degradation of longer LLM context windows … using a chunk size of 600 token extracted almost twice as many entity references as when using a chunk size of 2400. While more references are generally better, any extraction process needs to balance recall and precision for the target activity."

### F5 — VERIFIED. Duplicates are NOT resolved; they are summarized away, and contradictions are resolved by the LLM.
PRIMARY · paper p.4, §2.3:
> "To convert all such instance-level summaries into single blocks of descriptive text for each graph element (i.e., entity node, relationship edge, and claim covariate) requires a further round of LLM summarization over matching groups of instances."

> "A potential concern at this stage is that the LLM may not consistently extract references to the same entity in the same text format, resulting in duplicate entity elements and thus duplicate nodes in the entity graph. However, since all closely-related \"communities\" of entities will be detected and summarized in the following step, and given that LLMs can understand the common entity behind multiple name variations, our overall approach is resilient to such variations provided there is sufficient connectivity from all variations to a shared set of closely-related entities."

> "Overall, our use of rich descriptive text for homogeneous nodes in a potentially noisy graph structure is aligned with both the capabilities of LLMs and the needs of global, query-focused summarization. These qualities also differentiate our graph index from typical knowledge graphs, which rely on concise and consistent knowledge triples (subject, predicate, object) for downstream reasoning tasks."

Contradiction handling is a prompt instruction, PRIMARY · `packages/graphrag/graphrag/prompts/index/summarize_descriptions.py`:
> "If the provided descriptions are contradictory, please resolve the contradictions and provide a single, coherent summary."

### F6 — VERIFIED. Edge weight = normalized count of detected relationship instances (co-occurrence-like), not a confidence.
PRIMARY · paper p.4, §2.4:
> "The index created in the previous step can be modelled as an homogeneous undirected weighted graph in which entity nodes are connected by relationship edges, with edge weights representing the normalized counts of detected relationship instances."

### F7 — VERIFIED. A second, non-LLM edge method ships: co-occurrence.
PRIMARY · `docs/index/methods.md`:
> "entity extraction: entities are noun phrases extracted using NLP libraries such as NLTK and spaCy. There is no description; the source text unit is used for this.
> - relationship extraction: relationships are defined as text unit co-occurrence between entity pairs. There is no description."

> "Note that we also generally configure the text chunking to produce much smaller chunks (50-100 tokens). This results in a better co-occurrence graph."

### F8 — VERIFIED (cost, as a share, not per document).
PRIMARY · `docs/index/methods.md`:
> "We estimate graph extraction to constitute roughly 75% of indexing cost."
> "Standard GraphRAG provides a rich description of real-world entities and relationships, but is more expensive than FastGraphRAG. … the tradeoff is that the extracted graph is less directly relevant for use outside of GraphRAG, and the graph tends to be quite a bit noisier."

### F9 — VERIFIED. Measured corpus→graph scale and the actual extraction settings used in the paper.
PRIMARY · paper p.9, §3.6:
> "The indexing process resulted in a graph consisting of 8564 nodes and 20691 edges for the Podcast dataset, and a larger graph of 15754 nodes and 19520 edges for the News dataset."

PRIMARY · paper p.7, §3.3:
> "The graph index supporting conditions C0-C3 was created using our generic prompts for entity and relationship extraction only, with entity types and few-shot examples tailored to the domain of the data. The graph indexing process used a context window size of 600 tokens with 1 gleaning for the Podcast dataset and 0 gleanings for the News dataset."

Corpus sizes, paper p.6 §3.1: Podcast "1669 × 600-token text chunks, with 100-token overlaps between chunks (∼1 million tokens)"; News "3197 × 600-token text chunks … (∼1.7 million tokens)".

### F10 — VERIFIED. No precision/recall evaluation of the EXTRACTED GRAPH exists in the paper; evaluation is LLM-judged answer quality.
PRIMARY · paper p.7, §3.4:
> "Given the multi-stage nature of our Graph RAG mechanism, the multiple conditions we wanted to compare, and the lack of gold standard answers to our activity-based sensemaking questions, we decided to adopt a head-to-head comparison approach using an LLM evaluator."
Metrics defined there are Comprehensiveness, Diversity, Empowerment, Directness. **No edge-level precision figure appears in §2, §3.1–§3.6** (read of pp. 2–10). See UNKNOWNS.

---

## 2. Provenance: does the edge point at verifiable source text? (question 3)

### F11 — VERIFIED. GraphRAG relationships carry CHUNK IDS ONLY — no offsets, no quote.
PRIMARY · `packages/graphrag/graphrag/data_model/schemas.py`: `TEXT_UNIT_IDS = "text_unit_ids"` (line 53) appears in `RELATIONSHIPS_FINAL_COLUMNS` (line 89) and `ENTITIES_FINAL_COLUMNS` (line 76). The text-unit schema constants are `TEXT = "text"`, `N_TOKENS = "n_tokens"` (lines 63-64). **No start/end offset constant exists in that file** (full-file read; the only candidates are the temporal `PERIOD`/`CREATION_DATE`).
Extractor-side, PRIMARY · `graph_extractor.py`: relationship rows are built with `columns=["source", "target", "weight", "description", "source_id"]` (line 187) where `source_id` is the chunk id threaded in at line 60/169.

**So a GraphRAG edge is anchored to a 600-token chunk, and its `description` is LLM prose that need not be a span of that chunk.**

### F12 — VERIFIED, and it is the sharp contrast: GraphRAG's *claims* path DOES demand quotes; the *relationship* path does not.
PRIMARY · `packages/graphrag/graphrag/prompts/index/extract_claims.py`:
> "- Claim Source Text: List of **all** quotes from the original text that are relevant to the claim."
PRIMARY · paper p.4:
> "Our default covariate prompt aims to extract *claims* linked to detected entities, including the subject, object, type, description, source text span, and start and end dates."
Claims are optional — PRIMARY · `docs/index/methods.md`: "claim extraction (optional)".

### F13 — VERIFIED. Neo4j's `llm-graph-builder` stores a character offset — on the CHUNK, not the edge.
PRIMARY · `neo4j-labs/llm-graph-builder` (GitHub API: Apache-2.0, `pushed_at 2026-09-08T11:31:37Z`), `backend/src/make_relationships.py`:
> `metadata = {"position": position,"length": len(chunk.page_content), "content_offset":offset}` (line 78)
> `SET c.text = data.pg_content, c.position = data.position, c.length = data.length, c.fileName=data.f_name, c.content_offset=data.content_offset` (line 117)
Entity linkage is chunk→entity:
> `MERGE (c)-[:HAS_ENTITY]->(n)` (line 30), under `logging.info("Create HAS_ENTITY relationship between chunks and entities")` (line 14).
**The extracted entity-to-entity RELATIONSHIP gets no chunk link in this file** — only nodes do. Recovering "which chunk asserted this edge" is an inference over `HAS_ENTITY` on both endpoints.

### F14 — VERIFIED. neo4j-graphrag-python's lexical graph: chunk properties are text + index; no offsets.
PRIMARY · `neo4j/neo4j-graphrag-python`, `src/neo4j_graphrag/components/lexical_graph.py`:
> line 130 docstring: `"""Create chunk node with properties 'text', 'index' and any 'metadata'`
Relationships built are `PART_OF` (chunk→document, l.159-160), `NEXT_CHUNK` (l.172-173), and node→chunk (l.181-182, appended l.203).

### F15 — VERIFIED. LlamaIndex propagates the source node's metadata dict onto the relation object; nothing more.
PRIMARY · `run-llama/llama_index`, `llama-index-core/.../transformations/schema_llm.py`:
> ```
> 385:        for subj, rel, obj in triplets:
> 386:            subj.properties.update(metadata)
> 387:            obj.properties.update(metadata)
> 388:            rel.properties.update(metadata)
> ```
where `metadata = node.metadata.copy()` (l.384). No offset/quote field is constructed anywhere in `_aextract` (l.364-397, read in full).

**Cross-cutting answer to question 3: NONE of the four systems grounds an extracted EDGE in a verifiable span of source text.** The strongest anchoring available is chunk-identity (GraphRAG `text_unit_ids`; Neo4j `HAS_ENTITY` from a chunk that itself carries `content_offset`). The only span-level contract found anywhere is GraphRAG's optional CLAIMS prompt (F12), which is a different element type from a relationship.

---

## 3. LlamaIndex property graph

### F16 — VERIFIED. Schema-free path: a bare triplet prompt with no types and no provenance ask.
PRIMARY · `llama-index-core/llama_index/core/prompts/default_prompts.py`, `DEFAULT_KG_TRIPLET_EXTRACT_TMPL` (l.314-330):
> "Some text is provided below. Given the text, extract up to {max_knowledge_triplets} knowledge triplets in the form of (subject, predicate, object). Avoid stopwords."
Used by `SimpleLLMPathExtractor` — PRIMARY · `transformations/simple_llm.py` docstring: "Uses an LLM and a simple prompt + output parsing to extract paths (i.e. triples) from text." Defaults: `max_paths_per_chunk: int = 10`, `num_workers: int = 4`, `raise_on_error: bool = False`.

### F17 — VERIFIED. Schema-guided path is enforced CLIENT-SIDE by pruning, and strict is the default.
PRIMARY · `transformations/schema_llm.py`:
> "strict (bool, optional): Whether to enforce strict validation of entities and relations. Defaults to True. If false, values outside of the schema will be allowed." (docstring l.111-113; signature `strict: bool = True` at l.154)
Mechanism is a post-hoc filter, not a model constraint: `triplets = self._prune_invalid_triplets(kg_schema)` (l.374), whose body checks `if self.strict:` per subject/relation/object props (l.288-330) and keeps a `valid_triplets` list (l.290, returned l.362). Extraction itself is `await self.llm.astructured_predict(self.kg_schema_cls, ...)` (l.368).
Failure policy is silent-drop by default:
> ```
> 375:        except (ValueError, TypeError, AttributeError) as e:
> 376:            logger.error(f"Error during extraction: {e!s}", exc_info=True)
> 377:            if self.raise_on_error:
> 378:                raise
> 379:            triplets = []
> ```

### F18 — VERIFIED. The shipped default ontology is a fixed, general-purpose list.
PRIMARY · same file, `DEFAULT_ENTITIES` = PRODUCT, MARKET, TECHNOLOGY, EVENT, CONCEPT, ORGANIZATION, PERSON, LOCATION, TIME, MISCELLANEOUS; `DEFAULT_RELATIONS` = USED_BY, USED_FOR, LOCATED_IN, PART_OF, WORKED_ON, HAS, IS_A, BORN_IN, DIED_IN, HAS_ALIAS; `DEFAULT_VALIDATION_SCHEMA` is a 27-entry list of (head_type, relation, tail_type) triples (retrieved verbatim).

### F19 — PARTIAL. LlamaIndex docs do not state a hallucination position.
PRIMARY · `https://developers.llamaindex.ai/python/framework/module_guides/indexing/lpg_index_guide/` (fetched). Quoted from that page: "using pydantic, structured outputs from LLMs, and some clever validation, we can dynamically specify a schema and verify the extractions per-path." The fetch reported no explicit hallucination-mitigation statement on the page. Treat the absence as **from one fetch of one page**, not as a proven absence across LlamaIndex docs.

---

## 4. Neo4j

### F20 — VERIFIED. neo4j-graphrag-python extraction contract is a JSON-returning generic prompt with the schema interpolated as text.
PRIMARY · `src/neo4j_graphrag/generation/prompts.py`, `ERExtractionTemplate.DEFAULT_TEMPLATE` (l.162-193):
> "You are a top-tier algorithm designed for extracting information in structured formats to build a knowledge graph.
> Extract the entities (nodes) and specify their type from the following text. Also extract the relationships between these nodes.
> Return result as JSON using the following format:
> {\"nodes\": [ {\"id\": \"0\", \"label\": \"Person\", \"properties\": {\"name\": \"John\"} }], \"relationships\": [{\"type\": \"KNOWS\", \"start_node_id\": \"0\", \"end_node_id\": \"1\", \"properties\": {\"since\": \"2024-08-01\"} }] }
> Use only the following node and relationship types (if provided):
> {schema}
> Assign a unique ID (string) to each node, and reuse it to define relationships.
> Do respect the source and target node types for relationship and the relationship direction."

Note "(if provided)" and "Do respect" — these are *instructions*, matching F21.

### F21 — VERIFIED. Neo4j states in its own docs that the schema is guidance, NOT a constraint.
PRIMARY · `https://neo4j.com/docs/neo4j-graphrag-python/current/user_guide_kg_builder.html` (fetched):
> "The provided schema serves as a guiding structure for the language model during graph construction. However, it does not impose strict constraints on the model's output."
> "This schema-level option specifies whether node types not defined in the schema are included in the graph. If set to `True`, such node types are retained. If set to `False`, nodes with undefined types are removed."
Server-side cleanup is a separate component (`GraphPruning`), per the same page:
> "Nodes with empty label or ID are pruned. Nodes or relationships missing properties required by an `EXISTENCE` constraint are pruned. Nodes with no remaining properties are pruned."

### F22 — VERIFIED. Malformed LLM output is repaired or silently dropped, per an `OnError` policy.
PRIMARY · `src/neo4j_graphrag/components/entity_relation_extractor.py`:
`class OnError(enum.Enum):` (l.46); `def fix_invalid_json(raw_json: str) -> str:` (l.104) raising `InvalidJSONError("JSON repair resulted in an empty or invalid JSON.")` (l.109); on validation failure with `on_error != RAISE`, `logger.error(f"LLM response has improper format for chunk_index={chunk.index}")` and `chunk_graph = Neo4jGraph()` (l.263-271, repeated l.288-295) — i.e. **the chunk contributes zero edges and the pipeline continues.** Two different defaults exist in the file: `on_error: OnError = OnError.IGNORE` (l.126) and `on_error: OnError = OnError.RAISE` (l.218).

### F23 — VERIFIED. Entity resolution in `llm-graph-builder` is string-distance OR embedding-cosine, thresholded, and it is exactly where distinct senses can collapse.
PRIMARY · `backend/src/graphDB_dataAccess.py`, `get_duplicate_nodes_list` (l.470-517):
> `score_value = get_value_from_env("DUPLICATE_SCORE_VALUE",0.97,"float")` (l.471)
> `text_distance = get_value_from_env("DUPLICATE_TEXT_DISTANCE", 3 ,"int")` (l.472)
and the Cypher (l.479-491):
> ```
> // either contains each other as substrings or has a text edit distinct of less than 3
> (size(toString(other.id)) > 2 AND toLower(toString(n.id)) CONTAINS toLower(toString(other.id))) OR
> (size(toString(n.id)) > 2 AND toLower(toString(other.id)) CONTAINS toLower(toString(n.id)))
> OR (size(toString(n.id))>5 AND apoc.text.distance(toLower(toString(n.id)), toLower(toString(other.id))) < $duplicate_text_distance)
> OR
> vector.similarity.cosine(other.embedding, n.embedding) > $duplicate_score_value
> ```
Guard present: same-label only — `WHERE elementId(n) < elementId(other) and labels(n) = labels(other)` (l.481). The substring arm is unguarded by embedding similarity: any two same-label ids where one contains the other are candidates.
It is a **candidate list for a human**, not an automatic merge: `return_query_duplicate_nodes` returns `similar`, `documents`, `chunkConnections` with `LIMIT 100` (l.505-511), and merging is a separate call `def merge_duplicate_nodes(self,duplicate_nodes_list)` (l.520).
Config surface, PRIMARY · repo `README.md` ENV table: `DUPLICATE_SCORE_VALUE | Optional | 0.97 | Node score value to match duplicate nodes`; `GRAPH_CLEANUP_MODEL | Optional | openai_gpt_5_mini | Model name to clean up graph in post processing`.

---

## 5. Measured failure modes (question 4)

### F24 — VERIFIED. The only measured extraction-quality numbers I could source are Text2KGBench's, and they are low.
PRIMARY · arXiv:2308.02357, "Text2KGBench: A Benchmark for Ontology-Driven Knowledge Graph Generation from Text", read via the arXiv-hosted HTML render `https://ar5iv.labs.arxiv.org/html/2308.02357`.
Definition quoted from the paper: hallucination is "generated content that is nonsensical or unfaithful to the provided source content." Three metrics: Subject Hallucination (subject present in sentence or ontology concepts), Relation Hallucination (relation present in ontology relations), Object Hallucination (object present in sentence or ontology concepts); SH/OH use stemming then substring matching.
Baseline results as rendered (P / R / F1 / OntologyConformance / SH / RH / OH):
- Wikidata-TekGen: Vicuna-13B 0.38 / 0.34 / 0.35 / 0.83 / 0.17 / 0.17 / 0.17; Alpaca-LoRA-13B 0.32 / 0.26 / 0.27 / 0.87 / 0.18 / 0.13 / 0.17
- DBpedia-WebNLG: Vicuna-13B 0.34 / 0.27 / 0.30 / 0.93 / 0.12 / 0.07 / 0.28; Alpaca-LoRA-13B 0.32 / 0.23 / 0.25 / 0.91 / 0.16 / 0.09 / 0.38
**Caveats that must travel with these numbers:** 2023 paper, 13B open models only, no GPT-4-class baseline, single-sentence inputs with a supplied ontology. They are NOT a measurement of GraphRAG, LlamaIndex or Neo4j. The table was transcribed by the page-fetch tool from the HTML render; I did not read the LaTeX source.

### F25 — VERIFIED. Recall-vs-precision is acknowledged by GraphRAG itself as a tuning dial with no published operating point.
See F4 ("any extraction process needs to balance recall and precision for the target activity") and F3 (gleanings raise detected references; Figure 2 plots entity references against 0-3 gleanings at chunk sizes 600/1200/2400 — chart read, ~9k→~27k references for 600-token chunks across 0→3 gleanings; treat the exact values as chart-read, not tabulated).

### F26 — VERIFIED. Cost is stated as a SHARE of indexing, plus query-side token counts.
F8 gives "roughly 75% of indexing cost". Query-side, PRIMARY · paper p.10, Table 3: Podcast C0 34 units / 26657 tokens vs TS 1669 units / 1014611 tokens; News C0 55 / 39770 vs TS 3197 / 1707694; caption: "Root-level community summaries (C0) require dramatically fewer tokens per query (9x-43x)." **This is query cost, not indexing cost per document.**

---

## 6. Incremental construction (question 5)

### F27 — VERIFIED. GraphRAG ships `graphrag update`: document-level delta, then a dataframe merge.
PRIMARY · `packages/graphrag/graphrag/index/update/incremental_index.py`:
> `"""Dataframe operations and utils for Incremental Indexing."""` (l.4)
> `class InputDelta` fields `new_inputs: pd.DataFrame` … "The input delta. With new inputs and deleted inputs." (l.15-45)
> `async def get_delta_docs(input_dataset, table_provider) -> InputDelta:` "Get the delta between the input dataset and the final documents." reading `await table_provider.read_dataframe("documents")` (l.29-46)
Document identity is content-hashed — PRIMARY · `docs/index/inputs.md`: "id | str | ID of the document. This is generated using a hash of the text content to ensure stability across runs."

### F28 — VERIFIED. Merge semantics for edges: group by (source,target); descriptions ACCUMULATE as a list, weights are AVERAGED, chunk ids concatenate.
PRIMARY · `packages/graphrag/graphrag/index/update/relationships.py`, `_update_and_merge_relationships`:
> ```
> .groupby(["source", "target"])
> .agg({
>     "id": "first",
>     "human_readable_id": "first",
>     "description": lambda x: list(x.astype(str)),  # Ensure str
>     # Concatenate nd.array into a single list
>     "text_unit_ids": lambda x: list(itertools.chain(*x.tolist())),
>     "weight": "mean",
>     "combined_degree": "sum",
> })
> ```
Degrees are then recomputed over the merged frame (`transform("count")`, then `source_degree + target_degree`). Note the merge key is the **entity NAME pair** — no id resolution across runs.

### F29 — VERIFIED. The update writes to a separate output location.
PRIMARY · `https://microsoft.github.io/graphrag/cli/` (fetched): the `update` command "Applies a default output configuration (if not provided by config), saving the new index to the local file system in the `update_output` folder."

### F30 — VERIFIED. llm-graph-builder is natively per-file incremental.
PRIMARY · `neo4j-labs/llm-graph-builder` `README.md`: "Either select multiple files to 'Generate Graph', or all the files in 'New' status will be processed for graph creation." Chunk→document structure is per file (`c.fileName=data.f_name`, F13), and deletion is per file: `def delete_file_from_graph(self, filenames, source_types, deleteEntities:str, merged_dir:str, uri)` (`graphDB_dataAccess.py` l.362). Dedup/cleanup is a separate POST-PROCESSING pass over the whole graph (F23), i.e. incremental ingest + global resolution.

---

## UNKNOWNS — could not source; do not characterize

- **U1. Semi-structured config (Dockerfiles, CI workflows, lockfiles).** I found NO primary treatment of these in any of the four systems. GraphRAG's own input surface is text/CSV/JSON-shaped documents — PRIMARY `docs/index/inputs.md`: "Plain text files (typically ending in .txt file extension). With plain text files we import the entire file contents as the `text` field"; CSV rows become documents. The doc says: "If you have a different format, we recommend either implementing your own InputReader or writing a script to convert to one of these." **No system in scope claims a config-aware edge strategy.** UNVERIFIED that none exists — I searched only these four projects' own docs/repos.
- **U2. Any numeric edge-level precision claim by Microsoft for GraphRAG.** Not found in pp. 2-10 of the v1 PDF (the sections I read). I did NOT read pp. 11+ or the appendices, and did not read v2 prose. State as: not found in §2-§3.6 of v1.
- **U3. Cost per document in currency, for any system.** Only shares (75% of indexing) and query-side token counts were sourced.
- **U4. Measured hallucinated-edge rate for GraphRAG / LlamaIndex / Neo4j specifically.** None found. F24's numbers are a different benchmark on different models and must not be transferred.
- **U5. Entity-sense collapse rate.** No system publishes one. F23 documents the MECHANISM by which it would occur (substring/edit-distance/cosine merge); no measurement.
- **U6. LlamaIndex incremental-insert semantics for the property graph index.** Not investigated this session — no claim made.
- **U7. Whether neo4j-graphrag-python links an extracted RELATIONSHIP (as opposed to a node) to its chunk.** I read `lexical_graph.py` line hits only, not the full file; F14 lists the relationships I saw constructed there. Unproven either way.
- **U8. GraphRAG v2 vs v1 paper text.** All paper quotes are from the v1 PDF. The v2 PDF fetch returned unreadable binary to the page-fetch tool and I did not re-render it. Differences between versions are unverified.
- **U9. Text2KGBench table transcription.** Numbers came from the fetch tool's reading of the ar5iv HTML, not from my own read of the source. Re-verify before publishing any of them.

---

## SELF-AUDIT

| # | Claim | Backing call this session | Verdict |
|---|---|---|---|
| F1 | GraphRAG relationship prompt fields/format | `gh api` contents → `prompts/index/extract_graph.py` (decoded, read) + PDF read p.3 | VERIFIED |
| F2 | Domain adaptation = few-shot examples | same PDF read p.3; prompt file read | VERIFIED |
| F3 | Gleanings + logit bias 100 | PDF read p.4; `gh api` → `graph_extractor.py` rg hits l.99-115 | VERIFIED |
| F4 | Chunk-size recall/precision tradeoff | PDF read p.3 | VERIFIED |
| F5 | Duplicate resilience by summarization; contradiction prompt | PDF read p.4; `gh api` → `summarize_descriptions.py` (full file) | VERIFIED |
| F6 | Edge weight = normalized instance counts | PDF read p.4 | VERIFIED |
| F7 | FastGraphRAG co-occurrence edges | `gh api` → `docs/index/methods.md` (full file) | VERIFIED |
| F8 | "roughly 75% of indexing cost" | same fetch | VERIFIED |
| F9 | Graph sizes; 600-token/1-gleaning config; corpus sizes | PDF reads pp.6,7,9 | VERIFIED |
| F10 | No gold-standard extraction eval; LLM-judge metrics | PDF read p.7 | VERIFIED (scoped to pp.2-10 → U2) |
| F11 | Relationship provenance = text_unit_ids, no offsets | `gh api` → `data_model/schemas.py` (rg over full file) + `graph_extractor.py` l.187 | VERIFIED |
| F12 | Claims prompt demands quotes + source text span | `gh api` → `extract_claims.py`; PDF p.4; methods.md "(optional)" | VERIFIED |
| F13 | llm-graph-builder `content_offset` on Chunk; HAS_ENTITY chunk→entity | `gh api` repo metadata + `make_relationships.py` rg | VERIFIED |
| F14 | neo4j-graphrag chunk props text/index; PART_OF/NEXT_CHUNK | `gh api` → `lexical_graph.py` rg | VERIFIED (partial read → U7) |
| F15 | LlamaIndex copies node metadata onto rel | `gh api` → `schema_llm.py` l.384-397 | VERIFIED |
| F16 | LlamaIndex default triplet prompt | `gh api` → `default_prompts.py` l.314-330; `simple_llm.py` | VERIFIED |
| F17 | strict=True default; `_prune_invalid_triplets`; silent-drop on error | `gh api` → `schema_llm.py` l.111-113,154,288-330,364-379 | VERIFIED |
| F18 | DEFAULT_ENTITIES / RELATIONS / VALIDATION_SCHEMA | `gh api` → `schema_llm.py` head read | VERIFIED |
| F19 | LlamaIndex docs silent on hallucination | one WebFetch of the lpg_index_guide page | PARTIAL — single-page fetch |
| F20 | ERExtractionTemplate text | `gh api` → `generation/prompts.py` l.162-193 | VERIFIED |
| F21 | "guiding structure … does not impose strict constraints" | WebFetch of neo4j.com docs page (twice, consistent) | VERIFIED — quote came via fetch tool, not a raw byte read |
| F22 | OnError / JSON repair / empty graph fallback | `gh api` → `entity_relation_extractor.py` rg | VERIFIED |
| F23 | Duplicate-node Cypher, thresholds, human-in-loop merge | `gh api` → `graphDB_dataAccess.py` l.470-520 + README ENV table | VERIFIED |
| F24 | Text2KGBench definitions + baseline numbers | WebFetch of ar5iv HTML render | VERIFIED-with-caveat → U9 |
| F25 | Figure 2 gleanings curve | PDF read p.3 (chart, values read off axis) | PARTIAL — chart-read, not tabulated |
| F26 | Table 3 token counts, 9x-43x | PDF read p.10 | VERIFIED |
| F27 | `graphrag update` delta mechanics | `gh api` → `incremental_index.py`; `docs/index/inputs.md` | VERIFIED |
| F28 | Edge merge aggregation semantics | `gh api` → `update/relationships.py` (full file) | VERIFIED |
| F29 | update_output folder | WebFetch of microsoft.github.io/graphrag/cli/ | VERIFIED |
| F30 | Per-file ingest + delete; global post-processing | `gh api` → README + `graphDB_dataAccess.py` l.362 | VERIFIED |

**Claims deleted before submission:** none written that lacked a call. **Claims downgraded:** F19 (single-page fetch), F24/U9 (tool-transcribed table), F25 (chart-read), F14/U7 (partial file read).
**Two quotes (F21, F24, F29, F19) reached me through the page-fetch tool's rendering rather than a raw byte read** — they are marked as such and should be re-read from source before any of them is published.

**Process note:** three shell attempts that would have written files into the tree (`> file` redirects, a `sed -n` invocation) were DENIED by the permission layer and were NOT routed around; all file reading was done via `gh api | base64 -d | rg` (stdout only), the `Read` tool, and `WebFetch`. No repo file was modified. I received no instruction this session preferring shell I/O over the built-in tools.
