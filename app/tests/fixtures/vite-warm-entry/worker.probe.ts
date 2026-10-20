import { expect, test } from "@playwright/test";
import { installTauriShellBridge } from "../../e2e/tauri-shell-bridge";

test("a worker enters only after the real entry has warmed", async ({
  page,
}) => {
  const origin = process.env.HYLLA_WARM_PROBE_ORIGIN;
  const backend = process.env.HYLLA_FE_API_ADDR;
  if (!origin || !backend)
    throw new Error("probe origin and backend are required");
  // Node reports entry before the worker asks for any browser resource.
  const entered = await fetch(`${origin}/__warm_probe_worker`, {
    method: "POST",
  });
  expect(entered.ok).toBe(true);
  await installTauriShellBridge(page, backend, {});
  await page.goto("/", { waitUntil: "load" });
  await expect(
    page.getByRole("complementary", { name: "Workspace" }),
  ).toBeVisible();
});
