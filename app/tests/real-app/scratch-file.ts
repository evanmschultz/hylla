import type { WebDriver } from "./webdriver";

export async function openScratchFile(
  wd: Pick<WebDriver, "run" | "find" | "click" | "until">,
  root: string,
  project: string,
  scratch: string,
): Promise<void> {
  const row = (p: string) => `[role="tree"] [data-fs-path="${p}"]`;
  for (const dir of [root, project]) {
    const ancestor = await wd.until(`the ancestor ${dir}`, () =>
      wd.find(row(dir)),
    );
    const folded = await wd.run<boolean>(
      `const r = document.querySelector(arguments[0]);
       return !!r && r.getAttribute("aria-expanded") === "false";`,
      row(dir),
    );
    if (folded) await wd.click(ancestor);
    await wd.until(`the expanded ancestor ${dir}`, async () =>
      (await wd.run<boolean>(
        `return document.querySelector(arguments[0])?.getAttribute("aria-expanded") === "true";`,
        row(dir),
      ))
        ? true
        : null,
    );
  }
  await wd.click(
    await wd.until("the scratch file", () => wd.find(row(scratch)), 30_000),
  );
}
