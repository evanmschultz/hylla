// @vitest-environment jsdom
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, describe, expect, it, vi } from "vitest";
import { keptDrop } from "./fileDrop";

// The app's side of `file_drop_kept`, across IPC: the boundary stood in for.
const asked: unknown[] = [];
function app(answer: () => unknown) {
  mockIPC((cmd, args) => {
    if (cmd !== "file_drop_kept") throw new Error(`unexpected ${cmd}`);
    asked.push(args);
    return answer();
  });
}

afterEach(() => {
  clearMocks();
  asked.length = 0;
  vi.unstubAllEnvs();
});

const staged = [
  "/var/folders/x/T/TemporaryItems/NSIRD_screencaptureui_1/s.png",
];

describe("what a drop left", () => {
  it("is the app's kept copy, asked for with the terminal's folder", async () => {
    app(() => ({ paths: ["/p/.hylla/drops/s.png"], problems: [] }));
    expect(await keptDrop(staged, "/p/src")).toEqual({
      paths: ["/p/.hylla/drops/s.png"],
      problems: [],
    });
    expect(asked).toEqual([{ cwd: "/p/src" }]);
  });

  it("is Tauri's own paths when the app kept nothing", async () => {
    app(() => null);
    expect(await keptDrop(["/Users/me/a.png"], null)).toEqual({
      paths: ["/Users/me/a.png"],
      problems: [],
    });
  });

  it("says why when the app could not answer", async () => {
    app(() => {
      throw "Hylla is not catching dropped files: no main window.";
    });
    const kept = await keptDrop(staged, null);
    expect(kept.problems).toEqual([
      "Hylla is not catching dropped files: no main window.",
    ]);
  });

  // The phone's commands run on the paired computer: asking there would take
  // that computer's own drop.
  it("is never asked of the paired computer from the phone", async () => {
    vi.stubEnv("MODE", "mobile");
    app(() => ({ paths: ["/desktop/drop.png"], problems: [] }));
    expect(await keptDrop(["/phone/a.png"], null)).toEqual({
      paths: ["/phone/a.png"],
      problems: [],
    });
    expect(asked).toEqual([]);
  });
});
