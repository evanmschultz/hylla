---
name: vis-explain
description: Use when the developer asks for a visual explainer, or a design, a flow or a gap between his words and the code is clearer as a map he can trace than as text.
---

# vis-explain

Type: skill. This file is its only home: edit it here. It grants no authority; the shared
constitution and your role's limits still apply.

**vis-explain: one page, one card, one question.**
A visual explainer is one page that answers one question for one card. It shows the thing as a
map: lanes of boxes joined by arrows. The developer traces it by eye. Control flow is drawn as
flow: "if a, do b; if c, do d" is a diamond with one labelled arrow for each exit. Text explains
a box; it never replaces the map.

**vis-explain: gather before you draw.**
Read the card whole, the developer's words on it and the code it names. Every claim on the page
names its source: `file:line`, or a card link with his quoted words. Mark what you read but did
not run as "not proven". Put his words and the code side by side when the page is about a gap
between them. A question for him is a `note` box, never a hidden assumption.

**vis-explain: build it with the kit.**
The kit is `.hylla/explain-kit/`; its README holds the page format, the build line and the
checklist. Follow it:
1. Copy `.hylla/explain-kit/template` to a new folder `<slug>/` in the main checkout's
   `.hylla/explain/site/`. Git ignores that folder; writing a page there is allowed from a lane.
2. Write `page.json` (the map and its texts) and `meta.json` (title, card, date, slug; the date
   sorts the index). Write
   no HTML, no CSS and no script for one page: a change to the look or the behaviour goes into
   the kit's engine, for every page.
3. From a checkout with `app/node_modules` installed, build with
   `node .hylla/explain-kit/build.mjs <the page folder's absolute path>`. Fix each field it names.

**vis-explain: show little first.**
The first screen is the lead (one plain answer), a short abstract and the map. A box holds one
line. Its hover holds about two sentences. "Go in" holds the detail: code paths, quotes, tables.
The deep dive goes below the map. Every decision has every exit drawn. Every box has an arrow.

**vis-explain: check it as he will see it.**
Have a helper with no part in the writing check each fact on the page against its source. Then
open the built `index.html` as a file (the page is self-contained) and drive it once in a
browser as the kit's checklist says: hover, tap, go in, go back, close. Read the screenshots. A
page that fails the checklist is not shown to him.

**vis-explain: serve and link.**
The developer starts the server from the main checkout: `bun tools/explain/serve.ts` for this
Mac only, or `bun tools/explain/serve.ts --lan --tailscale` for other devices too. See
`tools/explain/README.md` for the flags. New and edited pages need no restart. Start
no server of your own that stays, and stop none of his. On the page's card, name the page's URL
path, such as `/branches/`. Name there what the page marks "not proven" and each question it
asks him; a question he must answer still goes on your Q card.

**vis-explain: clean up.**
A page folder holds `page.json`, `meta.json` and `index.html`, nothing else. The agent that
built the page removes the folder when its card is archived.
