// @vitest-environment jsdom

import { afterEach, describe, expect, it, vi } from "vitest";
import { openScratchFile } from "./scratch-file";
import { WebDriver } from "./webdriver";

const ROOT = "/workspace/run";
const PROJECT = `${ROOT}/project`;
const SCRATCH = `${PROJECT}/space.rs`;

// This models row arrival at the driver's public methods, not the app or its
// filesystem watcher. The real-app test still owes proof against the desktop.
function treeDriver(options: {
  rootLate?: boolean;
  projectLate?: boolean;
  expanded?: boolean;
}) {
  const tree = document.createElement("div");
  tree.setAttribute("role", "tree");
  document.body.append(tree);
  const byPath = (path: string) =>
    tree.querySelector<HTMLElement>(`[data-fs-path="${path}"]`);
  const add = (path: string, expanded?: boolean) => {
    const row = document.createElement("div");
    row.dataset.fsPath = path;
    if (expanded !== undefined)
      row.setAttribute("aria-expanded", String(expanded));
    tree.append(row);
  };
  const publishProject = () => {
    add(PROJECT, options.expanded ?? false);
    if (options.expanded) add(SCRATCH);
  };
  const publishRoot = () => {
    add(ROOT, options.expanded ?? false);
    if (options.expanded) publishProject();
  };
  if (options.rootLate) setTimeout(publishRoot, 1);
  else publishRoot();

  const wd = {
    run: async <T>(script: string, ...args: unknown[]): Promise<T> =>
      new Function("document", `return function () { ${script} };`)(document)(
        ...args,
      ) as T,
    find: vi.fn(async (css: string) => {
      const row = document.querySelector<HTMLElement>(css);
      return row?.dataset.fsPath ?? null;
    }),
    click: vi.fn(async (path: string) => {
      const row = byPath(path);
      if (!row) throw new Error(`missing row: ${path}`);
      const expanded = row.getAttribute("aria-expanded");
      if (expanded === null) return;
      row.setAttribute("aria-expanded", String(expanded !== "true"));
      if (expanded === "true") {
        if (path === ROOT) {
          byPath(PROJECT)?.remove();
          byPath(SCRATCH)?.remove();
        } else byPath(SCRATCH)?.remove();
      } else if (path === ROOT && !byPath(PROJECT)) {
        if (options.projectLate) setTimeout(publishProject, 1);
        else publishProject();
      } else if (path === PROJECT && !byPath(SCRATCH)) {
        setTimeout(() => add(SCRATCH), 1);
      }
    }),
    until: WebDriver.prototype.until,
  } satisfies Pick<WebDriver, "run" | "find" | "click" | "until">;
  return wd;
}

afterEach(() => {
  vi.useRealTimers();
  document.body.replaceChildren();
});

describe("real-app scratch-file setup scheduling", () => {
  it.each([
    {
      name: "present collapsed ancestors",
      options: {},
      clicks: [ROOT, PROJECT, SCRATCH],
    },
    {
      name: "already expanded ancestors",
      options: { expanded: true },
      clicks: [SCRATCH],
    },
    {
      name: "late root row",
      options: { rootLate: true },
      clicks: [ROOT, PROJECT, SCRATCH],
    },
    {
      name: "project row arriving after root expansion",
      options: { projectLate: true },
      clicks: [ROOT, PROJECT, SCRATCH],
    },
  ])("opens the scratch file with $name without a duplicate toggle", async ({
    options,
    clicks,
  }) => {
    vi.useFakeTimers();
    const wd = treeDriver(options);
    const opened = openScratchFile(wd, ROOT, PROJECT, SCRATCH).then(
      () => ({ error: null }),
      (error: unknown) => ({ error }),
    );
    await vi.runAllTimersAsync();
    expect((await opened).error).toBeNull();
    expect(wd.click.mock.calls.map(([path]) => path)).toEqual(clicks);
  });
});
