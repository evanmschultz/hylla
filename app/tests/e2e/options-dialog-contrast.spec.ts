import { expect, test } from "./protocol-capture";
import { assertOptionsDialogContrast } from "./options-dialog-contrast";

// Each page uses the real board backend; only its owned DOM is changed.
for (const fault of [
  "low contrast",
  "transparent backing",
  "overlapping descendant",
  "other node incomplete",
] as const) {
  test(`options contrast oracle rejects ${fault}`, async ({ page }) => {
    await page.goto("/kanban.html");
    await page.getByTestId("kanban-search-open").click();
    await page
      .getByRole("searchbox", { name: "Search cards" })
      .fill("linked files");
    await expect(page.getByTestId("kanban-shown")).toHaveAttribute(
      "aria-busy",
      "false",
    );
    await page.getByTestId("kanban-filters-toggle").click();
    const dialog = page.getByTestId("kanban-options-dialog");
    await expect(dialog).toBeVisible();
    await assertOptionsDialogContrast(page);
    const previous = await dialog.evaluate((el, fault) => {
      const text = el.querySelector<HTMLElement>(
        '[data-slot="dialog-description"]',
      );
      if (!text || !(el instanceof HTMLElement))
        throw new Error("description missing");
      const saved = {
        dialog: el.getAttribute("style"),
        text: text.getAttribute("style"),
      };
      if (fault === "low contrast") {
        text.style.setProperty("color", "rgb(240, 240, 240)", "important");
        text.style.setProperty(
          "-webkit-text-fill-color",
          "rgb(240, 240, 240)",
          "important",
        );
      } else if (fault === "transparent backing") {
        el.style.setProperty("background-color", "transparent", "important");
      } else if (fault === "overlapping descendant") {
        const cover = document.createElement("span");
        cover.dataset.contrastFalsifier = "";
        cover.style.cssText =
          "position:absolute;inset:0;background:white;z-index:9999;pointer-events:auto";
        text.style.position = "relative";
        text.append(cover);
      } else {
        const other = document.createElement("p");
        other.dataset.contrastFalsifier = "";
        other.textContent = "Another node needs its own contrast verdict.";
        other.style.cssText =
          "background-image:linear-gradient(white,black);color:#777";
        el.append(other);
      }
      return saved;
    }, fault);
    try {
      // The intended guard, not setup failure, must reject each fault.
      const intended = {
        "low contrast": /WCAG AA contrast|options dialog/,
        "transparent backing":
          /nonopaque dialog backing|unaccepted incomplete|options dialog/,
        "overlapping descendant":
          /description has descendants|unaccepted incomplete|options dialog/,
        "other node incomplete":
          /unaccepted incomplete|more than the sole description incomplete/,
      }[fault];
      await expect(assertOptionsDialogContrast(page)).rejects.toThrow(intended);
    } finally {
      await dialog.evaluate((el, saved) => {
        const text = el.querySelector('[data-slot="dialog-description"]');
        if (!text) throw new Error("description disappeared during falsifier");
        for (const node of el.querySelectorAll("[data-contrast-falsifier]"))
          node.remove();
        for (const [node, style] of [
          [el, saved.dialog],
          [text, saved.text],
        ] as const) {
          if (style === null) node.removeAttribute("style");
          else node.setAttribute("style", style);
        }
      }, previous);
    }
    await assertOptionsDialogContrast(page);
  });
}
