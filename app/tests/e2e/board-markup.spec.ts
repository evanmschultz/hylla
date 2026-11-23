import {
  mkdirSync,
  readFileSync,
  realpathSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import path from "node:path";
import { transitionsDone } from "./a11y-ipc";
import { AxeBuilder } from "./a11y-scan";
import { BACKEND_URL } from "./backend";
import { boardTile } from "./board-tile";
import { collectBrowserErrors } from "./console-collectors";
import { pressOn } from "./press-on";
import { expect, type Page, type TestInfo, test } from "./protocol-capture";
import { workWrite } from "./work-writes";

/**
 * MARKING UP A CARD'S FILE OFF THE PHONE (DL-577, DL-585 item 3), against the
 * LIVE devserver. "Mark up" saves a copy beside the file as `<name>-markup`;
 * the "What should change?" sheet says to save it in Preview and waits; Send
 * opens only once the copy's bytes change; the copy then rides a new comment
 * in the same write, linked to the original, and the card says what it is a
 * copy of. Preview itself cannot open from a page: the spec saves the copy
 * as Preview would, by writing it, and the page says where the copy is.
 *
 * Every case makes its own repository and card, so a retry starts from
 * nothing anyone touched.
 */

const ORCH = "e2e-orchestrator";
const WCAG = ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"];
const PNG = Buffer.from(
  "89504e470d0a1a0a0000000d4948445200000001000000010806000000" +
    "1f15c4890000000d49444154789c6360f8cfc0f01f0005000201e2b7e3" +
    "a10000000049454e44ae426082",
  "hex",
);

function openDir(): string {
  const dir = process.env.HYLLA_E2E_OPEN_DIR;
  if (dir === undefined) {
    throw new Error(
      "HYLLA_E2E_OPEN_DIR is unset: playwright.config.ts declares the devserver's open folder",
    );
  }
  return realpathSync(dir);
}

const made: string[] = [];
test.afterEach(() => {
  for (const dir of made.splice(0)) {
    rmSync(dir, { recursive: true, force: true });
  }
});

/** A git repository of this test's own, with a screenshot in its attachments folder. */
function repo(info: TestInfo): { root: string; shot: string } {
  const own = path.join(
    openDir(),
    `markup-${info.project.name}-${info.testId}-${info.retry}`,
  );
  made.push(own);
  const root = path.join(own, "project");
  mkdirSync(path.join(root, ".git"), { recursive: true });
  const folder = path.join(root, ".hylla", "attachments");
  mkdirSync(folder, { recursive: true });
  const shot = path.join(folder, "shot.png");
  writeFileSync(shot, PNG);
  return { root, shot };
}

/**
 * A card with the screenshot on it, put there by an orchestrator working in
 * `root`, so the screenshot is linked where it lies rather than copied.
 */
function mint(
  info: TestInfo,
  root: string,
  shot: string,
): { key: string; nodeId: string } {
  const key = `e2e-markup-${info.project.name}-${Date.now().toString(36)}`;
  const card = workWrite("hylla_card_create", {
    card_id: key,
    author: ORCH,
    column: "backlog",
    title: "The title is cut off",
    body: "Minted by board-markup.spec.ts.",
  }) as { node_id: string };
  workWrite(
    "hylla_card_attach",
    { card_key: key, author: ORCH, paths: [shot] },
    root,
  );
  return { key, nodeId: card.node_id };
}

interface Attachment {
  attachment_id: string;
  file_name: string;
  copy_of?: { attachment_id: string; file_name: string };
}

async function readCard(page: Page, nodeId: string) {
  const res = await page.request.get(`${BACKEND_URL}/kanban_card`, {
    params: { id: nodeId },
  });
  expect(res.ok(), `GET /kanban_card → ${res.status()}`).toBe(true);
  return (
    (await res.json()) as {
      free_card: {
        attachments: Attachment[];
        comments: { body: string; attachments: Attachment[] }[];
      };
    }
  ).free_card;
}

async function picture(page: Page, info: TestInfo, name: string) {
  await transitionsDone(page);
  await page.screenshot({
    path: info.outputPath(`${name}-${info.project.name}.png`),
  });
}

test.describe("marking up a card's file (live devserver)", () => {
  test("a copy is saved beside the file, Send waits for it to be saved, and it lands linked to the original", async ({
    page,
  }, info) => {
    const errors = collectBrowserErrors(page);
    const { root, shot } = repo(info);
    const card = mint(info, root, shot);
    const original = (await readCard(page, card.nodeId)).attachments[0];
    // The person has said they trust it, as the desktop asks before any open.
    const trust = await page.request.post(`${BACKEND_URL}/attachment_trust`, {
      data: { id: original.attachment_id, decision: "trusted" },
    });
    expect(trust.ok()).toBe(true);

    await page.goto("/kanban.html");
    const opener = await boardTile(page, card.nodeId);
    await expect(opener).toBeVisible({ timeout: 30_000 });
    await opener.click();
    const detail = page.getByTestId("kanban-card-detail");
    await expect(detail).toBeVisible();
    // It opens on its Details; its file is one press away (DL-613).
    await detail.getByRole("button", { name: "Show linked files" }).click();
    await detail.getByRole("button", { name: "Mark up shot.png" }).click();

    const sheet = page.getByTestId("markup-sheet");
    await expect(sheet).toBeVisible();
    await expect(
      sheet.getByRole("heading", { name: "What should change?" }),
    ).toBeVisible();
    await expect(sheet).toContainText("Marked copy of shot.png");
    await expect(sheet).toContainText("Save there, then press Send here.");
    await expect(sheet.getByTestId("markup-saved")).toHaveText(
      "Not saved in Preview yet.",
    );
    const copy = path.join(path.dirname(shot), "shot-markup.png");
    // Saved beside the original as its own file; the original untouched.
    expect(readFileSync(copy).equals(PNG)).toBe(true);
    // A page cannot open Preview: it says so, and where the copy is on asking.
    await expect(sheet).toContainText("Preview did not open.");
    // Pressed where a person's finger lands, so the sheet must have stopped moving.
    await transitionsDone(page);
    await pressOn(page, sheet.getByText("Where the copy is"));
    await expect(sheet).toContainText(copy);

    const box = sheet.getByRole("textbox", { name: "Comment" });
    await box.fill("The title is cut off here.");
    const send = sheet.getByRole("button", { name: "Send", exact: true });
    await expect(send).toBeDisabled();
    await picture(page, info, "markup-sheet-waiting");
    const axe = await new AxeBuilder({ page })
      .include('[data-testid="markup-sheet"]')
      .withTags(WCAG)
      .analyze();
    expect(axe.violations, JSON.stringify(axe.violations, null, 2)).toEqual([]);

    // Saved in Preview: new bytes in the copy.
    writeFileSync(copy, Buffer.concat([PNG, Buffer.from("inked")]));
    await expect(sheet.getByTestId("markup-saved")).toHaveText(
      "Saved. Ready to send.",
      { timeout: 10_000 },
    );
    await expect(send).toBeEnabled();
    await picture(page, info, "markup-sheet-ready");
    await send.click();
    await expect(sheet).toBeHidden({ timeout: 15_000 });
    await expect(detail.getByTestId("kanban-answer-status")).toHaveText(
      "Marked copy sent.",
    );

    // The comment carries the copy, a marked copy of the card's own file.
    const read = await readCard(page, card.nodeId);
    const comment = read.comments.find(
      (c) => c.body === "The title is cut off here.",
    );
    expect(comment?.attachments.map((a) => a.file_name)).toEqual([
      "shot-markup.png",
    ]);
    expect(comment?.attachments[0].copy_of).toEqual({
      attachment_id: original.attachment_id,
      file_name: "shot.png",
    });
    expect(readFileSync(shot).equals(PNG)).toBe(true);
    // An agent reading the card sees the same.
    const viaAgent = workWrite("hylla_card_get", {
      card_id: card.key,
      include_threads: true,
    }) as {
      comments: { body: string; attachments: Attachment[] }[];
    };
    const agentComment = viaAgent.comments.find(
      (c) => c.body === "The title is cut off here.",
    );
    expect(agentComment?.attachments[0].copy_of?.file_name).toBe("shot.png");

    const facts = detail
      .locator("[data-entry-id]")
      .filter({ hasText: "The title is cut off here." })
      .getByTestId("attachment-copy-of");
    await expect(facts).toHaveText("Marked copy of shot.png", {
      timeout: 15_000,
    });
    await picture(page, info, "markup-sent");
    expect(errors, errors.join("\n")).toEqual([]);
  });
});
