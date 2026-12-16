# The explainer kit

One shared engine that draws an explainer page from a `page.json`, and the build that turns that
file into one self-contained `index.html`. A page explains one thing for one card, so the
developer can check a design, a flow or a gap between his words and the code as a picture.

- `engine/explainer.ts` and `engine/explainer.css`: the engine and its styling (the warm paper
  look of the first database explainers: `--bg #fbfaf7`, `--ink #1d1f23`, `--accent #2f5d9e`,
  the system font stack). Edit them here, for every page.
- `build.mjs`: builds one page folder.
- `template/`: a small worked example that shows every kind of box and every dive block.
- `tsconfig.json`: the engine's type check.

## Where pages live

Each page is a folder `<slug>/` (short kebab-case) in the main checkout's
`.hylla/explain/site/`, which git ignores. It holds `page.json`, `meta.json` and the built
`index.html`, nothing else: no `node_modules`, no images beside code. Remove the page folder when
its card is archived.

## Build a page

From the checkout whose `app/node_modules` is installed:

```sh
cp -R .hylla/explain-kit/template /Users/evanschultz/Developer/hylla/hylla/main/.hylla/explain/site/<slug>
# edit <slug>/page.json and <slug>/meta.json
node .hylla/explain-kit/build.mjs /Users/evanschultz/Developer/hylla/hylla/main/.hylla/explain/site/<slug>
```

The build checks the page's shape (ids, edges, blocks) and names each wrong field. It bundles the
engine with the bundler the app already has (vite's `rolldown`, found through
`app/node_modules/vite`); it installs nothing and writes only `<slug>/index.html`. A few
pages in that folder (the `option-N-…` ones) are tracked by git, so building into one overwrites
its tracked `index.html`. The page fetches nothing (its Content-Security-Policy forbids it) and reports nothing.

Type-check the engine after a change to it:

```sh
./app/node_modules/.bin/tsc -p .hylla/explain-kit/tsconfig.json
```

## Serve the pages

From the main checkout, the developer runs one of these commands:

```sh
bun tools/explain/serve.ts                    # this Mac only
bun tools/explain/serve.ts --lan --tailscale  # other devices too
```

Open one of the addresses the server prints. `/` lists the pages, newest first. New and edited
pages need no restart. See `tools/explain/README.md` for the flags.

## page.json

```text
{
  "title":    string, the page's heading
  "lead":     string, optional: one plain answer line at the top
  "abstract": [string], paragraphs shown first
  "lanes": [                       side by side on a wide screen, stacked on a phone
    { "id": string, unique
      "title": string,
      "caption": string, optional
      "nodes": [                   top to bottom
        { "id": string, unique in the page
          "kind": "step" | "decision" | "diff" | "end" | "note", optional, "step" by default
                  (decision: a diamond for "if a then b"; diff: a difference, marked;
                   end: a stop such as a refusal; note: an open question)
          "label": string, one line on the box
          "hover": { "title": string, optional, "text": string, about two sentences },
          "dive":  [block], optional: what "Go in" shows
        } ] } ],
  "edges": [ { "from": node id, "to": node id, "label": string, optional (such as "yes", "no") } ],
  "deep":  [ { "title": string, "blocks": [block] } ], optional: the deep dive below the map
}

block is one of:
  { "type": "p", "text": string }
  { "type": "code", "paths": [string] }                    a code path list, such as file:line
  { "type": "quote", "text": string, "by": string, optional,
    "card": { "key": string, "title": string }, optional } his words and their card
  { "type": "table", "head": [string], "rows": [[string]] }
  { "type": "list", "items": [string] }
```

In any text, a pair of backticks marks code. Text is never read as HTML.

## meta.json

The index shows `title`, `date` (`YYYY-MM-DD`) and `summary`: one plain sentence of about 120 characters or less that says what the page explains. Keep card names and keys out of the summary. Dated pages come first, newest first; folder names break ties. `card` and `card_title` identify the source in the JSON index, not on the home page. `slug` names the page folder. `form` is optional. The only value the server keeps is `"model"`, for one of the five model pages; it shows in the JSON index only, and the home page lists and orders the page as it does any other. Leaving it out, `null` or any other value means an ordinary page, and the page is still listed.

## The checklist a page passes (card a9360c76)

- It fits 390x844, 844x390, 820x1180, 1180x820 and 1440x900 with no sideways scroll.
- It shows only what is needed first. More comes by hover or click.
- Hover shows a short box with a title and "Go in" after about 100 ms, only for a fine pointer
  (`(hover: hover) and (pointer: fine)`). On touch, the first tap shows the box and the second
  goes in.
- Hover or tap lights the connected edges and dims the rest.
- Back is one step: a fixed Back button, a breadcrumb, and Escape goes up.
- Every panel has a close button, closes on Escape and on a tap outside. A tap outside does not
  act on the page under it.
- Phone text is at least 16 px. Tap targets are at least 44 px. The top-right 64x64 px stays free.
- CSS loads before script. Code is TypeScript.
- Every claim names its source: file:line, or a card link and his quoted words.
- Drive it once in one browser at the sizes above: hover, tap, go in, go back. Keep screenshots
  in your scratchpad and delete them after.
