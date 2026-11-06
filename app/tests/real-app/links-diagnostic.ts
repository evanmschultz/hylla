import type { WebDriver } from "./webdriver";

type Context = { home: string; paths?: string[]; cardId?: string };

/** Failure evidence must not replace the wait's error or change its polling. */
export async function withLinksDiagnostic<T>(
  wd: Pick<WebDriver, "run" | "runAsync">,
  context: Context,
  action: () => Promise<T>,
): Promise<T> {
  try {
    return await action();
  } catch (error) {
    try {
      const state = await wd.run(
        `const { home, paths = [], cardId } = arguments[0];
         const visible = (e) => !!e && e.getClientRects().length > 0 &&
           getComputedStyle(e).visibility !== "hidden" && !e.closest('[hidden], [aria-hidden="true"]');
         const safePath = (p) => p === home || p?.startsWith(home + "/") ? p : p ? "<outside-test-home>" : null;
         const meta = (e) => ({ present: !!e, visible: visible(e), expanded: e?.getAttribute("aria-expanded") ?? null });
         const cards = [...document.querySelectorAll("[data-board-card-id]")];
         const query = document.querySelector('[data-testid="kanban-search"]');
         return {
           visibility: document.visibilityState,
           documentFocused: document.hasFocus(),
           trees: [...document.querySelectorAll('[role="tree"]')].map((tree) => ({
             ...meta(tree), label: tree.getAttribute("aria-label") === "File explorer" ? "File explorer" : "<other-tree>",
             renderedRows: tree.querySelectorAll("[data-fs-path]").length,
             topLevelPaths: [...tree.querySelectorAll('[data-fs-path][aria-level="1"]')].map((e) => safePath(e.getAttribute("data-fs-path"))),
           })),
           treeRoots: [...document.querySelectorAll('[data-testid="explorer-folder-name"]')].map((e) => ({
             ...meta(e), knownFolder: [home, ...paths].find((p) => e.textContent?.trim() === p.split("/").pop()) ?? null,
             paths: [e, ...e.querySelectorAll("[title]")].map((n) => safePath(n.getAttribute("title"))).filter(Boolean),
           })),
           paths: paths.map((p) => ({ path: safePath(p), matches: [...document.querySelectorAll('[role="tree"] [data-fs-path]')]
             .filter((e) => e.getAttribute("data-fs-path") === p).map(meta) })),
           activeTabs: [...document.querySelectorAll('[data-tab-active="true"]')].map((e) => ({
             kind: e.getAttribute("data-tab-kind"), visible: visible(e),
             scratch: !!e.querySelector('[data-tab-activation][title*="space.rs"]'),
           })),
           board: {
             ...meta(document.querySelector("[data-board-page]")),
             cardId: cardId ?? null, renderedCards: cards.length,
             membership: cardId ? cards.filter((e) => e.getAttribute("data-board-card-id") === cardId)
               .map((e) => ({ ...meta(e), column: e.closest("[data-column]")?.getAttribute("data-column") ?? null })) : null,
             detailMatches: cardId ? document.querySelector('[data-testid="kanban-card-detail"]')?.getAttribute("data-card-id") === cardId : null,
             search: { ...meta(query), length: query?.value?.length ?? 0 },
             filters: [...document.querySelectorAll('[data-testid^="kanban-filter-"]')].map((e) => ({
               testId: e.getAttribute("data-testid"), visible: visible(e), checked: e.getAttribute("aria-checked"),
               pressed: e.getAttribute("aria-pressed"), state: e.getAttribute("data-state"),
               defaultSelection: e.matches('[data-testid="kanban-filter-column"]') ? e.textContent?.trim() === "All columns" :
                 e.matches('[data-testid="kanban-filter-author"]') ? e.textContent?.trim() === "Anyone" : null,
               chips: [...e.querySelectorAll("[data-filter-chip]")].map((c) => c.getAttribute("data-filter-chip")),
             })),
           },
           alerts: [...document.querySelectorAll('[role="alert"], [data-tone="error"]')].filter(visible).map((e) => ({
             role: e.getAttribute("role"), tone: e.getAttribute("data-tone"), testId: e.getAttribute("data-testid"),
             textLength: e.textContent?.length ?? 0,
           })),
         };`,
        context,
      );
      console.error("links wait diagnostic", JSON.stringify(state));
    } catch {
      console.error(
        "links wait diagnostic unavailable; original failure retained",
      );
    }
    // What the desktop itself holds, and how long it takes to say: a card it
    // holds that the page does not show is the page's, a read that takes
    // seconds is the desktop's.
    try {
      const backend = await wd.runAsync(
        `const [cardId, done] = arguments;
         const started = performance.now();
         window.__TAURI_INTERNALS__.invoke("hylla_kanban_board").then(
           (board) => {
             const text = JSON.stringify(board);
             done({ ms: Math.round(performance.now() - started), holdsCard: cardId ? text.includes(cardId) : null, bytes: text.length });
           },
           (e) => done({ ms: Math.round(performance.now() - started), error: String(e) }));`,
        context.cardId ?? null,
      );
      console.error("links wait board read", JSON.stringify(backend));
    } catch {
      console.error("links wait board read unavailable");
    }
    throw error;
  }
}
