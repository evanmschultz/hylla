// DEMO-only capture of the navigation demo (openui-demo.html). Starts the
// app's own Vite dev server, opens each shot in headless WebKit at a fixed
// viewport, and writes PNGs plus a manifest. The pictures are viewport
// mockups: a browser viewport is not a device, and safe areas are simulated
// padding, so the manifest says so beside every file.
//
// Usage: node scripts/openui-demo-capture.mjs <output dir> [shot filter]

import { mkdir, writeFile } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { webkit } from "@playwright/test";
import { createServer } from "vite";

const appDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const out = process.argv[2] && path.resolve(process.argv[2]);
if (!out) throw new Error("usage: openui-demo-capture.mjs <output dir> [filter]");
const filter = process.argv[3] ?? "";
// The React compiler's Babel preset resolves its plugin from the working
// folder, so the server must run from `app/` as `pnpm dev` does.
process.chdir(appDir);
// The build that carries the in-app helper, so its launcher and window draw.
process.env.VITE_HYLLA_AI_CHAT = "on";
const port = Number(process.env.OPENUI_DEMO_PORT ?? 1497);

const DEVICES = {
  "desktop-landscape": { device: "desktop", orient: "landscape", w: 1440, h: 900, scale: 2, touch: false },
  "iphone-portrait": { device: "iphone", orient: "portrait", w: 402, h: 874, scale: 3, touch: true },
  "ipad-portrait": { device: "ipad", orient: "portrait", w: 834, h: 1210, scale: 2, touch: true },
  "ipad-compact": { device: "ipad", orient: "compact", w: 507, h: 1210, scale: 2, touch: true },
};

const DESKTOP_SHOTS = [
  ["baseline", 5],
  ["picker-open", 1],
  ["picker-closed", 1],
  ["files", 2],
  ["source-control", 2],
  ["spaces", 2],
  ["before-pin", 3],
  ["after-pin", 3],
  ["board-setting", 4],
  ["cross-link", 4],
  ["openui-intent", 6],
  ["helper-closed", 7],
  ["helper-open", 7],
  ["appearance-applied", 7],
];
const TOUCH_SHOTS = {
  "iphone-portrait": ["picker-open", "picker-closed", "drawer-shut"],
  "ipad-portrait": ["picker-open", "picker-closed"],
  "ipad-compact": ["picker-open", "picker-closed"],
};

const MATRIX = [
  ...DESKTOP_SHOTS.map(([shot]) => ({ d: "desktop-landscape", shot })),
  ...Object.entries(TOUCH_SHOTS).flatMap(([d, shots]) => shots.map((shot) => ({ d, shot }))),
].filter((m) => `${m.d}/${m.shot}`.includes(filter));

await mkdir(out, { recursive: true });
const server = await createServer({
  root: appDir,
  configFile: path.join(appDir, "vite.config.ts"),
  server: { port, strictPort: true, forwardConsole: false },
  logLevel: "warn",
});
await server.listen();
const browser = await webkit.launch();
const manifest = {
  generator: "app/scripts/openui-demo-capture.mjs",
  engine: `webkit ${browser.version()}`,
  note: "Playwright WebKit viewport mockups of the current app components on synthetic data; safe areas are simulated CSS padding; not native captures.",
  images: [],
};

try {
  for (const item of MATRIX) {
    const dev = DEVICES[item.d];
    const context = await browser.newContext({
      viewport: { width: dev.w, height: dev.h },
      deviceScaleFactor: dev.scale,
      hasTouch: dev.touch,
      colorScheme: "dark",
    });
    const page = await context.newPage();
    const errors = [];
    page.on("pageerror", (e) => errors.push(`pageerror: ${e}`));
    page.on("console", (m) => {
      if (m.type() === "error") errors.push(`console: ${m.text()}`);
    });
    const params = new URLSearchParams({ device: dev.device, orient: dev.orient, shot: item.shot });
    await page.goto(`http://localhost:${port}/openui-demo.html?${params}`);
    await page.waitForSelector("[data-demo-ready]", { timeout: 60_000 });
    await page.evaluate(() => document.fonts.ready);
    // The board and the panels read their data after they mount.
    await page.waitForTimeout(2500);
    if (item.shot === "cross-link") {
      await page.getByText("Drawer picker wording").first().click();
      await page.waitForTimeout(1200);
    }
    // Park the pointer where it hovers nothing.
    await page.mouse.move(dev.w / 2, 2);
    await page.waitForTimeout(400);
    const point = item.d === "desktop-landscape" ? DESKTOP_SHOTS.find(([s]) => s === item.shot)[1] : 1;
    const [device, orient] = item.d.split("-");
    const state = await page.evaluate(() =>
      document.querySelector("[data-demo-label] p")?.textContent?.split(" · ")[2] ?? "",
    );
    // The sentence no longer fits on the picture's narrow label, so each file
    // keeps it here. The cross-link click is no act on the demo's own state.
    const says = await page.evaluate(() =>
      document.querySelector("[data-demo-label]")?.getAttribute("data-shot-says") ?? "",
    );
    const file = path.join(out, `rev3-P${point}-${state}-${device}-${orient}-DEMO.png`);
    await page.screenshot({ path: file });
    const unknown = await page.evaluate(() => window.__demoUnknown ?? []);
    manifest.images.push({
      file,
      point,
      shot: item.shot,
      state,
      says,
      device,
      orientation: orient,
      viewport: `${dev.w}x${dev.h}`,
      deviceScaleFactor: dev.scale,
      unansweredCommands: unknown,
      errors,
    });
    console.log(`${path.basename(file)} errors=${errors.length} unanswered=${unknown.join(",")}`);
    for (const e of errors.slice(0, 6)) console.log(`  ${e.slice(0, 300)}`);
    await context.close();
  }
} finally {
  await browser.close();
  await server.close();
}

await writeFile(path.join(out, "manifest.json"), `${JSON.stringify(manifest, null, 2)}\n`);
console.log(`OPENUI_DEMO: ${manifest.images.length} images`);
