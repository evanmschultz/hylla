import { readFileSync } from "node:fs";
import path from "node:path";
import { describe, expect, it } from "vitest";

const capability = JSON.parse(
  readFileSync(
    path.resolve(__dirname, "../../src-tauri/capabilities/default.json"),
    "utf8",
  ),
) as { windows: string[]; permissions: string[] };

// Without the grant every zoom is refused at run time, and only a toast says so.
describe("the desktop zoom permission", () => {
  it("is granted to both windows that zoom themselves", () => {
    expect(capability.permissions).toContain(
      "core:webview:allow-set-webview-zoom",
    );
    expect(capability.windows).toEqual(
      expect.arrayContaining(["main", "settings"]),
    );
  });
});
