// @vitest-environment jsdom

import { desktopSocket } from "@/lib/remote/desktopSocket.test-support";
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
  return { socket, link: createRpcClient(socket.socket) };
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
    await registering;

    expect(asked).toEqual([PUSH_TOKEN]);
    expect(calls(d)).toEqual([[PUSH_REGISTER, REGISTRATION]]);
  });

  it("stays quiet for the person's own no, and sends the desktop nothing", async () => {
    const logged = vi.spyOn(console, "error").mockImplementation(() => {});
    const sent: unknown[] = [];
    for (const kind of ["denied", "unsupported"]) {
      shell(() => Promise.reject({ kind, message: "no" }));
      const d = desktop();
      await registerPush(d.link);
      sent.push(...d.socket.sent);
    }
    expect(sent).toEqual([]);
    expect(logged).not.toHaveBeenCalled();
  });

  it("logs a refusal from the phone or the desktop, and never throws", async () => {
    const logged = vi.spyOn(console, "error").mockImplementation(() => {});
    shell(() => Promise.reject({ kind: "refused", message: "Apple said no" }));
    const refusedByPhone = desktop();
    await registerPush(refusedByPhone.link);
    expect(refusedByPhone.socket.sent).toEqual([]);

    shell(() => REGISTRATION);
    const refusing = desktop();
    const registering = registerPush(refusing.link);
    await vi.waitFor(() => expect(refusing.socket.sent).toHaveLength(1));
    refusing.socket.refuse(`"${PUSH_REGISTER}" is not declared`);
    await registering;

    expect(logged).toHaveBeenCalledTimes(2);
  });
});
