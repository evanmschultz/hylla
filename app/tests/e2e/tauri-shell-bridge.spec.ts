import { mkdirSync, readFileSync, realpathSync, rmSync } from "node:fs";
import path from "node:path";
import { BACKEND } from "./a11y-ipc";
import { expect, test } from "./strict-page";
import {
  ATTACHMENT_ROUTES,
  installTauriShellBridge,
} from "./tauri-shell-bridge";

test("the shell bridge carries the real client's multipart bytes and folder choice", async ({
  page,
  browserErrors,
}, info) => {
  browserErrors.expect(/status of 409 \(Conflict\)$/);
  const open = process.env.HYLLA_E2E_OPEN_DIR;
  if (open === undefined) throw new Error("HYLLA_E2E_OPEN_DIR is required");
  const dir = path.join(
    realpathSync(open),
    `bridge-upload-${info.project.name}-${info.testId}-${info.retry}`,
  );
  mkdirSync(dir, { recursive: true });
  try {
    await installTauriShellBridge(page, BACKEND, ATTACHMENT_ROUTES);
    await page.goto("/kanban.html");
    const result = await page.evaluate(async (dir) => {
      const modulePath = "/src/lib/hylla/client.ts";
      const { createHyllaClient, SAVE_PART_BYTES } = await import(modulePath);
      const client = createHyllaClient();
      const before = await client.attachmentPlace(dir);
      let refused: unknown = null;
      try {
        await client.attachmentSave(dir, new Blob(["not yet"]), "waiting.txt");
      } catch (error) {
        refused = (error as { body: unknown }).body;
      }
      const chosen = await client.attachmentPlaceChoose(
        dir,
        `${dir}/.hylla/attachments`,
      );
      const bytes = Uint8Array.from(
        { length: SAVE_PART_BYTES + 17 },
        (_, i) => i % 256,
      );
      const saved = await client.attachmentSave(
        dir,
        new Blob([bytes]),
        "bytes.bin",
      );
      return { before, chosen, saved, refused, size: bytes.length };
    }, dir);
    expect(result.refused).toMatchObject({ choose_folder_for: dir });
    expect(result.before).not.toEqual(result.chosen);
    const saved = path.join(dir, ".hylla", "attachments", "bytes.bin");
    const bytes = readFileSync(saved);
    expect(bytes.length).toBe(result.size);
    expect(bytes.equals(Buffer.from(bytes.map((_, i) => i % 256)))).toBe(true);
    expect(result.saved.path).toBe(saved);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("the shell bridge keeps the backend's typed outside-folder refusal", async ({
  page,
  browserErrors,
}) => {
  browserErrors.expect(/status of 403 \(Forbidden\)$/);
  await installTauriShellBridge(page, BACKEND, ATTACHMENT_ROUTES);
  await page.goto("/kanban.html");
  const refused = await page.evaluate(async () => {
    const modulePath = "/src/lib/hylla/client.ts";
    const { createHyllaClient } = await import(modulePath);
    try {
      await createHyllaClient().attachmentPlace("/");
      return null;
    } catch (error) {
      const e = error as { kind: string; message: string; body: unknown };
      return { kind: e.kind, message: e.message, body: e.body };
    }
  });
  expect(refused).toMatchObject({
    kind: "tauri",
    message: "That folder is outside the folders open in Hylla.",
    body: { open_folder: "/" },
  });
});
