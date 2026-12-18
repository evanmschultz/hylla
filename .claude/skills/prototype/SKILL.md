---
name: prototype
description: Use when a design question is best answered by throwaway code: does this logic or state model feel right, or what should this screen look like.
---

# prototype

Type: skill. This file is its only home: edit it here. It grants no authority; the shared
constitution and your role's limits still apply.

**prototype: answer one question with throwaway code.**
A prototype is throwaway code that answers one question. The question decides its shape. It never
lands in main.

**prototype: pick the branch.**
From the request and the code nearby, name the question. "Does this logic or state model feel
right?" is the logic branch. "What should this look like?" is the UI branch. They make very
different things, so a wrong pick wastes the work. If the question is unclear and no one can
answer, pick by the code nearby (a back-end module: logic; a page or component: UI). Write the
assumption at the top of the prototype.

**prototype: keep it throwaway and easy to run.**
Put it next to what it prototypes, in your worktree. Name it with the word `prototype`. Follow the
app's routing. It starts with one command, or by opening one file. State lives in memory. If the
question is about storage, use a scratch store named "PROTOTYPE, wipe me", never real data. No
tests, no error handling beyond what makes it run, no abstractions. Show the full state after
every action or variant switch.

**prototype: logic, state the question and isolate the logic.**
Write the question in one paragraph, visible at the top of the page. Put the logic in one
`<script>` block as a small pure module: a reducer, a state machine, a set of pure functions, or a
class that owns its state. Pick what fits the question. The module touches no DOM; the page calls
into it, never the other way.

**prototype: logic, build one file anyone can open.**
One HTML file, everything inline: no framework, no bundler, no server. Use domain words on every
label. Top to bottom: a title and the question; the current state as labelled fields, redrawn
after each click, with the change marked; one free-play button per action; guided scenarios, one
per tab, each with a plain description and its buttons in order. Starting a scenario resets the
state. Cover the happy path, a hard edge case and an action that should be illegal. Clean type,
generous space, one accent colour, no animation.

**prototype: UI, vary inside an existing page.**
Render the variants on an existing route, chosen by `?variant=`. Keep the page's data loading;
swap only what it draws. Something that would live inside a page is still this case. Make a new
route, named with `prototype`, only when nothing could host it.

**prototype: UI, make variants that disagree.**
Make 3 variants by default, at most 5. Each keeps the page's purpose and data, uses the app's
components, and is exported as `VariantA`, `VariantB` and so on. They differ in layout,
information order and main action, not colour. If two come out alike, redo one and forbid the
shared layout. Share small parts only, never the layout. Point any change of data at a stub. Use
test data, never the developer's real data.

**prototype: UI, add the switcher.**
One shared component, fixed at the bottom centre: a previous arrow, the current variant key and
name, a next arrow; both wrap. Arrows and the left and right keys update the URL param through the
app's router, so a variant can be shared and survives a reload. Keys do nothing while a text field
has focus. It looks clearly apart from the page, has an accessible name, and renders only in a
development build (`import.meta.env.DEV`).

**prototype: hand it over as a question.**
Run it first: open the UI prototype headless with the repository's Playwright in a browser engine and read the screenshots (the shared rule "tests without the app"); open
the logic file. Then ask the developer on a `Q:` card, in full form: the question it answers, how
to run it (the file attached, or the route and its variant keys), what you saw, and your
recommendation. Add actions, scenarios or variants when he asks.

**prototype: capture the verdict, then clean up.**
Write the question and the verdict as the card's outcome. Attach the logic file, or screenshots of
each UI variant. Build the chosen design properly: the logic module is the
reference for the real version in its core home; the winning variant is rewritten, not promoted.
Then remove the prototype's files, scratch store and switcher.

Adapted from "prototype" in github.com/mattpocock/skills, MIT licence, copyright 2026 Matt Pocock.
