import { expect, test } from "../../e2e/protocol-capture";
import { cutMessage } from "./cut-message";

test("a passing probe", async ({ page }) => {
  await page.setContent("<p>ok</p>");
  await expect(page.locator("p")).toHaveText("ok");
});

test("a failing probe", async ({ page }) => {
  await page.setContent("<p>ok</p>");
  await expect(page.locator("p")).toHaveText("not this", { timeout: 1_000 });
});

test("a cut protocol message ends the test it arrives in", async ({ page }) => {
  await page.setContent("<p>cut</p>");
  // Parsed where Playwright's pipe reader parses: in a later macrotask, with
  // no test frame under it, so the worker charges it to the running test.
  setImmediate(() => JSON.parse(cutMessage()));
  await expect(page.locator("text=never shown")).toBeVisible({
    timeout: 20_000,
  });
});

test.describe("a failing beforeAll", () => {
  test.beforeAll(async ({ browser }) => {
    const page = await browser.newPage();
    await page.setContent("<p>before-all-marker</p>");
    throw new Error("the beforeAll probe fails");
  });
  test("a test under a failing beforeAll", async ({ page }) => {
    await page.setContent("<p>never reached</p>");
  });
});

test.describe("a failing afterAll", () => {
  test.afterAll(async ({ browser }) => {
    const page = await browser.newPage();
    await page.setContent("<p>after-all-marker</p>");
    throw new Error("the afterAll probe fails");
  });
  test("a test under a failing afterAll", async ({ page }) => {
    await page.setContent("<p>after-all-test</p>");
  });
});

test("a worker that exits mid-test", async ({ page }) => {
  await page.setContent("<p>exit</p>");
  process.exit(3);
});
