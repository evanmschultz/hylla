---
name: vis-explain
description: Use when the developer asks for a visual explainer, or a design, a flow or a gap between his words and the code is clearer as a page he can move through than as text.
---

# vis-explain

Type: skill. This file is its only home: edit it here. It grants no authority; the shared
constitution and your role's limits still apply.

**vis-explain: one page, one card, one question.**
A visual explainer is one page that answers one question for one card. The developer moves
through it: he sees little first, hovers for a short box, dives in, and goes up, down and
sideways along the links. It is never one sheet of boxes that he must read whole. The model is
the five first pages, `.hylla/explain/site/option-1-learn` to `option-5-wild`: open them in a
browser before you design (with the server running, `/option-1-learn/` to `/option-5-wild/`). Control flow is drawn inside one step: "if a, do b; if c, do d" is a
diamond with one labelled arrow for each exit.

**vis-explain: gather before you draw.**
Read the card whole, the developer's words on it and the code it names. Every claim on the page
names its source: `file:line`, or a card link with his quoted words. Give each claim its
evidence mark from `.hylla/explain/content/README.md`: code you read is `code`, a test you ran
is `test`, and what is not settled is `not-proven`. Put his words and the code side by side when the page is about a gap
between them. A question for him is shown as a question on the page, never a hidden assumption.
When his words for a look or a form can mean two things, ask him which on your own Q card, with
both shown, before anything is built. A helper's parent asks for it.

**vis-explain: build the page for its question.**
1. Write the ideas first, as a small graph: `.hylla/explain/content/README.md` holds the format
   the five use. Each idea has a one-line form, a short form, a deep form, an evidence mark and
   named links to other ideas. A flow is a tour: steps he plays one at a time. Write your own
   `content.json` in your page's folder in that format; choose your own id prefixes and root.
2. Start from the page of the five that fits the question, and keep its look and its way of
   moving: a flow from option 4 (a machine whose runs he plays), a structure from option 2 or 3
   (a map he zooms, a walk from idea to idea), a lesson from option 1, one idea in hand at a
   time from option 5. A page has its own HTML, CSS and script. The five use Preact, d3 and
   plain TypeScript. Use no other library. A new page does not load `../switcher.js`.
3. Put the page in a new folder `<slug>/` in the main checkout's `.hylla/explain/site/`: one
   self-contained `index.html`, a `meta.json` (title, card, card_title, date as YYYY-MM-DD,
   slug; the date sorts the index) and the small project it is built from, with its build line
   in a README there. Git ignores each new page folder; writing one is allowed from a lane.
The kit in `.hylla/explain-kit/` draws boxes in lanes. That is not the form of a page: build no
new page with it.

**vis-explain: show little first.**
The first screen holds a few hundred characters: one plain answer and the way in. A hover shows
a small box of about two sentences. It shows after about 100 ms. Nothing on the page jumps. A
click dives into the detail: code paths, quotes, tables. Going back up is one plain step. Menus
and panels get out of the way. The page fits the screen, from a phone to a desktop.

**vis-explain: check it as he will see it.**
A helper that did not write the page checks each fact against its source. Then a tester who did
not build the page opens it beside the five and drives it in a browser at the sizes in the
checklist of `.hylla/explain-kit/README.md` (390x844 to 1440x900): hover, tap, dive in, go
back, play a tour. The tester reads the
screenshots and says where the page falls short of the five. A page that falls short is not
shown to him.

**vis-explain: the page check.** An agent checks a local explainer page with the repository's own Playwright, headless: pages under `.hylla/explain/site/` or `.hylla/explain/source/` only, screenshots into its scratchpad. This is by design: one page check with one browser is light. Never an outside site, a window on his screen, the `mcp__playwright` tools, his browsers, a login or a download. (card b9a79b21-0fbd-4ff8-9fe8-5e30f15fa781)

**vis-explain: serve and link.**
The developer starts the server from the main checkout: `bun tools/explain/serve.ts` for this
Mac only, or `bun tools/explain/serve.ts --lan --tailscale` for other devices too. See
`tools/explain/README.md` for the flags. New and edited pages need no restart. Start
no server of your own that stays, and stop none of his. On the page's card, name the page's URL
path, such as `/branches/`. Name there what the page marks "not proven" and each question it
asks him; a question he must answer still goes on your Q card.

**vis-explain: keep pages.**
A page the developer has seen stays until he says that it may go. Keep a page's source in its
folder, never the built file alone. The five first pages, their content and the four pages in
`.hylla/explain/source` are in git; remove none of them. Screenshots and other test output are
scratch: remove them when the check is done.
