# Hylla storage explainers: the site

One folder that holds the five options and a shared menu.

- `index.html`: the landing page; it names the five options and links to each.
- `switcher.js`: the shared menu (plain JavaScript, no dependency). Each option page loads it with
  `<script defer src="../switcher.js"></script>`. The round button sits in the top right corner and
  links to the same node (`#<node id>`) in the other options. Its styles live in a closed shadow root.
- `option-1-learn/` … `option-5-wild/`: each holds one self-contained `index.html`, copied from that
  option's `dist/index.html`.

## Serve it

```sh
python3 -m http.server 8765 --directory /Users/evanschultz/Developer/hylla/hylla/main/.hylla/explain/site
```

Then open http://localhost:8765/. Opening `index.html` from a `file://` address works too.

## Rebuild one option and copy it in

```sh
cd /Users/evanschultz/Developer/hylla/hylla/main/.hylla/explain/option-2-atlas   # or another option
pnpm install --ignore-workspace
pnpm build
cp dist/index.html ../site/option-2-atlas/index.html
```

The built page must keep the line `<script defer src="../switcher.js"></script>` before `</body>`,
and its top right corner (64 by 64 px) free for the menu button.
