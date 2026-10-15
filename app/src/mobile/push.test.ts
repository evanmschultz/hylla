// @vitest-environment jsdom

import { desktopSocket } from "@/lib/remote/desktopSocket.test-support";
import { SHIPPED_MAX_FRAME } from "@/lib/remote/frameBound.test-support";
import { createRpcClient } from "@/lib/remote/rpcClient";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, describe, expect, it, vi } from "vitest";
import { PUSH_REGISTER, PUSH_TOKEN, registerPush } from "./push";

const REGISTRATION = {
  token: "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff",
  environment: "sandbox",
} as const;

/**
 * The phone shell's answer to its token command, at the IPC boundary
 * (`push_device_token` in `mobile/src-tauri/src/push.rs`), and every command
 * the webview asked the shell for.
 */
function shell(answer: () => unknown): string[] {
  const asked: string[] = [];
  mockIPC((cmd) => {
    asked.push(cmd);
    if (cmd === PUSH_TOKEN) return answer();
    throw new Error(`the phone shell was asked for ${cmd}`);
  });
  return asked;
}

/** The desktop at the far end of a real link, and the link to it. */
function desktop() {
  const socket = desktopSocket();
  return {
    socket,
    link: createRpcClient(socket.socket, { maxFrame: SHIPPED_MAX_FRAME }),
  };
}

const calls = (d: ReturnType<typeof desktop>) =>
  d.socket.sent.map((f) => [f.cmd, f.kind === "CALL" ? f.args : undefined]);

afterEach(() => {
  vi.restoreAllMocks();
  clearMocks();
});

describe("registering this phone for Apple push", () => {
  it("hands the desktop exactly what the phone shell returned", async () => {
    const asked = shell(() => REGISTRATION);
    const d = desktop();

    const registering = registerPush(d.link);
    await vi.waitFor(() => expect(d.socket.sent).toHaveLength(1));
    d.socket.answer(null);

    expect(await registering).toBe(null);
    expect(asked).toEqual([PUSH_TOKEN]);
    expect(calls(d)).toEqual([[PUSH_REGISTER, REGISTRATION]]);
  });

  it("sends the desktop nothing for the person's own no, and names it as their choice", async () => {
    const logged = vi.spyOn(console, "error").mockImplementation(() => {});
    shell(() => Promise.reject({ kind: "denied", message: "no" }));
    const d = desktop();

    expect(await registerPush(d.link)).toEqual({ kind: "denied" });
    expect(d.socket.sent).toEqual([]);
    expect(logged).not.toHaveBeenCalled();
  });

  it("stays quiet where there is no native push side at all", async () => {
    const logged = vi.spyOn(console, "error").mockImplementation(() => {});
    shell(() => Promise.reject({ kind: "unsupported", message: "no" }));
    const d = desktop();

    expect(await registerPush(d.link)).toBe(null);
    expect(d.socket.sent).toEqual([]);
    expect(logged).not.toHaveBeenCalled();
  });

  it("hands back every other refusal from the phone with its reason, and never throws", async () => {
    const logged = vi.spyOn(console, "error").mockImplementation(() => {});
    for (const kind of ["refused", "unreadable"]) {
      shell(() =>
        Promise.reject({
          kind,
          message: "the app's delegate could not be reached",
        }),
      );
      const d = desktop();
      expect(await registerPush(d.link)).toEqual({
        kind: "failed",
        why: "the app's delegate could not be reached",
      });
      expect(d.socket.sent).toEqual([]);
    }
    expect(logged).toHaveBeenCalledTimes(2);
  });

  it("hands back the desktop's refusal to keep the token, and never throws", async () => {
    const logged = vi.spyOn(console, "error").mockImplementation(() => {});
    shell(() => REGISTRATION);
    const refusing = desktop();
    const registering = registerPush(refusing.link);
    await vi.waitFor(() => expect(refusing.socket.sent).toHaveLength(1));
    refusing.socket.refuse(`"${PUSH_REGISTER}" is not declared`);

    const notice = await registering;
    expect(notice?.kind).toBe("failed");
    expect(notice?.kind === "failed" && notice.why).toBe(
      `the computer did not keep it: "${PUSH_REGISTER}" is not declared`,
    );
    expect(logged).toHaveBeenCalledTimes(1);
  });

  it("a refusal with no readable message still says what failed", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    shell(() => Promise.reject("boom"));
    const notice = await registerPush(desktop().link);
    expect(notice).toEqual({ kind: "failed", why: "boom" });
  });
});
