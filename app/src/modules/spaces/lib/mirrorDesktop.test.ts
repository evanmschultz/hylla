import { describe, expect, it, vi } from "vitest";
import type { DesktopSessionInfo } from "@/modules/sidebar/lib/desktopSession";
import { mirrorDesktopSession, newestDesktopSession } from "./mirrorDesktop";

function session(id: number): DesktopSessionInfo {
  return { id, cols: 80, rows: 24, shell_pid: 100 + id };
}

describe("mirroring the desktop on launch", () => {
  it("picks the newest session, never the first listed", () => {
    expect(
      newestDesktopSession([session(4), session(11), session(7)])?.id,
    ).toBe(11);
    expect(newestDesktopSession([])).toBe(null);
  });

  it("attaches the newest desktop session when the phone mirrors none", async () => {
    const attach = vi.fn();
    const id = await mirrorDesktopSession({
      list: () => Promise.resolve([session(2), session(5)]),
      mirrors: () => false,
      attach,
    });
    expect([id, attach.mock.calls]).toEqual([5, [[5]]]);
  });

  it("leaves a phone that already mirrors a session alone", async () => {
    const attach = vi.fn();
    const list = vi.fn(() => Promise.resolve([session(5)]));
    const id = await mirrorDesktopSession({
      list,
      mirrors: () => true,
      attach,
    });
    expect([id, attach.mock.calls.length, list.mock.calls.length]).toEqual([
      null,
      0,
      0,
    ]);
  });

  it("opens no tab when the desktop has no session to mirror", async () => {
    const attach = vi.fn();
    const id = await mirrorDesktopSession({
      list: () => Promise.resolve([]),
      mirrors: () => false,
      attach,
    });
    expect([id, attach.mock.calls.length]).toEqual([null, 0]);
  });

  it("does not attach twice when a tab mirrored one while the list was in flight", async () => {
    const attach = vi.fn();
    let mirrored = false;
    const id = await mirrorDesktopSession({
      list: () => {
        mirrored = true;
        return Promise.resolve([session(5)]);
      },
      mirrors: () => mirrored,
      attach,
    });
    expect([id, attach.mock.calls.length]).toEqual([null, 0]);
  });
});
