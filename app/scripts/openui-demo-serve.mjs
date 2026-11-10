// DEMO-only: serves the navigation demo (openui-demo.html) for a Preview tab.
//
// Usage: node scripts/openui-demo-serve.mjs [port], from app/ or anywhere.
//
// Vite forwards a page's unhandled errors to its server, where a stack frame
// with no file throws and ends the process, so one stray page error would take
// the demo away from the person using it. The forwarding stays off here.

import path from "node:path";
import { fileURLToPath } from "node:url";
import { createServer } from "vite";

const appDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
// The React compiler's Babel preset resolves its plugin from the working
// folder, so the server must run from `app/` as `pnpm dev` does.
process.chdir(appDir);
// The build that carries the in-app helper, so its launcher and window draw.
process.env.VITE_HYLLA_AI_CHAT = "on";

const port = Number(process.argv[2] ?? 1497);
const server = await createServer({
  root: appDir,
  configFile: path.join(appDir, "vite.config.ts"),
  server: { port, strictPort: true, forwardConsole: false },
});
await server.listen();
server.printUrls();
