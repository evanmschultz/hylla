import { execFileSync } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import path from "node:path";
import { BACKEND_URL } from "./backend";
import { boardTile } from "./board-tile";
import { collectBrowserErrors } from "./console-collectors";
import { expect, type Page, test } from "./protocol-capture";
import { serveFolder, workWrite } from "./work-writes";

/**
 * Only the languages ingest serves are coloured. A linked file's full view
 * draws its pinned bytes in `PinnedEditor`, which picks its highlighting by
 * file name through the editor's language resolver: a `.ts` file is coloured,
 * and a `.php` file, which no installed package colours, is plain text.
 * Against the LIVE devserver, which reads each file by its pin.
 */

const KANBAN_URL = "/kanban.html";
const ORCH = "e2e-orchestrator";

const PHP = `<?php\nfunction greet(string $name): string {\n  return "Hello, " . $name;\n}\necho greet("world");\n`;
const TS = `export function greet(name: string): string {\n  return \`Hello, \${name}\`;\n}\n`;

/** Runs git in `dir` as a person would, with a name of its own. */
function git(dir: string, ...args: string[]): void {
  execFileSync(
    "git",
    ["-c", "user.name=E2E", "-c", "user.email=e2e@example.com", ...args],
    { cwd: dir, stdio: "ignore" },
  );
}

/** A card whose one comment links both committed files, each trusted. */
async function seed(page: Page, project: string): Promise<string> {
  const stamp = `${project}-${Date.now().toString(36)}`;
  const repo = path.join(serveFolder(), `cut-languages-${stamp}`);
  mkdirSync(repo, { recursive: true });
  const php = path.join(repo, "sample.php");
  const ts = path.join(repo, "sample.ts");
  writeFileSync(php, PHP);
  writeFileSync(ts, TS);
  git(repo, "init", "-q", "-b", "main");
  git(repo, "add", "-A");
  git(repo, "commit", "-q", "-m", "first");
  const key = `e2e-cut-languages-${stamp}`;
  const card = workWrite("hylla_card_create", {
    card_id: key,
    author: ORCH,
    column: "backlog",
    title: `Cut languages ${project}`,
    body: "Open each linked file.",
  }) as { node_id: string };
  workWrite("hylla_card_comment", {
    card_key: key,
    author: ORCH,
    body: "Coloured: [sample.ts L1–3](./ref/r1). Plain: [sample.php L1–5](./ref/r2).",
    links: [
      {
        key: "r1",
        target: { kind: "file", path: ts, lines: { start: 1, end: 3 } },
      },
      {
        key: "r2",
        target: { kind: "file", path: php, lines: { start: 1, end: 5 } },
      },
    ],
  });
  const res = await page.request.get(`${BACKEND_URL}/kanban_board`);
  expect(res.ok()).toBe(true);
  const board = (await res.json()) as {
    free_cards: {
      id: string;
      comments: {
        links?: { target: { kind: string; attachment_id?: string } }[];
      }[];
    }[];
  };
  const ids = (
    board.free_cards
      .find((c) => c.id === card.node_id)
      ?.comments.flatMap((c) => c.links ?? [])
      .filter((l) => l.target.kind === "file")
      .map((l) => l.target.attachment_id) ?? []
  ).filter((id): id is string => id !== undefined);
  expect(ids).toHaveLength(2);
  // The person trusts both, as the first open would ask them to.
  for (const id of ids) {
    const trusted = await page.request.post(`${BACKEND_URL}/attachment_trust`, {
      data: { id, decision: "trusted" },
    });
    expect(trusted.ok()).toBe(true);
  }
  return card.node_id;
}

test.describe("a linked file is coloured only in a language ingest serves (live devserver)", () => {
  test("a .ts file is coloured and a .php file is plain text", async ({
    page,
  }, testInfo) => {
    test.skip(
      !testInfo.project.name.endsWith("1280x800"),
      "the highlighting is the same at every width; the desktop shows it",
    );
    test.setTimeout(120_000);
    const project = testInfo.project.name;
    const errors = collectBrowserErrors(page);
    const cardId = await seed(page, project);
    const pics = process.env.PICS_OUT;

    await page.goto(KANBAN_URL);
    const opener = await boardTile(page, cardId);
    await expect(opener).toBeAttached({ timeout: 30_000 });
    await opener.scrollIntoViewIfNeeded();
    await opener.click();
    const detail = page.getByTestId("kanban-card-detail");
    await expect(detail).toBeVisible();
    const view = page.getByTestId("link-full-view");
    // Every line is drawn: the files are short. A highlighted token is a
    // `<span>` inside its line; plain text is the line's own text node.
    const lines = view.locator(".cm-content .cm-line");
    const tokens = view.locator(".cm-content .cm-line span");

    // TypeScript: coloured once its language has loaded.
    const tsLink = detail.locator('a[data-hylla-ref="file"]', {
      hasText: "sample.ts",
    });
    await expect(tsLink).toHaveText("sample.ts L1–3");
    await tsLink.click();
    await expect(view).toHaveAttribute("data-step", "pinned");
    await expect(lines).toHaveText(TS.split("\n"));
    await expect.poll(() => tokens.count()).toBeGreaterThan(0);
    if (pics)
      await page.screenshot({
        path: path.join(pics, `editor-ts-${project}.png`),
      });
    await view.getByRole("button", { name: "Close" }).click();
    await expect(view).toBeHidden();

    // PHP: the whole text, and no token marked.
    const phpLink = detail.locator('a[data-hylla-ref="file"]', {
      hasText: "sample.php",
    });
    await expect(phpLink).toHaveText("sample.php L1–5");
    await phpLink.click();
    await expect(view).toHaveAttribute("data-step", "pinned");
    await expect(lines).toHaveText(PHP.split("\n"));
    // The language is chosen after the text is drawn; give a colouring the
    // time to arrive, as the .ts file's did, before calling it plain.
    await page.waitForTimeout(1_500);
    await expect(tokens).toHaveCount(0);
    await expect(view).not.toContainText("PHP");
    if (pics)
      await page.screenshot({
        path: path.join(pics, `editor-php-${project}.png`),
      });
    await view.getByRole("button", { name: "Close" }).click();
    await expect(view).toBeHidden();

    await expect(page.locator('[role="alert"]')).toHaveCount(0);
    expect(errors, errors.join("\n")).toHaveLength(0);
  });
});
