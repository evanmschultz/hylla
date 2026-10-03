import { randomUUID } from "node:crypto";
import { existsSync, mkdirSync, rmSync, writeFileSync } from "node:fs";
import path from "node:path";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import {
  FakeDisk,
  type FakeEntry,
  MISSING_FOLDER,
} from "../../src/modules/explorer/fsBoundary.test-support";
import { WebDriver } from "./webdriver";

/**
 * THE FILE LIST ON THE REAL DESKTOP APP, and the real file commands behind
 * the phone's list.
 *
 * Opt-in, as every test that opens a window is: it needs a desktop built with
 * the `wdio` feature and running in the background with its HOME set to a
 * folder this test may write in (`lanes.py app <job> --wdio --env HOME=<dir>`).
 * Without that it reports SKIP.
 *
 *   HYLLA_REALAPP_WEBDRIVER  the app's WebDriver, http://127.0.0.1:<port>
 *   HYLLA_REALAPP_HOME       the app's HOME, which its file list opens on
 *   HYLLA_REALAPP_SHOTS      where screenshots go (optional; read them)
 *
 * The phone's list is keyed to the phone build, which no desktop window runs;
 * it is driven on the paired simulator. What this proves for it: the phone's
 * tests answer the file commands (`fsBoundary.test-support.ts`) exactly as
 * the desktop's real commands answer the same calls.
 */

const WEBDRIVER = process.env.HYLLA_REALAPP_WEBDRIVER;
const HOME = process.env.HYLLA_REALAPP_HOME;
const SHOTS = process.env.HYLLA_REALAPP_SHOTS;
const declared = WEBDRIVER !== undefined && HOME !== undefined;

/** The tree the phone's tests browse, made for real. */
const TREE: Record<string, FakeEntry[]> = {
  "": [
    { name: "docs", kind: "dir" },
    { name: "src", kind: "dir" },
    { name: "README.md", kind: "file" },
  ],
  "/docs": [{ name: "guide.md", kind: "file" }],
  "/src": [
    { name: "app", kind: "dir" },
    { name: "lib", kind: "dir" },
    { name: "main.ts", kind: "file" },
  ],
  "/src/app": [
    { name: "views", kind: "dir" },
    { name: "App.tsx", kind: "file" },
  ],
  "/src/app/views": [{ name: "Home.tsx", kind: "file" }],
  "/src/lib": [],
};

function makeTree(root: string): void {
  for (const [folder, entries] of Object.entries(TREE)) {
    mkdirSync(path.join(root, folder), { recursive: true });
    for (const e of entries) {
      if (e.kind === "file") {
        writeFileSync(path.join(root, folder, e.name), `${e.name}\n`);
      }
    }
  }
}

describe.skipIf(!declared)("the real desktop app's files", () => {
  let wd: WebDriver;
  /** This run's own folder under the app's HOME. */
  let root = "";
  const fake = () =>
    new FakeDisk(
      Object.fromEntries(
        Object.entries(TREE).map(([folder, entries]) => [
          `${root}${folder}`,
          entries,
        ]),
      ),
    );

  async function shot(name: string): Promise<void> {
    if (!SHOTS) return;
    mkdirSync(SHOTS, { recursive: true });
    writeFileSync(path.join(SHOTS, `${name}.png`), await wd.screenshot());
  }

  beforeAll(async () => {
    root = path.join(HOME as string, `explorer-${randomUUID().slice(0, 8)}`);
    makeTree(root);
    wd = await WebDriver.open(WEBDRIVER as string);
    // The window opens before the bundle has run.
    await wd.until("the IPC bridge in the page", async () =>
      (await wd.run<boolean>(
        "return typeof window.__TAURI_INTERNALS__?.invoke === 'function'",
      ))
        ? true
        : null,
    );
  }, 60_000);

  afterAll(async () => {
    await wd?.close();
    if (root) rmSync(root, { recursive: true, force: true });
  });

  it("lists every folder as the phone's tests assume, folders first", async () => {
    const disk = fake();
    for (const folder of Object.keys(TREE)) {
      const args = {
        path: `${root}${folder}`,
        showHidden: false,
        gitDecorations: false,
        workspace: { kind: "local" },
      };
      const real = await wd.invoke("fs_read_dir", args);
      expect(real, folder).toHaveProperty("ok");
      const listed = (real as { ok: Record<string, unknown>[] }).ok;
      const assumed = disk.handle("fs_read_dir", args) as Record<
        string,
        unknown
      >[];
      // Name, kind, order and the flags the list draws from are the same.
      const drawn = (rows: Record<string, unknown>[]) =>
        rows.map((r) => ({
          name: r.name,
          kind: r.kind,
          gitignored: r.gitignored,
          protected: r.protected,
        }));
      expect(drawn(listed), folder).toEqual(drawn(assumed));
      // And no field the tests hand the list is one the desktop lacks.
      for (const [i, row] of listed.entries()) {
        expect(Object.keys(row).sort(), folder).toEqual(
          Object.keys(assumed[i]).sort(),
        );
        expect(typeof row.size).toBe("number");
        expect(typeof row.mtime).toBe("number");
      }
    }
  });

  it("refuses a folder that is gone with the words the tests use", async () => {
    const gone = `${root}/src/app/views`;
    const args = {
      path: gone,
      showHidden: false,
      gitDecorations: false,
      workspace: { kind: "local" },
    };
    rmSync(gone, { recursive: true });
    try {
      expect(await wd.invoke("fs_read_dir", args)).toEqual({
        err: MISSING_FOLDER,
      });
    } finally {
      makeTree(root);
    }
  });

  it("grants and returns a watch lease in the shape the tests answer", async () => {
    const disk = fake();
    const owner = `real-app-${randomUUID()}`;
    const leaseId = randomUUID();
    const add = {
      owner,
      leaseRequests: [
        { requestId: randomUUID(), leaseId, path: `${root}/src` },
      ],
      workspace: { kind: "local" },
    };
    expect(await wd.invoke("fs_watch_add", add)).toEqual({
      ok: disk.handle("fs_watch_add", add),
    });
    const release = {
      owner,
      leaseReleases: [{ leaseId }],
      workspace: { kind: "local" },
    };
    expect(await wd.invoke("fs_watch_remove", release)).toEqual({
      ok: disk.handle("fs_watch_remove", release),
    });
  });

  it("copies dropped files into a folder and answers as the tests do", async () => {
    const disk = fake();
    const outside = path.join(
      HOME as string,
      `drop-${randomUUID().slice(0, 8)}.txt`,
    );
    writeFileSync(outside, "dropped\n");
    try {
      const args = {
        sources: [outside],
        destDir: `${root}/src`,
        workspace: { kind: "local" },
      };
      expect(await wd.invoke("fs_copy", args)).toEqual({
        ok: disk.handle("fs_copy", args),
      });
      expect(existsSync(path.join(root, "src", path.basename(outside)))).toBe(
        true,
      );
    } finally {
      rmSync(outside, { force: true });
      rmSync(path.join(root, "src", path.basename(outside)), { force: true });
    }
  });

  /** The tree the desktop draws, found without its name: phone mode renames it. */
  const TREE_ROW = (p: string) => `[role="tree"] [data-fs-path="${p}"]`;

  it("the desktop's tree shows a new folder, and opens it in place", async () => {
    // Made after the app started: the list hears of it from the real watcher.
    const row = await wd.until("this run's folder in the file list", () =>
      wd.find(TREE_ROW(root)),
    );
    await shot("desktop-tree-0-top");
    const attr = (p: string, name: string) =>
      wd.run<string | null>(
        "return document.querySelector(arguments[0])?.getAttribute(arguments[1]) ?? null",
        TREE_ROW(p),
        name,
      );
    // The in-place check comes first, on the row as found: a tree that opens
    // in place, a closed folder that says so, no way back, desktop row height.
    // Phone mode on the desktop fails here, with every difference shown.
    const shape = () =>
      wd.run<{
        name: string | null;
        expanded: string | null;
        back: number;
        height: number;
        bar: number;
        compose: number;
      }>(
        `const row = document.querySelector(arguments[0]);
         return {
           name: row.closest('[role="tree"]').getAttribute("aria-label"),
           expanded: row.getAttribute("aria-expanded"),
           back: document.querySelectorAll('[data-testid="explorer-back"]').length,
           height: row.getBoundingClientRect().height,
           bar: document.querySelectorAll('[data-testid="keyboard-bar"]').length,
           compose: document.querySelectorAll('[data-testid="terminal-compose-open"]').length,
         };`,
        TREE_ROW(root),
      );
    const inPlace = {
      name: "File explorer",
      back: 0,
      height: 24,
      bar: 0,
      compose: 0,
    };
    expect(await shape()).toEqual({ ...inPlace, expanded: "false" });
    await wd.click(row);
    await wd.until("the folder open beneath itself", async () =>
      (await attr(root, "aria-expanded")) === "true" ? true : null,
    );
    const src = await wd.until("its first child, beneath it", () =>
      wd.find(TREE_ROW(`${root}/src`)),
    );
    expect(await attr(`${root}/src`, "aria-level")).toBe(
      String(Number(await attr(root, "aria-level")) + 1),
    );
    await wd.click(src);
    await wd.until("a grandchild, one level deeper", () =>
      wd.find(TREE_ROW(`${root}/src/app`)),
    );
    // Still in place two levels down: the folder stays on screen, open.
    expect(await shape()).toEqual({ ...inPlace, expanded: "true" });
    await shot("desktop-tree-1-open-in-place");
    // A second click folds it again, in place.
    await wd.click(row);
    await wd.until("the folder folded", async () =>
      (await attr(root, "aria-expanded")) === "false" ? true : null,
    );
  }, 90_000);

  it("a search hit with a long path stays inside the panel, its name whole", async () => {
    const long = `${"a-very-long-folder-name-that-will-not-fit-".repeat(3)}end`;
    const name = `needle-${randomUUID().slice(0, 6)}.txt`;
    mkdirSync(path.join(root, long), { recursive: true });
    writeFileSync(path.join(root, long, name), "found\n");
    const search = await wd.until("the Search files button", () =>
      wd.find('button[aria-label="Search files"]'),
    );
    await wd.click(search);
    try {
      await findLongHit(name);
    } finally {
      // Closed whatever happened, so the next case finds it closed.
      await wd.click(search);
      rmSync(path.join(root, long), { recursive: true, force: true });
    }
  }, 60_000);

  async function findLongHit(name: string): Promise<void> {
    const field = await wd.until("the search box", () =>
      wd.find('input[placeholder="Search files…"]'),
    );
    // Typed as a person types: the box is React's, so set it as an input does.
    await wd.run(
      `const box = arguments[0];
       const set = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set;
       set.call(box, arguments[1]);
       box.dispatchEvent(new Event("input", { bubbles: true }));`,
      { "element-6066-11e4-a52e-4f735466cecf": field },
      name,
    );
    const hit = await wd.until("the hit for the file", () =>
      wd.run<{
        panelRight: number;
        hitRight: number;
        nameWhole: boolean;
        pathCut: boolean;
        pathEllipsis: string;
      } | null>(
        `const hit = [...document.querySelectorAll("button[data-index]")]
           .find((b) => b.textContent.includes(arguments[0]));
         if (!hit) return null;
         const [nameEl, pathEl] = hit.querySelectorAll("span");
         const panel = hit.closest('[data-slot="scroll-area"]');
         return {
           panelRight: Math.round(panel.getBoundingClientRect().right),
           hitRight: Math.round(hit.getBoundingClientRect().right),
           nameWhole: nameEl.scrollWidth <= nameEl.clientWidth,
           pathCut: pathEl.scrollWidth > pathEl.clientWidth,
           pathEllipsis: getComputedStyle(pathEl).textOverflow,
         };`,
        name,
      ),
    );
    await shot("desktop-search-long-path");
    expect(hit.hitRight).toBeLessThanOrEqual(hit.panelRight);
    expect(hit).toMatchObject({
      nameWhole: true,
      pathCut: true,
      pathEllipsis: "ellipsis",
    });
  }

  it("the desktop draws no keyboard bar on a text field", async () => {
    const search = await wd.until("the Search files button", () =>
      wd.find('button[aria-label="Search files"]'),
    );
    await wd.click(search);
    const field = await wd.until("the search box", () =>
      wd.find('input[placeholder="Search files…"]'),
    );
    await wd.click(field);
    expect(
      await wd.run<boolean>(
        "return document.activeElement?.getAttribute('placeholder') === 'Search files…'",
      ),
    ).toBe(true);
    // Long enough for a bar that was coming to have come.
    await new Promise((r) => setTimeout(r, 500));
    const drawn = await wd.run<{ bar: number; height: number }>(
      `return {
         bar: document.querySelectorAll('[data-testid="keyboard-bar"]').length,
         height: document.activeElement.getBoundingClientRect().height,
       };`,
    );
    expect(drawn).toEqual({ bar: 0, height: 28 });
    await shot("desktop-search-no-bar");
    await wd.click(search);
  }, 60_000);
});
