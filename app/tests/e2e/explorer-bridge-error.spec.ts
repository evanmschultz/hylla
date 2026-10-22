import { AxeBuilder } from "./a11y-scan";
import { expect, test } from "./strict-page";

for (const mode of ["light", "dark"] as const) {
  test(`a bridge-less explorer names its watch and drop errors (${mode})`, async ({
    page,
    browserErrors,
  }, info) => {
    browserErrors.expect(
      /^filesystem drop listener failed: TypeError: .*metadata/,
    );
    await page.emulateMedia({ colorScheme: mode });
    await page.addInitScript((theme) => {
      localStorage.setItem("hylla-ui-theme-shadow", theme);
    }, mode);
    await page.goto("/tests/e2e/mount/explorerBridgeError.html");
    const host = page.getByTestId("explorer-bridge-error");
    await expect(host.getByRole("alert")).toHaveText(
      "File changes could not be watched. Try opening the folder again.",
    );
    await expect(
      page.getByText(
        "Dropped files cannot be received. Try opening the folder again.",
      ),
    ).toBeVisible();
    const audit = await new AxeBuilder({ page })
      .include('[data-testid="explorer-bridge-error"]')
      .withTags(["wcag2a", "wcag2aa", "wcag21aa", "wcag22aa"])
      .analyze();
    await page.screenshot({
      path: info.outputPath("explorer-bridge-error.png"),
      fullPage: true,
    });
    expect(audit.violations).toEqual([]);
  });
}
