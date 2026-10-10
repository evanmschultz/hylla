import { randomUUID } from "node:crypto";
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import {
  FakeDisk,
  type FakeEntry,
  MISSING_FOLDER,
} from "../../src/modules/explorer/fsBoundary.test-support";
import {
  type SearchMatch,
  searchPattern,
} from "../../src/modules/explorer/lib/searchMatch";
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
 * tests answer the file commands (`fsBoundary.test-support.ts`), moves
 * included, exactly as the desktop's real commands answer the same calls.
 *
 * The gate runs this file through `src-tauri/tests/real_app_files.rs`, on an
 * app it starts for the run.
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

/**
 * The tree the search cases ask of: names that fuzzy and consecutive matching
 * tell apart, a capital that smart case reads, and a music library the
 * desktop's declaration guards, holding a file a search must never reach.
 */
const SEARCH_TREE: Record<string, FakeEntry[]> = {
  "": [
    { name: "deep", kind: "dir" },
    { name: "Songs.musiclibrary", kind: "dir", protected: true },
    { name: "a_b_c.txt", kind: "file" },
    { name: "abc.txt", kind: "file" },
    { name: "cab.txt", kind: "file" },
    { name: "Readme.md", kind: "file" },
  ],
  "/deep": [{ name: "abc-notes.md", kind: "file" }],
  "/Songs.musiclibrary": [{ name: "abc.txt", kind: "file" }],
};

/**
 * Every piece of text the window draws: its size, its weight, the role its
 * own class names and the role it sits under (DL-598). What the terminal and
 * the editor draw is their renderers', read by their own cases.
 */
const MEASURE = `const ROLE = /^text-(small|body|label|section|panel|page)!?$/;
  const own = (el) => {
    for (const c of (el.getAttribute("class") || "").split(/\\s+/)) {
      const m = ROLE.exec(c);
      if (m) return m[1];
    }
    return null;
  };
  const role = (el) => {
    for (let at = el; at; at = at.parentElement) {
      const r = own(at);
      if (r) return r;
    }
    return null;
  };
  const text = [];
  for (const el of document.body.querySelectorAll("*")) {
    if (el.closest(".xterm, .cm-editor")) continue;
    if (el.getClientRects().length === 0) continue;
    const words = [...el.childNodes]
      .filter((n) => n.nodeType === Node.TEXT_NODE)
      .map((n) => n.textContent.trim())
      .join(" ")
      .trim();
    if (!words) continue;
    const cs = getComputedStyle(el);
    // Never drawn: the terminal's cell measure, read by its own check.
    if (cs.visibility === "hidden") continue;
    text.push({
      words: words.slice(0, 40),
      px: parseFloat(cs.fontSize),
      weight: parseFloat(cs.fontWeight),
      own: own(el),
      role: role(el),
      tree: el.closest('[role="tree"]') !== null,
    });
  }
  return { text };`;

function makeTree(
  root: string,
  tree: Record<string, FakeEntry[]> = TREE,
): void {
  for (const [folder, entries] of Object.entries(tree)) {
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
    // WebKit paints a window behind others late or not at all, and a
    // screenshot then shows an earlier state than the DOM just asserted on:
    // measured one step behind. Two frames painted means the pixels are now.
    const painted = await wd.runAsync<boolean>(
      `const done = arguments[arguments.length - 1];
       requestAnimationFrame(() => requestAnimationFrame(() => done(true)));
       setTimeout(() => done(false), 3000);`,
    );
    if (!painted) {
      throw new Error(
        `${name}: the window is not painting, so a screenshot would show a stale frame`,
      );
    }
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

  describe("moving, as the phone's tests answer it", () => {
    /** A tree of its own: every case moves things in it. */
    const MOVE_TREE: Record<string, FakeEntry[]> = {
      "": [
        { name: "info", kind: "dir" },
        { name: "lanes", kind: "dir" },
        { name: "readme.md", kind: "file" },
      ],
      "/info": [],
      "/lanes": [
        { name: "sub", kind: "dir" },
        { name: "a.txt", kind: "file" },
      ],
      "/lanes/sub": [{ name: "b.txt", kind: "file" }],
    };
    let mroot = "";
    let disk: FakeDisk;
    beforeAll(() => {
      mroot = path.join(HOME as string, `move-${randomUUID().slice(0, 8)}`);
      makeTree(mroot, MOVE_TREE);
      disk = new FakeDisk(
        Object.fromEntries(
          Object.entries(MOVE_TREE).map(([folder, entries]) => [
            `${mroot}${folder}`,
            entries.map((e) => ({ ...e })),
          ]),
        ),
      );
    });
    afterAll(() => {
      if (mroot) rmSync(mroot, { recursive: true, force: true });
    });

    /** `fs_rename` on the desktop and on the fake: both must answer alike. */
    async function rename(from: string, to: string) {
      const args = { from, to, workspace: { kind: "local" } };
      const real = await wd.invoke("fs_rename", args);
      let assumed: { ok: unknown } | { err: unknown };
      try {
        disk.rename(from, to);
        assumed = { ok: null };
      } catch (err) {
        assumed = { err };
      }
      expect(real, `${from} -> ${to}`).toEqual(assumed);
    }

    /** Every folder the fake holds lists the same on the desktop. */
    async function sameTree() {
      const drawn = (rows: Record<string, unknown>[]) =>
        rows
          .map((r) => ({ name: r.name, kind: r.kind }))
          .sort((a, b) => String(a.name).localeCompare(String(b.name)));
      for (const folder of Object.keys(disk.folders)) {
        const args = {
          path: folder,
          showHidden: false,
          gitDecorations: false,
          workspace: { kind: "local" },
        };
        const real = (await wd.invoke("fs_read_dir", args)) as {
          ok: Record<string, unknown>[];
        };
        expect(real, folder).toHaveProperty("ok");
        expect(drawn(real.ok), folder).toEqual(
          drawn(disk.handle("fs_read_dir", args) as Record<string, unknown>[]),
        );
      }
    }

    it("moves a folder with everything in it, and back, as the fake does", async () => {
      await rename(`${mroot}/lanes`, `${mroot}/info/lanes`);
      expect(existsSync(`${mroot}/info/lanes/sub/b.txt`)).toBe(true);
      await sameTree();
      await rename(`${mroot}/info/lanes`, `${mroot}/lanes`);
      expect(existsSync(`${mroot}/lanes/sub/b.txt`)).toBe(true);
      await sameTree();
    });

    it("refuses a move from a place that is gone, in the fake's words", async () => {
      await rename(`${mroot}/gone`, `${mroot}/info/gone`);
      await sameTree();
    });

    it("refuses a move onto a name that is taken, in the fake's words", async () => {
      writeFileSync(path.join(mroot, "info", "readme.md"), "taken\n");
      disk.folders[`${mroot}/info`].push({ name: "readme.md", kind: "file" });
      try {
        await rename(`${mroot}/readme.md`, `${mroot}/info/readme.md`);
        expect(
          readFileSync(path.join(mroot, "info", "readme.md"), "utf8"),
        ).toBe("taken\n");
        await sameTree();
      } finally {
        rmSync(path.join(mroot, "info", "readme.md"));
        disk.folders[`${mroot}/info`] = disk.folders[`${mroot}/info`].filter(
          (e) => e.name !== "readme.md",
        );
      }
    });

    it("says what a path is, and that a gone one is gone, as the fake does", async () => {
      const keys = (o: unknown) => Object.keys(o as object).sort();
      for (const at of [`${mroot}/lanes`, `${mroot}/readme.md`]) {
        const args = { path: at, workspace: { kind: "local" } };
        const real = (await wd.invoke("fs_stat", args)) as {
          ok: Record<string, unknown>;
        };
        const assumed = disk.handle("fs_stat", args) as Record<string, unknown>;
        expect(keys(real.ok), at).toEqual(keys(assumed));
        expect({ kind: real.ok.kind, is_dir: real.ok.is_dir }, at).toEqual({
          kind: assumed.kind,
          is_dir: assumed.is_dir,
        });
      }
      const gone = { path: `${mroot}/gone`, workspace: { kind: "local" } };
      let assumed: unknown;
      try {
        disk.handle("fs_stat", gone);
      } catch (err) {
        assumed = err;
      }
      expect(await wd.invoke("fs_stat", gone)).toEqual({ err: assumed });
    });
  });

  describe("search, as the phone's tests answer it", () => {
    let sroot = "";
    const sfake = () =>
      new FakeDisk(
        Object.fromEntries(
          Object.entries(SEARCH_TREE).map(([folder, entries]) => [
            `${sroot}${folder}`,
            entries,
          ]),
        ),
      );
    beforeAll(() => {
      sroot = path.join(HOME as string, `search-${randomUUID().slice(0, 8)}`);
      makeTree(sroot, SEARCH_TREE);
    });
    afterAll(() => {
      if (sroot) rmSync(sroot, { recursive: true, force: true });
    });

    type Reply = {
      hits: {
        path: string;
        rel: string;
        name: string;
        is_dir: boolean;
        score?: number;
      }[];
      total: number;
      truncated: boolean;
      scan_limit: number;
      skipped_protected: string[];
    };
    /** Everything but the order and score: the ranking is the desktop's alone. */
    const unranked = (r: Reply) => ({
      ...r,
      hits: [...r.hits]
        .map(({ score: _score, ...hit }) => hit)
        .sort((a, b) => a.rel.localeCompare(b.rel)),
    });
    const ask = (query: string, page: { limit?: number; offset?: number }) => ({
      root: sroot,
      query,
      ...page,
      showHidden: false,
      workspace: { kind: "local" },
    });

    // What the phone sends for each typed word in each way of matching, and
    // which files the reader then sees: the case is the contract, the names
    // its control (a fake and a desktop that both found nothing would agree).
    const CASES: [string, SearchMatch, string[]][] = [
      ["abc", "fuzzy", ["a_b_c.txt", "abc.txt", "deep/abc-notes.md"]],
      ["abc", "consecutive", ["abc.txt", "deep/abc-notes.md"]],
      ["b_c", "consecutive", ["a_b_c.txt"]],
      ["abc txt", "consecutive", ["abc.txt"]],
      ["rdm", "fuzzy", ["Readme.md"]],
      ["rdm", "consecutive", []],
      ["readme", "fuzzy", ["Readme.md"]],
      ["README", "fuzzy", []],
    ];
    it.each(
      CASES,
    )("%s, %s, finds what the tests assume", async (typed, match, files) => {
      const args = ask(searchPattern(typed, match), {});
      const real = await wd.invoke("fs_search", args);
      expect(real, JSON.stringify(args)).toHaveProperty("ok");
      const got = unranked((real as { ok: Reply }).ok);
      expect(got.hits.filter((h) => !h.is_dir).map((h) => h.rel)).toEqual(
        files,
      );
      expect(got).toEqual(unranked(sfake().handle("fs_search", args) as Reply));
      // The guarded library is reported, never walked.
      expect(got.skipped_protected).toEqual([`${sroot}/Songs.musiclibrary`]);
    });

    it("pages through one ranked list, every match reachable", async () => {
      const query = searchPattern("t", "fuzzy");
      const all = (
        (await wd.invoke("fs_search", ask(query, {}))) as { ok: Reply }
      ).ok;
      expect(all.total).toBe(all.hits.length);
      expect(all.total).toBeGreaterThan(3);
      const pages: Reply[] = [];
      for (let offset = 0; offset < all.total; offset += 2) {
        pages.push(
          (
            (await wd.invoke(
              "fs_search",
              ask(query, { limit: 2, offset }),
            )) as {
              ok: Reply;
            }
          ).ok,
        );
      }
      expect(pages.map((p) => p.total)).toEqual(pages.map(() => all.total));
      expect(pages.flatMap((p) => p.hits)).toEqual(all.hits);
      // The fake pages the same: as many per page, the same total.
      const fake = sfake();
      for (const [i, p] of pages.entries()) {
        const f = fake.handle(
          "fs_search",
          ask(query, { limit: 2, offset: i * 2 }),
        ) as Reply;
        expect({ n: f.hits.length, total: f.total }).toEqual({
          n: p.hits.length,
          total: p.total,
        });
      }
    });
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

  it("names a link as a link, and a click on one to a folder opens it", async () => {
    const links = path.join(root, "links");
    mkdirSync(links, { recursive: true });
    symlinkSync(path.join(root, "src"), path.join(links, "to-src"));
    symlinkSync(path.join(root, "README.md"), path.join(links, "to-readme"));
    const disk = new FakeDisk({
      [links]: [
        { name: "to-readme", kind: "symlink", to: "file" },
        { name: "to-src", kind: "symlink", to: "dir" },
      ],
    });
    const list = {
      path: links,
      showHidden: false,
      gitDecorations: false,
      workspace: { kind: "local" },
    };
    const drawn = (rows: Record<string, unknown>[]) =>
      rows.map((r) => ({ name: r.name, kind: r.kind, protected: r.protected }));
    const real = (await wd.invoke("fs_read_dir", list)) as {
      ok: Record<string, unknown>[];
    };
    expect(drawn(real.ok)).toEqual(
      drawn(disk.handle("fs_read_dir", list) as Record<string, unknown>[]),
    );
    for (const name of ["to-src", "to-readme"]) {
      const stat = { path: `${links}/${name}`, workspace: { kind: "local" } };
      const got = (await wd.invoke("fs_stat", stat)) as {
        ok: Record<string, unknown>;
      };
      const assumed = disk.handle("fs_stat", stat) as Record<string, unknown>;
      expect({ kind: got.ok.kind, is_dir: got.ok.is_dir }, name).toEqual({
        kind: assumed.kind,
        is_dir: assumed.is_dir,
      });
    }

    const attr = (p: string, name: string) =>
      wd.run<string | null>(
        "return document.querySelector(arguments[0])?.getAttribute(arguments[1]) ?? null",
        TREE_ROW(p),
        name,
      );
    const top = await wd.until("this run's folder in the file list", () =>
      wd.find(TREE_ROW(root)),
    );
    await wd.click(top);
    try {
      await wd.click(
        await wd.until("the links folder", () => wd.find(TREE_ROW(links))),
      );
      const link = await wd.until("the link to a folder", () =>
        wd.find(TREE_ROW(`${links}/to-src`)),
      );
      expect(await attr(`${links}/to-src`, "aria-label")).toBe("to-src, link");
      expect(await attr(`${links}/to-src`, "aria-expanded")).toBeNull();
      await shot("desktop-tree-link-closed");
      await wd.click(link);
      await wd.until("the folder the link leads to, open beneath it", () =>
        wd.find(TREE_ROW(`${links}/to-src/app`)),
      );
      expect(await attr(`${links}/to-src`, "aria-expanded")).toBe("true");
      await shot("desktop-tree-link-open");
    } finally {
      await wd.click(top);
      rmSync(links, { recursive: true, force: true });
    }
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

  /**
   * A MOUSE DRAG ON THE DESKTOP'S TREE, made by AppKit's own mouse events
   * (`wdio_native.rs`), so WebKit makes the pointer events a person's hand
   * makes: a file moves at once and offers Undo; a folder asks first, naming
   * both places broken only between folder names.
   */
  describe("a mouse drag on the desktop's tree", () => {
    // Outside the HOME the tree shows, so AppKit's reports never appear in
    // the list being dragged in.
    let reports = "";
    const report = () =>
      path.join(reports, `native-${randomUUID().slice(0, 8)}.json`);
    afterAll(() => {
      if (reports) rmSync(reports, { recursive: true, force: true });
    });

    /** Opens `p`'s folder in place unless it is open already. */
    async function openFolder(p: string): Promise<void> {
      const row = await wd.until(`the row for ${p}`, () =>
        wd.find(TREE_ROW(p)),
      );
      const open = await wd.run<string | null>(
        "return document.querySelector(arguments[0])?.getAttribute('aria-expanded') ?? null",
        TREE_ROW(p),
      );
      if (open !== "true") await wd.click(row);
    }

    /** The centre of a row, in the page's CSS pixels. */
    const centre = (p: string) =>
      wd.until(`the row for ${p}`, () =>
        wd.run<{ x: number; y: number; dpr: number } | null>(
          `const row = document.querySelector(arguments[0]);
           if (!row) return null;
           const r = row.getBoundingClientRect();
           return { x: r.left + Math.min(40, r.width / 2), y: r.top + r.height / 2,
                    dpr: window.devicePixelRatio };`,
          TREE_ROW(p),
        ),
      );

    /** `from`'s row dragged onto `onto`'s and let go, by the OS's mouse. */
    async function drag(from: string, onto: string): Promise<void> {
      const a = await centre(from);
      const b = await centre(onto);
      const at = (phase: string, x: number, y: number) =>
        wd.nativeInput(report(), {
          kind: "left_mouse",
          phase,
          x,
          y,
          device_pixel_ratio: a.dpr,
        });
      await at("down", a.x, a.y);
      const steps = 8;
      for (let i = 1; i <= steps; i++) {
        await at(
          "drag",
          a.x + ((b.x - a.x) * i) / steps,
          a.y + ((b.y - a.y) * i) / steps,
        );
      }
      await at("up", b.x, b.y);
    }

    const shown = (testid: string) =>
      wd.run<string | null>(
        "return document.querySelector('[data-testid=\"' + arguments[0] + '\"]')?.textContent ?? null",
        testid,
      );
    const button = (name: string, within = "body") =>
      wd.until(`the ${name} button`, () =>
        wd.find(`${within} button[data-move-action="${name}"]`),
      );

    let droot = "";
    beforeAll(() => {
      reports = mkdtempSync(path.join(tmpdir(), "hylla-native-"));
      droot = path.join(root, `drag-${randomUUID().slice(0, 6)}`);
      mkdirSync(path.join(droot, "box"), { recursive: true });
      mkdirSync(path.join(droot, "crate", "inner"), { recursive: true });
      writeFileSync(path.join(droot, "note.txt"), "note\n");
    });

    /** Long enough for the dialog's fade to finish. */
    const settle = () => new Promise((r) => setTimeout(r, 500));

    /** Folds this run's folder again, so the next case finds it as it was. */
    async function foldRoot(): Promise<void> {
      const open = await wd.run<string | null>(
        "return document.querySelector(arguments[0])?.getAttribute('aria-expanded') ?? null",
        TREE_ROW(root),
      );
      if (open === "true")
        await wd.click((await wd.find(TREE_ROW(root))) as string);
    }

    it("a file moves at once and Undo puts it back", async () => {
      await openFolder(root);
      try {
        await openFolder(droot);
        await drag(`${droot}/note.txt`, `${droot}/box`);
        await wd.until("the file in its new folder", async () =>
          existsSync(path.join(droot, "box", "note.txt")) ? true : null,
        );
        // Said once the move has answered, which is after the disk changed.
        expect(
          await wd.until("the notice of the move", () =>
            shown("explorer-move-to"),
          ),
        ).toMatch(/\/box\/note\.txt$/);
        await shot("desktop-drag-file-moved");
        await wd.click(await button("undo"));
        await wd.until("the file back where it was", async () =>
          existsSync(path.join(droot, "note.txt")) ? true : null,
        );
        expect(existsSync(path.join(droot, "box", "note.txt"))).toBe(false);
      } finally {
        await foldRoot();
      }
    }, 90_000);

    it("a folder asks first, names both places whole, and Undo puts it back", async () => {
      await openFolder(root);
      try {
        await openFolder(droot);
        await drag(`${droot}/crate`, `${droot}/box`);
        const ask = await wd.until("the question", () =>
          wd.run<{ from: string; to: string; breaks: boolean } | null>(
            `const d = document.querySelector('[data-testid="explorer-move-confirm"]');
             if (!d) return null;
             const from = d.querySelector('[data-testid="explorer-move-from"]');
             const to = d.querySelector('[data-testid="explorer-move-to"]');
             // Every folder name sits whole in one unbreakable piece.
             const whole = [...d.querySelectorAll('[data-testid^="explorer-move-"] span.whitespace-nowrap')]
               .every((s) => getComputedStyle(s).whiteSpace === "nowrap");
             return { from: from.textContent, to: to.textContent, breaks: whole };`,
          ),
        );
        expect(ask.from).toMatch(/\/crate$/);
        expect(ask.to).toMatch(/\/box\/crate$/);
        expect(ask.breaks).toBe(true);
        // Nothing moved before the answer.
        expect(existsSync(path.join(droot, "crate", "inner"))).toBe(true);
        // The dialog fades in and out; a picture mid-fade shows two states.
        await settle();
        await shot("desktop-drag-folder-asks");
        await wd.click(await button("move"));
        await wd.until("the folder in its new place", async () =>
          existsSync(path.join(droot, "box", "crate", "inner")) ? true : null,
        );
        await settle();
        await shot("desktop-drag-folder-moved");
        await wd.click(await button("undo"));
        await wd.until("the folder back where it was", async () =>
          existsSync(path.join(droot, "crate", "inner")) ? true : null,
        );
      } finally {
        await foldRoot();
      }
    }, 90_000);
  });

  /**
   * More matches than one page: the list says how many, every one is reachable
   * through Show more, and the guarded folders it skipped are named on a tap.
   * The desktop's own window, its own search, its own walk.
   */
  it("a long search says how many, shows the rest on request, and names what it skipped", async () => {
    const tag = randomUUID().slice(0, 6);
    const dir = path.join(HOME as string, `pages-${tag}`);
    const N = 230;
    mkdirSync(path.join(dir, `Songs-${tag}.musiclibrary`), { recursive: true });
    for (let i = 0; i < N; i++) {
      writeFileSync(
        path.join(dir, `pg${tag}-${String(i).padStart(3, "0")}.txt`),
        "",
      );
    }
    const search = await wd.until("the Search files button", () =>
      wd.find('button[aria-label="Search files"]'),
    );
    await wd.click(search);
    try {
      const field = await wd.until("the search box", () =>
        wd.find('input[placeholder="Search files…"]'),
      );
      await wd.run(
        `const box = arguments[0];
         const set = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set;
         set.call(box, arguments[1]);
         box.dispatchEvent(new Event("input", { bubbles: true }));`,
        { "element-6066-11e4-a52e-4f735466cecf": field },
        `'pg${tag}`,
      );
      const said = () =>
        wd.run<{ hits: number; count: string | null; skipped: string | null }>(
          `const more = document.querySelector('[data-testid="explorer-search-more"]');
           const skipped = document.querySelector('[data-testid="explorer-search-skipped-protected"]');
           return {
             hits: document.querySelectorAll("[data-search-hit]").length,
             count: more ? more.querySelector("span").textContent : null,
             skipped: skipped ? skipped.textContent : null,
           };`,
        );
      const first = await wd.until("the first page", async () => {
        const s = await said();
        return s.hits === 200 ? s : null;
      });
      expect(first.count).toBe(`200 of ${N}`);
      await shot("desktop-search-first-page");
      const more = await wd.until("Show more", () =>
        wd.find('[data-testid="explorer-search-more"] button'),
      );
      await wd.click(more);
      const all = await wd.until("every match", async () => {
        const s = await said();
        return s.hits === N ? s : null;
      });
      expect(all.count).toBeNull();
      // The guarded library is counted, and named on a tap.
      expect(all.skipped).toMatch(/protected folders? skipped$/);
      const detail = await wd.until("the skipped folders' detail", () =>
        wd.find('[data-testid="explorer-search-skipped-protected"]'),
      );
      await wd.click(detail);
      const named = await wd.until("the skipped folder named", () =>
        wd.run<boolean | null>(
          `const b = document.querySelector('[data-testid="explorer-search-skipped-protected"] [data-fold-press]');
           const list = document.getElementById(b.getAttribute("aria-controls"));
           if (!list || !list.textContent.includes(arguments[0])) return null;
           // Opened into view, not below the fold of the long list.
           const r = list.getBoundingClientRect();
           const v = list.closest('[data-slot="scroll-area"]').getBoundingClientRect();
           return r.top >= v.top - 1 && r.bottom <= v.bottom + 1 ? true : null;`,
          `Songs-${tag}.musiclibrary`,
        ),
      );
      expect(named).toBe(true);
      await shot("desktop-search-all-and-skipped");
    } finally {
      await wd.click(search);
      rmSync(dir, { recursive: true, force: true });
    }
  }, 90_000);

  /**
   * ONE SET OF TEXT ROLES ON THE DESKTOP'S OWN WINDOW (DL-598): every piece of
   * text is a share of the global base in whole px, a role is one size
   * wherever it is used, bold is a weight and never a size, and a file-tree
   * row is never bold. Read off the real window at three bases and two
   * weights, through the same saved settings and change event the Settings
   * window uses.
   */
  it("every text is a role of the base, the same everywhere, and bold is weight only", async () => {
    const KEYS = [
      "fontSize",
      "codeFontWeight",
      "codeFontBoldWeight",
      "surfaceFontSizes",
    ] as const;
    const before: Record<string, unknown> = {};
    for (const key of KEYS) {
      const got = await wd.invoke("hylla_app_store_get", {
        store: "settings",
        key,
      });
      before[key] = "ok" in got ? got.ok : null;
    }
    // What a window reads for a key nobody saved (`DEFAULT_PREFERENCES`).
    const SHIPPED: Record<string, unknown> = {
      fontSize: 12,
      codeFontWeight: "normal",
      codeFontBoldWeight: "auto",
      surfaceFontSizes: {},
    };
    const save = async (key: string, value: unknown) => {
      const done =
        value === null
          ? await wd.invoke("hylla_app_store_delete", {
              store: "settings",
              key,
            })
          : await wd.invoke("hylla_app_store_set", {
              store: "settings",
              key,
              value,
            });
      expect(done, `${key} saved`).toHaveProperty("ok");
      await wd.invoke("plugin:event|emit", {
        event: "hylla://prefs-changed",
        payload: { key, value: value ?? SHIPPED[key] },
      });
    };
    await wd.until("a row in the file list", () =>
      wd.find('[role="tree"] [data-fs-path]'),
    );
    /** Runs `command` from the palette, as a person does (`terminals.test.ts`). */
    const palette = async (command: string) => {
      await wd.click(
        await wd.until("the palette button", async () =>
          (await wd.run<boolean>(
            `const b = [...document.querySelectorAll("button")].find((b) =>
               (b.getAttribute("aria-label") || b.title || b.textContent.trim()) === "Command palette");
             b?.setAttribute("data-realapp-palette", "");
             return b !== undefined;`,
          ))
            ? wd.find("[data-realapp-palette]")
            : null,
        ),
      );
      const box = await wd.until("the palette", () =>
        wd.find('input[placeholder^="Type a command"]'),
      );
      await wd.type(box, command);
      await wd.until(`"${command}" in the palette`, async () =>
        (await wd.run<boolean>(
          `return [...document.querySelectorAll('[role="option"]')]
             .some((o) => (o.textContent ?? "").includes(arguments[0]));`,
          command,
        ))
          ? true
          : null,
      );
      await wd.press("");
    };
    // A terminal to read: a fresh app opens on Home, with none.
    if ((await wd.find(".xterm")) === null) await palette("New terminal");
    await wd.until("a terminal measuring its cell", () =>
      wd.find("[data-hylla-char-measure], .xterm-char-measure-element"),
    );
    const RATIOS = {
      small: 0.9,
      body: 1,
      label: 1,
      section: 1.15,
      panel: 1.3,
      page: 1.5,
    };
    try {
      // Every surface follows the base until the last step gives one its own.
      await save("surfaceFontSizes", {});
      for (const [base, weight, normal, bold] of [
        [11, "300", 300, 600],
        [11, "normal", 400, 700],
        [12, "300", 300, 600],
        [12, "normal", 400, 700],
        [16, "300", 300, 600],
        [16, "normal", 400, 700],
      ] as const) {
        await save("fontSize", base);
        await save("codeFontWeight", weight);
        await save("codeFontBoldWeight", "auto");
        await wd.until(
          `the window at ${base} px, weight ${weight}`,
          async () =>
            (await wd.run<boolean>(
              `const s = getComputedStyle(document.documentElement);
             return s.getPropertyValue("--fs-body").trim() === arguments[0] &&
               s.getPropertyValue("--weight-normal").trim() === arguments[1];`,
              `${base}px`,
              String(normal),
            ))
              ? true
              : null,
        );
        const measure = () =>
          wd.run<{
            text: {
              words: string;
              px: number;
              weight: number;
              own: string | null;
              role: string | null;
              tree: boolean;
            }[];
          }>(MEASURE);
        // Tabs animate their text's properties: read once no transition runs.
        await wd.until(
          `the text settled at ${base} px, weight ${weight}`,
          async () =>
            (await wd.run<number>(
              `return document.getAnimations()
                 .filter((a) => a instanceof CSSTransition && a.playState === "running")
                 .length;`,
            )) === 0
              ? true
              : null,
        );
        const drawn = await measure();
        const size = (r: keyof typeof RATIOS) => Math.round(base * RATIOS[r]);
        const allowed = Object.keys(RATIOS).map((r) =>
          size(r as keyof typeof RATIOS),
        );
        const at = `base ${base}, weight ${weight}`;
        // The window's chrome, a tab and the tree, at least: a read that
        // found nothing would pass every check below.
        expect(drawn.text.length, at).toBeGreaterThan(5);
        // R1: every size is one of the roles of the base.
        expect(
          drawn.text.filter((t) => !allowed.includes(t.px)),
          `${at}: sizes off the roles ${allowed}`,
        ).toEqual([]);
        // R2: a role is one size wherever its class is set.
        expect(
          drawn.text.filter(
            (t) =>
              t.own !== null && t.px !== size(t.own as keyof typeof RATIOS),
          ),
          `${at}: a role drawn at another size`,
        ).toEqual([]);
        // R3: two weights only, and bold text is its role's size.
        expect(
          drawn.text.filter((t) => t.weight !== normal && t.weight !== bold),
          `${at}: weights other than ${normal} and ${bold}`,
        ).toEqual([]);
        expect(
          drawn.text.filter(
            (t) =>
              t.weight === bold &&
              t.role !== null &&
              t.px !== size(t.role as keyof typeof RATIOS),
          ),
          `${at}: bold text larger than its role`,
        ).toEqual([]);
        // R4: a file-tree row is body text, never bold.
        const tree = drawn.text.filter((t) => t.tree);
        expect(tree.length, `${at}: tree rows read`).toBeGreaterThan(0);
        expect(
          tree.filter((t) => t.weight !== normal || t.px !== size("body")),
          `${at}: tree rows`,
        ).toEqual([]);
        // R5: the terminal draws at the base while it follows General. Its
        // cell is measured from a span set to the size xterm draws at
        // (`charMeasure.ts`), and xterm's own measure element beside it.
        const terminal = await wd.run<number[]>(
          `return [...document.querySelectorAll("[data-hylla-char-measure], .xterm-char-measure-element")]
             .map((el) => parseFloat(getComputedStyle(el).fontSize));`,
        );
        expect(terminal, `${at}: terminal size`).not.toEqual([]);
        expect(
          terminal.filter((px) => px !== base),
          `${at}: terminal size`,
        ).toEqual([]);
        await shot(`desktop-roles-${base}-${weight}`);
      }

      // R6: a surface given its own size draws every text in it from that
      // size, text that names no role included, while the rest of the window
      // keeps the base. The board panel holds such text, so it is opened.
      if ((await wd.find('[data-font-surface="board"]')) === null)
        await palette("Open the board");
      await wd.until("the board drawn", () =>
        wd.find('[data-font-surface="board"] [data-column-label]'),
      );
      await save("fontSize", 11);
      await save("surfaceFontSizes", { sidebar: 16, board: 14 });
      await wd.until("the sidebar at its own 16 px", async () =>
        (await wd.run<boolean>(
          `const row = document.querySelector('[role="tree"] [data-fs-path]');
           return row !== null && getComputedStyle(row).fontSize === "16px";`,
        ))
          ? true
          : null,
      );
      await wd.until("the text settled with the sidebar at 16 px", async () =>
        (await wd.run<number>(
          `return document.getAnimations()
             .filter((a) => a instanceof CSSTransition && a.playState === "running")
             .length;`,
        )) === 0
          ? true
          : null,
      );
      const by = await wd.run<Record<string, number[]>>(
        `const by = {};
         for (const el of document.body.querySelectorAll("*")) {
           if (el.closest(".xterm, .cm-editor")) continue;
           if (el.getClientRects().length === 0) continue;
           const cs = getComputedStyle(el);
           if (cs.visibility === "hidden") continue;
           const own = [...el.childNodes].some(
             (n) => n.nodeType === Node.TEXT_NODE && n.textContent.trim(),
           );
           if (!own) continue;
           const at = el.closest("[data-font-surface]");
           const key = at ? at.getAttribute("data-font-surface") : "window";
           const px = parseFloat(cs.fontSize);
           by[key] = [...new Set([...(by[key] ?? []), px])].sort((a, b) => a - b);
         }
         return by;`,
      );
      const rolesOf = (b: number) =>
        Object.values(RATIOS).map((r) => Math.round(b * r));
      const off = (key: string, b: number) =>
        (by[key] ?? []).filter((px) => !rolesOf(b).includes(px));
      expect(
        {
          sidebarRead: (by.sidebar ?? []).length > 0,
          boardRead: (by.board ?? []).length > 0,
          sidebar: off("sidebar", 16),
          board: off("board", 14),
          window: off("window", 11),
        },
        JSON.stringify(by),
      ).toEqual({
        sidebarRead: true,
        boardRead: true,
        sidebar: [],
        board: [],
        window: [],
      });
      await shot("desktop-roles-own-sizes-at-11");
    } finally {
      for (const key of KEYS) await save(key, before[key] ?? null);
    }
  }, 120_000);
});
