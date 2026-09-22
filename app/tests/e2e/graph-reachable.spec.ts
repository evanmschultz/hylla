import { expect, test } from "@playwright/test";

import { collectBrowserErrors } from "./console-collectors";

/**
 * Every other graph spec navigates straight to `graph.html`, which proves the
 * page renders and proves nothing about a person being able to FIND it. This
 * one starts on the first screen and never calls `goto` on a graph URL: the
 * only navigation is the one a user performs.
 */

const FIRST_SCREEN = "/";

/** The palette entry under test — the desktop's route to the graph. */
const GRAPH_COMMAND = "Open the graph";

const BACKEND = process.env.HYLLA_FE_API_ADDR ?? "127.0.0.1:4952";

/**
 * The terminal shell calls `window.__TAURI_INTERNALS__` unconditionally on
 * mount, so a bare Chromium tab renders an empty `#root` (measured). Install
 * the minimal shell stub `smoke.spec.ts` documents, and — because the stub's
 * mere PRESENCE flips `isTauriRuntime()` and routes the Hylla client onto the
 * `invoke` leg — BRIDGE the graph's `hylla_*` commands onto the devserver's
 * own HTTP routes.
 *
 * This is a TRANSPORT shim, never a data fixture: every byte the graph renders
 * comes from the live backend, and an unmapped `hylla_*` command REJECTS so the
 * bridge can never silently answer `null` for a call it does not implement.
 */
async function installTauriShellBridge(
  page: import("@playwright/test").Page,
): Promise<void> {
  await page.addInitScript((backend: string) => {
    const w = window as unknown as {
      __TAURI_INTERNALS__?: Record<string, unknown>;
      __TAURI_EVENT_PLUGIN_INTERNALS__?: Record<string, unknown>;
    };
    w.__TAURI_INTERNALS__ = w.__TAURI_INTERNALS__ ?? {};
    w.__TAURI_EVENT_PLUGIN_INTERNALS__ =
      w.__TAURI_EVENT_PLUGIN_INTERNALS__ ?? {};
    w.__TAURI_INTERNALS__.metadata = {
      currentWindow: { label: "main" },
      currentWebview: { windowLabel: "main", label: "main" },
    };

    const base = `http://${backend}`;
    const get = async (
      path: string,
      query: Record<string, string | undefined>,
    ) => {
      const url = new URL(path, base);
      for (const [k, v] of Object.entries(query))
        if (v !== undefined) url.searchParams.set(k, v);
      const res = await fetch(url);
      if (!res.ok) throw new Error(`${res.status} ${url.pathname}`);
      return res.json();
    };
    const post = async (path: string, body: unknown) => {
      const res = await fetch(new URL(path, base), {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify(body),
      });
      if (!res.ok) throw new Error(`${res.status} ${path}`);
      return res.json();
    };
    // `scopeToQuery` in src/lib/hylla/client.ts — Corpus and null carry no keys.
    const scopeQuery = (scope: unknown) => {
      const s = scope as { Artifact?: { artifact_id: string; branch: string } };
      return s?.Artifact
        ? { artifact_id: s.Artifact.artifact_id, branch: s.Artifact.branch }
        : {};
    };

    const callbacks = new Map<number, (data: unknown) => unknown>();
    w.__TAURI_INTERNALS__.invoke = async (
      cmd: string,
      args: Record<string, unknown>,
    ) => {
      switch (cmd) {
        case "plugin:store|entries":
        case "plugin:store|keys":
        case "plugin:store|values":
          return [];
        case "plugin:store|get":
          return [null, false];
        case "plugin:store|length":
          return 0;
        case "plugin:store|has":
          return false;
        case "hylla_list_artifacts":
          return get("/artifacts", {});
        case "hylla_graph_view":
          return post("/graph_view", args.query);
        case "hylla_graph_head":
          return get("/graph_head", scopeQuery(args.scope));
        case "hylla_graph_stats":
          return get("/graph_stats", scopeQuery(args.scope));
        case "hylla_node_detail":
          return get("/node", {
            ...scopeQuery(args.scope),
            id: String(args.id),
          });
        case "hylla_enrichment_coverage": {
          const a = args.artifact as { artifact_id: string; branch: string };
          return get("/enrichment_coverage", {
            artifact_id: a.artifact_id,
            branch: a.branch,
          });
        }
        default:
          if (cmd.startsWith("hylla_"))
            throw new Error(`e2e bridge has no route for ${cmd}`);
          return null;
      }
    };
    w.__TAURI_INTERNALS__.transformCallback = (
      callback?: (data: unknown) => unknown,
      once = false,
    ) => {
      const id = Math.floor(Math.random() * 2 ** 31);
      callbacks.set(id, (data: unknown) => {
        if (once) callbacks.delete(id);
        return callback?.(data);
      });
      return id;
    };
    w.__TAURI_INTERNALS__.unregisterCallback = (id: number) =>
      callbacks.delete(id);
    w.__TAURI_INTERNALS__.runCallback = (id: number, data: unknown) =>
      callbacks.get(id)?.(data);
    w.__TAURI_INTERNALS__.callbacks = callbacks;
    w.__TAURI_EVENT_PLUGIN_INTERNALS__.unregisterListener = () => {};
  }, BACKEND);
}

test.describe("the graph is reachable from the app's first screen", () => {
  /**
   * The first screen must SAY what the app is and OFFER the next action without
   * the command palette — a palette entry is a shortcut for someone who already
   * knows the name of the thing they want.
   *
   * TITLED FOR WHAT IT ASSERTS. That the Graph button actually OPENS the graph
   * is asserted in `src/modules/header/Header.test.tsx`; the reason it cannot be
   * asserted here is at the button below.
   */
  test("the first screen names Hylla and shows a keyboard-reachable graph button", async ({
    page,
  }, testInfo) => {
    test.setTimeout(180_000);
    await installTauriShellBridge(page);

    const shot = async (name: string) => {
      const file = testInfo.outputPath(`${name}.png`);
      await page.screenshot({ path: file });
      await testInfo.attach(name, { path: file, contentType: "image/png" });
    };

    // No console-error assertion here, unlike the sibling below: this test owns
    // the graph button, and `keyring-toast.spec.ts` owns a quiet first-screen
    // console. Asserting it twice would put the same failure on two tests.
    await page.goto(FIRST_SCREEN);

    // The identity and the next action, both on the first screen.
    await expect(
      page.getByRole("heading", { name: "Hylla", level: 1 }),
    ).toBeVisible();
    await expect(
      page.getByRole("button", { name: "Open the graph" }),
    ).toBeVisible();

    // Rule Zero's progressive disclosure: the detail is CLOSED until asked for.
    const disclosure = page.getByRole("button", {
      name: "What can I do here?",
    });
    await expect(disclosure).toBeVisible();
    await expect(page.getByText("Search it by meaning")).toBeHidden();

    // The persistent route to the graph, visible without opening anything: the
    // sidebar rail goes away with a collapsed sidebar and the palette entry is
    // not an affordance anyone can see.
    //
    // PRESENCE AND KEYBOARD REACH ONLY. That this button OPENS the graph is
    // asserted in `src/modules/header/Header.test.tsx`, because the tab arm of
    // `openFeature` is unreachable under this harness: the shell stub defines
    // `invoke`, which is the whole of `isTauriRuntime()`, so `openFeature` takes
    // its `WebviewWindow` branch and waits for a `tauri://created` no browser
    // fires. That is why the palette sibling below is red at HEAD too.
    const graphButton = page.getByRole("button", {
      name: "Graph",
      exact: true,
    });
    await expect(graphButton).toBeVisible();
    await graphButton.focus();
    await expect(graphButton).toBeFocused();

    await shot(`first-screen-${testInfo.project.name}`);

    await expect(page.getByTestId("graph-canvas-root")).toHaveCount(0);
  });

  test("command palette opens the graph with the canvas mounted", async ({
    page,
  }, testInfo) => {
    test.setTimeout(180_000);
    await installTauriShellBridge(page);
    const consoleErrors = collectBrowserErrors(page);

    // Screenshots go to disk by PATH, not an in-memory body: a passing test
    // drops body attachments under the `list` reporter, and a surface nobody
    // can look at afterwards is not evidence (HYLLA.md Rule Zero 3).
    const shot = async (name: string) => {
      const file = testInfo.outputPath(`${name}.png`);
      await page.screenshot({ path: file });
      await testInfo.attach(name, { path: file, contentType: "image/png" });
    };

    await page.goto(FIRST_SCREEN);
    await expect(page.locator("#root")).not.toBeEmpty();
    await shot("1-first-screen");

    // The canvas must be ABSENT before the user acts, or the run proves nothing
    // about the navigation that follows.
    await expect(page.getByTestId("graph-canvas-root")).toHaveCount(0);

    // The visible affordance a person actually clicks, not a shortcut they must
    // already know.
    await page.getByRole("button", { name: "Command palette" }).click();
    const paletteInput = page.getByPlaceholder("Type a command");
    await expect(paletteInput).toBeVisible();

    await paletteInput.fill("graph");
    const entry = page.getByRole("option", {
      name: GRAPH_COMMAND,
      exact: true,
    });
    await expect(entry).toBeVisible();
    await shot("2-palette-entry");

    await entry.click();
    await expect(paletteInput).toBeHidden();

    // The surface a person arrives at: the graph tab, then the live canvas. The
    // budget is generous because the first paint builds a layout from a real
    // corpus read, not a fixture.
    await expect(page.locator('[data-feature-surface="graph"]')).toBeVisible();
    await expect(page.getByTestId("graph-canvas-root")).toBeVisible({
      timeout: 120_000,
    });
    await expect(page.getByTestId("cosmos-graph")).toBeVisible();

    await shot("3-graph-open");

    await expect(
      page.locator('[role="alert"], [data-tone="error"]'),
    ).toHaveCount(0);
    expect(consoleErrors, consoleErrors.join("\n")).toHaveLength(0);
  });
});
