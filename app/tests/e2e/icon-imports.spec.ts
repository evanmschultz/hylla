import { expect, test } from "./strict-page";
import {
  installTauriShellBridge,
  SHIPPED_DEFAULTS_ROUTES,
} from "./tauri-shell-bridge";

for (const entry of ["/settings.html", "/kanban.html"]) {
  test(`${entry} requests individual icons, never the full icon barrel`, async ({
    page,
  }, info) => {
    const requests = new Set<string>();
    const pending = new Set<string>();
    const failed: string[] = [];
    const iconResponses: { url: string; bytes: number }[] = [];
    const responses: Promise<void>[] = [];
    page.on("request", (request) => {
      requests.add(request.url());
      if (request.resourceType() === "script") pending.add(request.url());
    });
    page.on("requestfinished", (request) => pending.delete(request.url()));
    page.on("response", (response) => {
      if (/hugeicons.*core-free-icons/.test(response.url())) {
        responses.push(
          response.body().then(
            (body) => {
              iconResponses.push({
                url: response.url(),
                bytes: body.byteLength,
              });
            },
            (error: unknown) => {
              failed.push(`${response.url()}: ${String(error)}`);
            },
          ),
        );
      }
    });
    page.on("requestfailed", (request) => {
      pending.delete(request.url());
      if (request.resourceType() === "script") failed.push(request.url());
    });
    if (entry.includes("settings")) {
      await installTauriShellBridge(
        page,
        process.env.HYLLA_FE_API_ADDR ?? "127.0.0.1:4952",
        SHIPPED_DEFAULTS_ROUTES,
        { store: "settings", entries: [["fontSettingsVersion", 1]] },
      );
    }
    await page.goto(entry);
    const root = page.locator(
      entry.includes("settings") ? "#settings-root" : "#kanban-root",
    );
    if (entry.includes("settings")) {
      await expect(
        page.getByRole("searchbox", { name: "Search settings" }),
      ).toBeVisible();
    } else {
      try {
        await expect(
          page.getByRole("heading", { name: "Board", exact: true }),
        ).toBeVisible();
      } catch (error) {
        await info.attach("pending-module-requests.json", {
          body: JSON.stringify(
            { pending: [...pending], failed, requests: [...requests] },
            null,
            2,
          ),
          contentType: "application/json",
        });
        throw error;
      }
    }
    await expect(root.locator("svg").first()).toBeVisible();
    const screenshot = info.outputPath(
      entry.includes("settings")
        ? "per-icon-settings.png"
        : "per-icon-board.png",
    );
    await page.screenshot({ path: screenshot });
    await info.attach(entry, { path: screenshot, contentType: "image/png" });
    const icons = [...requests].filter((url) =>
      /hugeicons.*core-free-icons/.test(url),
    );
    expect(icons.length).toBeGreaterThan(0);
    expect(
      icons.filter((url) =>
        /core-free-icons(?:\.js|\/dist\/esm\/index\.js)(?:\?|$)/.test(url),
      ),
    ).toEqual([]);
    await Promise.all(responses);
    expect(failed).toEqual([]);
    await info.attach("icon-responses.json", {
      body: JSON.stringify(iconResponses, null, 2),
      contentType: "application/json",
    });
  });
}
