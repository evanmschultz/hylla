// @vitest-environment jsdom

import {
  type DesktopSocket,
  desktopSocket,
} from "@/lib/remote/desktopSocket.test-support";
import { SHIPPED_MAX_FRAME } from "@/lib/remote/frameBound.test-support";
import { createRpcClient } from "@/lib/remote/rpcClient";
import * as real from "@tauri-apps/api/core";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, describe, expect, it, vi } from "vitest";
import * as shim from "./core";
import { installRpcLink } from "./link";
import {
  forgetDesktopListeners,
  isPhoneLocal,
  PhoneRefused,
  RemoteNotConnected,
  setRemoteInvoker,
} from "./routes";

afterEach(() => {
  setRemoteInvoker(null);
  forgetDesktopListeners();
  clearMocks();
});

/** The phone's real link to a desktop, installed as the phone installs it. */
function linked(): DesktopSocket {
  const desktop = desktopSocket();
  installRpcLink(
    createRpcClient(desktop.socket, { maxFrame: SHIPPED_MAX_FRAME }),
  );
  return desktop;
}

/** Each frame the desktop was sent, as `[command, arguments]`. */
const calls = (desktop: DesktopSocket) =>
  desktop.sent.map((f) => [f.cmd, f.kind === "CALL" ? f.args : undefined]);

describe("mobile invoke routing", () => {
  it("sends a phone-local command to the real invoke and a desktop command over the link", async () => {
    const local: string[] = [];
    mockIPC((cmd) => {
      local.push(cmd);
      return "local";
    });
    const desktop = linked();

    expect(await shim.invoke("plugin:store|get", { rid: 1 })).toBe("local");
    const dir = shim.invoke("get_launch_dir", { a: 1 });
    desktop.answer("remote");
    expect(await dir).toBe("remote");

    expect(local).toEqual(["plugin:store|get"]);
    expect(calls(desktop)).toEqual([["get_launch_dir", { a: 1 }]]);
  });

  it("rejects a desktop command with RemoteNotConnected naming it until a link is installed", async () => {
    mockIPC(() => {
      throw new Error("real invoke must not see a desktop command");
    });

    const err = await shim.invoke("pty_open").catch((e: unknown) => e);

    expect(err).toBeInstanceOf(RemoteNotConnected);
    expect((err as RemoteNotConnected).command).toBe("pty_open");
    expect((err as Error).message).toBe(
      "not connected to the computer: cannot run `pty_open`",
    );
  });

  it("refuses the desktop's reload lifecycle, secrets_* and ai_http_* before either invoker sees them", async () => {
    const local: string[] = [];
    mockIPC((cmd) => {
      local.push(cmd);
      return "local";
    });
    const desktop = linked();
    const logged = vi.spyOn(console, "error").mockImplementation(() => {});

    const refused = [
      "pty_detach_all",
      "pty_reap_unclaimed",
      "pty_reattach",
      "secrets_get",
      "secrets_get_all",
      "ai_http_stream",
    ];
    for (const cmd of refused) {
      const err = await shim.invoke(cmd).catch((e: unknown) => e);
      expect(err, cmd).toBeInstanceOf(PhoneRefused);
      expect((err as PhoneRefused).command).toBe(cmd);
    }
    // Said where a developer reads it too, since a caller may swallow it.
    expect(logged.mock.calls.map(([line]) => String(line))).toEqual(
      refused.map((cmd) => expect.stringContaining(`never runs \`${cmd}\``)),
    );
    // A phone calls the far end "the computer", in every reason it gives.
    for (const [line] of logged.mock.calls) {
      expect(String(line)).not.toMatch(/\bdesktop\b/i);
    }
    logged.mockRestore();
    expect(desktop.sent).toEqual([]);
    expect(local).toEqual([]);
    // Control: a desktop command that is not refused does reach the link.
    const close = shim.invoke("pty_close");
    desktop.answer(null);
    expect(await close).toBe(null);
    expect(calls(desktop).map(([cmd]) => cmd)).toEqual(["pty_close"]);
  });

  it("keeps exactly the plan's phone-local commands on the phone", () => {
    for (const cmd of [
      "plugin:store|load",
      "plugin:resources|close",
      "plugin:window|set_title",
      "plugin:webview|set_webview_zoom",
      "plugin:app|version",
      "plugin:os|platform",
      "plugin:clipboard-manager|write_text",
      "plugin:barcode-scanner|scan",
      "plugin:opener|open_url",
      "plugin:event|emit",
      "plugin:event|emit_to",
      "link_pair",
      "link_pair_cancel",
      "link_open",
      "link_path",
      "link_repin",
      "link_send",
      "link_close",
      "link_forget",
      "link_status",
      "link_device_public_key",
      "phone_unlock",
      "phone_lock_state",
      "question_link_take",
      "markup_stage",
      "markup_open",
      "markup_pending",
      "markup_read",
      "markup_discard",
      "plugin:hylla-markup|ink_available",
      "plugin:hylla-markup|ink_write",
      "plugin:hylla-markup|ink_read",
      "plugin:hylla-markup|ink_discard",
    ]) {
      expect(isPhoneLocal(cmd), cmd).toBe(true);
    }
    // The opened-link event is the phone's own, so its listener stays here.
    expect(
      isPhoneLocal("plugin:event|listen", { event: "hylla://question-link" }),
    ).toBe(true);
    for (const cmd of [
      "question_link_takex",
      "markup_openx",
      "plugin:hylla-markup|open",
      "plugin:hylla-markup|ink_writex",
      "plugin:hylla-markup|ink",
      "plugin:hylla-markup|ink_readx",
      "plugin:hylla-markup|ink_discardx",
      "ink_write",
      "ink_read",
      "ink_discard",
      // The start state of the keep switch is the computer's declaration.
      "hylla_handwriting_settings",
      "phone_unlockx",
      "phone_lock_statex",
      "phone_lock",
      "plugin:biometric|status",
      "plugin:biometricx|status",
      "link_other",
      "pty_open",
      "pty_reap_unclaimed",
      "plugin:event|listen",
      "plugin:event|unlisten",
      "plugin:opener|open_path",
      "plugin:resourcesx|close",
      "plugin:storefront|get",
      "plugin:fs|read_file",
    ]) {
      expect(isPhoneLocal(cmd), cmd).toBe(false);
    }
  });

  // The picture is on the iPad: sent over the link, the computer would be asked
  // for a file it has never held, or to delete one of its own by that name.
  it("reading and discarding a kept ink picture stay on the iPad and never reach the computer", async () => {
    const local: string[] = [];
    mockIPC((cmd) => {
      local.push(cmd);
      return null;
    });
    const desktop = linked();
    const path = "/data/ink/ink-1.png";

    await shim.invoke("plugin:hylla-markup|ink_read", { path });
    await shim.invoke("plugin:hylla-markup|ink_discard", { path });

    expect(local).toEqual([
      "plugin:hylla-markup|ink_read",
      "plugin:hylla-markup|ink_discard",
    ]);
    expect(desktop.sent).toEqual([]);
  });

  it("a barcode-scanner scan stays on the phone and never reaches the desktop invoker", async () => {
    const local: string[] = [];
    mockIPC((cmd) => {
      local.push(cmd);
      return { content: "hylla-pair:x", format: "QR_CODE" };
    });
    const desktop = linked();

    for (const cmd of [
      "plugin:barcode-scanner|scan",
      "plugin:barcode-scanner|cancel",
      "plugin:barcode-scanner|check_permissions",
      "plugin:barcode-scanner|request_permissions",
      "plugin:barcode-scanner|open_app_settings",
    ]) {
      expect(isPhoneLocal(cmd), cmd).toBe(true);
    }
    expect(isPhoneLocal("plugin:barcode-scannerx|scan")).toBe(false);

    expect(
      await shim.invoke("plugin:barcode-scanner|scan", {
        formats: ["QR_CODE"],
      }),
    ).toEqual({ content: "hylla-pair:x", format: "QR_CODE" });
    expect(local).toEqual(["plugin:barcode-scanner|scan"]);
    expect(desktop.sent).toEqual([]);
  });

  it("listens on the phone for events the phone itself emits and on the desktop for the rest", async () => {
    const local: string[] = [];
    mockIPC((cmd, args) => {
      local.push(`${cmd}:${(args as { event: string }).event}`);
      return 1;
    });
    const desktop = linked();

    for (const event of ["store://change", "hylla://prefs-changed"]) {
      await shim.invoke("plugin:event|listen", { event, handler: 0 });
      await shim.invoke("plugin:event|unlisten", { event, eventId: 1 });
    }
    const listening = shim.invoke("plugin:event|listen", {
      event: "pty://x",
      handler: 0,
    });
    desktop.answer(2);
    await listening;

    expect(local).toEqual([
      "plugin:event|listen:store://change",
      "plugin:event|unlisten:store://change",
      "plugin:event|listen:hylla://prefs-changed",
      "plugin:event|unlisten:hylla://prefs-changed",
    ]);
    expect(calls(desktop)).toEqual([
      ["plugin:event|listen", { event: "pty://x", handler: 0 }],
    ]);
  });

  it("re-exports every runtime export of the real core", () => {
    const shimExports: Record<string, unknown> = { ...shim };
    const realExports: Record<string, unknown> = { ...real };
    expect(Object.keys(shimExports).sort()).toEqual(
      Object.keys(realExports).sort(),
    );
    for (const [key, value] of Object.entries(realExports)) {
      if (key === "invoke") continue;
      expect(shimExports[key], key).toBe(value);
    }
    expect(shim.invoke).not.toBe(real.invoke);
  });
});
