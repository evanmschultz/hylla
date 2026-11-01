import { expect, test } from "@playwright/test";

test("a real browser failure leaves diagnostic attachments", async ({
  page,
}) => {
  await page.setContent("<h1>Retained failure evidence</h1>");
  if (process.env.HYLLA_RETENTION_PASS === "1") return;
  await expect(page.getByRole("heading")).toHaveText("deliberate failure", {
    timeout: 1,
  });
});
