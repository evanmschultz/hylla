# Which call survives a change?

Open this directory’s `index.html` directly to preview a lane build. The default explainer server serves `/edges-run/` from the main checkout, not from this lane. No server, installation or network access is needed to play a run.

From this directory run `node build.mjs` and then `node smoke.mjs`. Build inputs: `content.json`, `style.css`, `player.ts`, the license below, the Preact core and JSX factory from the tracked sibling `../option-4-machine/index.html`, and the existing TypeScript compiler under the checkout’s `app/node_modules`. Use the compiler installed from the app’s lockfile; there are no page dependencies to install. The build compiles to a temporary directory and removes it. The artifact includes the runtime and license, not the reference page’s data, hooks, styles, app or switcher.

The static smoke check reads the built page and checks its diagram model against each step’s two states. It also invokes the built player’s handlers on its Preact nodes, capturing render requests to check the step controls and navigation without a DOM. It does not open a browser, judge layout or exercise input devices. It does not run ingest. `node check-content.mjs` is a separate content graph check.

## Check the served lane page

From this directory, run `bun "$(git rev-parse --git-common-dir)/main/tools/explain/serve.ts" --root "$(pwd)/.." --port 0` in a terminal. Use the printed loopback origin, including its port, with `node check-desktop.cjs http://127.0.0.1:PORT` and `node check-phone.cjs http://127.0.0.1:PORT`. These headless checks use the lane artifact with the server’s Appearance control. Stop this temporary server with Ctrl-C.

## Preact license

The MIT License (MIT)

Copyright (c) 2015-present Jason Miller

Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated documentation files (the "Software"), to deal in the Software without restriction, including without limitation the rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and to permit persons to whom the Software is furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.
