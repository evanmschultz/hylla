import { boardTile } from "./board-tile";
import { test, expect } from "./protocol-capture";
import { workWrite } from "./work-writes";

test("an edit from an already used version refuses without replacing words", async ({
  page,
}, info) => {
  const key = `edit-stale-base-${info.project.name}-${Date.now().toString(36)}`;
  workWrite("hylla_card_create", {
    card_id: key,
    author: "e2e-orchestrator",
    column: "waiting_on_human",
    title: "Original choice",
    body: "Original body",
  });
  const read = workWrite("hylla_card_get", { card_id: key }) as {
    version: string;
  };
  expect(read.version).toBeTruthy();
  const args = {
    card_key: key,
    author: "e2e-orchestrator",
    version: read.version,
  };
  workWrite("hylla_card_edit", {
    ...args,
    title: "Accepted choice",
    body: "Accepted body",
  });
  expect(() =>
    workWrite("hylla_card_edit", {
      ...args,
      title: "Refused choice",
      body: "Refused body",
    }),
  ).toThrow(/another writer changed it first/);
  const saved = workWrite("hylla_card_get", { card_id: key }) as {
    title: string;
    body: string;
    node_id: string;
  };
  expect(saved.title).toBe("Accepted choice");
  expect(saved.body).toBe("Accepted body");
  await page.goto("/kanban.html");
  await (await boardTile(page, saved.node_id)).click();
  const detail = page.getByTestId("kanban-card-detail");
  await expect(
    detail.getByText("Accepted choice", { exact: true }),
  ).toHaveCount(1);
  await expect(detail.getByText("Refused choice", { exact: true })).toHaveCount(
    0,
  );
  await page.screenshot({
    path: info.outputPath("edit-stale-base-refusal.png"),
  });
});
