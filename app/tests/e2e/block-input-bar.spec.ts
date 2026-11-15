import type { Page, TestInfo } from "@playwright/test";
import { transitionsDone } from "./a11y-ipc";
import { ownCard } from "./board-own-card";
import { boardTile } from "./board-tile";
import { openCardHeader } from "./card-box";
import { expect, test } from "./strict-page";
import {
  GRAPH_ROUTES,
  installTauriShellBridge,
  KANBAN_ROUTES,
} from "./tauri-shell-bridge";

/**
 * What a block terminal tab gives the person without the in-app chat: the bar
 * under the terminal, its chips over its shell input, and a shell code block's
 * Run, which types the command into the terminal on screen.
 *
 * WHAT THIS MAY CLAIM: what the page draws and what it sends to the shell.
 * No shell runs: a stand-in answers the terminal's commands and keeps every
 * write, so the test reads what the shell would have been sent.
 */

const BACKEND = process.env.HYLLA_FE_API_ADDR ?? "127.0.0.1:4952";
const FIRST_SCREEN = "/?artifact_id=hylla-fixture/e2e-seed&branch=main";
/** The shell name the stand-in reports, drawn as the bar's shell chip. */
const SHELL = "zsh";
/**
 * Below this header width New tab is in More (`NEW_TAB_WIDTH` in
 * `src/modules/header/Header.tsx`). The header is never wider than the
 * window, so a narrower window always has it there.
 */
const NEW_TAB_WIDTH = 400;

interface PtyLog {
  opened: Array<{ id: number; blocks: boolean }>;
  written: Array<{ id: number; text: string }>;
}

/**
 * The bridge, then a stand-in over it for the terminal: each `pty_open` gets a
 * new id, each `pty_write` (raw bytes, its id in a header) is kept, and the
 * shell input's history reads are empty lists. Every other command goes on to
 * the bridge.
 */
async function openApp(page: Page): Promise<void> {
  await installTauriShellBridge(page, BACKEND, {
    ...KANBAN_ROUTES,
    ...GRAPH_ROUTES,
  });
  await page.addInitScript((shell) => {
    const w = window as unknown as {
      __TAURI_INTERNALS__: {
        invoke: (
          cmd: string,
          args?: unknown,
          options?: { headers?: HeadersInit },
        ) => Promise<unknown>;
      };
      __e2ePty: PtyLog;
    };
    const log: PtyLog = { opened: [], written: [] };
    w.__e2ePty = log;
    const decoder = new TextDecoder();
    let next = 700;
    const inner = w.__TAURI_INTERNALS__.invoke;
    w.__TAURI_INTERNALS__.invoke = async (cmd, args, options) => {
      switch (cmd) {
        case "pty_open": {
          const id = next++;
          const blocks = (args as { blocks?: boolean }).blocks === true;
          log.opened.push({ id, blocks });
          return id;
        }
        case "pty_write": {
          const id = Number(new Headers(options?.headers).get("x-pty-id"));
          log.written.push({ id, text: decoder.decode(args as Uint8Array) });
          return null;
        }
        case "pty_shell_name":
          return shell;
        case "history_commands":
        case "history_list":
          return [];
        case "history_suggest":
          return null;
        default:
          return inner(cmd, args, options);
      }
    };
  }, SHELL);
  await page.goto(FIRST_SCREEN);
  await expect(welcomeTab(page)).toBeVisible();
}

/** All the block terminals' shells were sent, in order. */
async function sentToBlocks(page: Page): Promise<string> {
  return page.evaluate(() => {
    const log = (window as unknown as { __e2ePty: PtyLog }).__e2ePty;
    const blocks = new Set(log.opened.filter((o) => o.blocks).map((o) => o.id));
    return log.written
      .filter((w) => blocks.has(w.id))
      .map((w) => w.text)
      .join("");
  });
}

function welcomeTab(page: Page) {
  return page
    .getByRole("group", { name: "Open tabs" })
    .getByRole("button", { name: "Welcome", exact: true });
}

function inputBar(page: Page) {
  return page.locator("[data-ai-input-bar]");
}

/** New tab, then Blocks: beside the tab strip, or in More on a narrow window. */
async function openBlocksTab(page: Page): Promise<void> {
  const width = page.viewportSize()?.width ?? 0;
  if (width < NEW_TAB_WIDTH) {
    await page.getByRole("button", { name: "More", exact: true }).click();
    await page.getByRole("menuitem", { name: /^New tab/ }).click();
  } else {
    await page.getByRole("button", { name: "New tab", exact: true }).click();
  }
  await page.getByRole("menuitem", { name: /^Blocks/ }).click();
  await expect(inputBar(page)).toHaveAttribute("data-state", "open");
}

async function shot(page: Page, info: TestInfo, name: string) {
  await transitionsDone(page);
  const path = info.outputPath(`${name}.png`);
  await page.screenshot({ path });
  await info.attach(name, { path, contentType: "image/png" });
}

test("a block terminal tab shows its input bar; another tab closes it", async ({
  page,
}, info) => {
  await openApp(page);
  await openBlocksTab(page);
  const bar = inputBar(page);
  await expect(bar).toHaveAttribute("aria-hidden", "false");
  await expect(bar.getByRole("textbox")).toBeVisible();
  await expect(bar.getByText(SHELL, { exact: true })).toBeVisible();
  await shot(page, info, `block-bar-${info.project.name}`);

  await welcomeTab(page).click();
  await expect(welcomeTab(page)).toHaveAttribute("aria-pressed", "true");
  await expect(bar).toHaveAttribute("data-state", "closed");
  await expect(bar).toHaveAttribute("aria-hidden", "true");
  await expect(bar.getByRole("textbox")).toHaveCount(0);
});

test("typing a command in the bar and pressing Enter writes it to the terminal", async ({
  page,
}) => {
  const command = "echo typed-in-the-bar";
  await openApp(page);
  await openBlocksTab(page);
  const input = inputBar(page).getByRole("textbox");
  await input.click();
  await page.keyboard.type(command);
  await expect(input).toHaveText(command);
  await page.keyboard.press("Enter");
  // The shell gets the line and a carriage return; the input empties.
  await expect.poll(() => sentToBlocks(page)).toContain(`${command}\r`);
  await expect(input).not.toContainText(command);
});

test("Run on a shell code block writes the command to the active terminal", async ({
  page,
}, info) => {
  test.skip(
    page.viewportSize()?.width !== 1280,
    "one window size: a board card beside a terminal tab in the Hylla sidebar, at desktop width",
  );
  const command = "echo run-from-a-card";
  const card = ownCard(info, "block-run", {
    column: "backlog",
    title: "Run a shell block",
    body: ["Try this:", ["```bash", command, "```"].join("\n")].join("\n\n"),
  });
  await openApp(page);
  await openBlocksTab(page);

  // The board in the Hylla sidebar; the Blocks tab stays the one on show.
  const hylla = page.getByRole("complementary", { name: "Hylla" });
  await expect(hylla).toBeVisible();
  const unfold = hylla.getByRole("button", { name: "Show Hylla" });
  const rail = hylla.getByRole("toolbar", { name: "Hylla panels" });
  // The saved layout lands a moment after the page and may fold the sidebar.
  await expect(async () => {
    if (await unfold.isVisible()) await unfold.click();
    await expect(rail).toBeVisible({ timeout: 1_000 });
  }).toPass();
  const boardButton = rail.getByRole("button", { name: "Board" });
  if ((await boardButton.getAttribute("aria-pressed")) !== "true")
    await boardButton.click();
  await expect(boardButton).toHaveAttribute("aria-pressed", "true");
  const side = page.locator('aside [data-feature-surface="kanban"]');
  const opener = await boardTile(side, card.id);
  await opener.scrollIntoViewIfNeeded();
  await opener.click();
  const detail = side.getByTestId("kanban-card-detail");
  await expect(detail).toHaveAttribute("data-card-id", card.id);
  await openCardHeader(detail);

  const details = detail.getByTestId("kanban-card-details");
  const show = details.getByRole("button", { name: "Show details" });
  const run = details.getByRole("button", { name: "Run in active terminal" });
  await expect(show.or(run).filter({ visible: true })).toBeVisible();
  if (await show.isVisible()) await show.click();
  await expect(run).toBeVisible();
  await expect(details.getByText(command, { exact: true })).toBeVisible();
  await transitionsDone(page);
  const path = info.outputPath(`block-run-${info.project.name}.png`);
  await details.screenshot({ path });
  await info.attach(`block-run-${info.project.name}`, {
    path,
    contentType: "image/png",
  });

  await run.click();
  await expect.poll(() => sentToBlocks(page)).toContain(command);
  await expect(inputBar(page)).toHaveAttribute("data-state", "open");
});
