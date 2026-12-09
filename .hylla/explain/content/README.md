# Hylla storage explained: the content graph

`content.json` holds every fact of the four pages in `../source` (overview, board, corpus, concept mapping), cut into small linked nodes. Five presentations read this one file. Check it with `node check.mjs`.

## Schema

- `nodes`: `id` (prefix `all-`, `board-`, `corpus-`, `concept-`), `area` (overview, board, corpus, concepts), `kind`, `title` (at most 6 words), `one_line` (at most 90 characters), `short` (at most 45 words), `deep` (blocks), `evidence`, `refs` (file:line, card or page section), `parent` (the node one level up; `all-hylla` is the only root).
- `deep` blocks: `text`, `list`, `table`, `code` (sql, rust, json, text), `quote` (with `by`), `steps`.
- `edges`: `from`, `to`, `kind`, `label` (at most 8 words). Kinds: contains, writes, reads, closes, feeds, uses, same-idea, explains, contradicts, asks-about, example-of, next-step.
- `tours`: `id`, `title`, `one_line`, `steps` (node ids in order).

## Node kinds

file, table, column, row-kind, action, flow, step, idea, rule, number, route, question, choice, misfit, card, quote, example. A worked example is a `flow` node; its steps are children linked by `next-step` edges. An open question is a `question` node; its choices are `choice` children, word for word.

## Evidence

As the page marks it: `code` (read in the source; "(scout)" in refs means a scout read it and the page did not re-read it), `test`, `estimate` (a number never measured), `research` (from the research or a page's own reading), `not-proven`, `his-words` (the developer, quoted exactly). A proposal the page leaves unmarked (an "other way" or an "alternative") is `not-proven`: it is not settled.

## The three depths

1. `one_line`: the one thing to know. True and useful alone.
2. `short`: the next most useful thing. It never repeats the one_line.
3. `deep`: everything else: tables, SQL, quotes, refs in full.

## Tours

22 guided paths, each a list of node ids. Overview: a first walk, one breath, how concepts are made, where the pages disagree, what waits on the developer, the whole picture in two minutes, what one card move writes. Board: first walk, one move, one card row, a read at pin 41, why the file grows, his words against the code. Corpus: first walk, one file over three ingests, why the file grows, the three axes. Concepts: eight steps, the money example, from code to concepts, what runs today, what the developer decides.

## Rule for a presentation

- Show `one_line` first. Show `short` on the first step deeper (hover or click). Show `deep` on the next.
- Always offer the way up (`parent`), the way down (children: nodes whose `parent` is this node) and the way sideways (edges, both directions, with their labels).
- Show the evidence mark beside every node.
- Change no text: the words are checked against the pages.
