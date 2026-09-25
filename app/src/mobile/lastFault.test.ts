import { CLOSE, decodeClose } from "@/lib/remote/frames";
import { describe, expect, it } from "vitest";
import {
  type FaultKind,
  faultOf,
  faultOfPhone,
  faultText,
  faultTitle,
} from "./lastFault";

/** Every `LinkCommandError::kind` in `mobile/src-tauri/src/link_commands.rs`. */
const NATIVE_KINDS = [
  "refused",
  "unreachable",
  "identity",
  "bad-link",
  "crypto",
  "not-paired",
  "corrupt-pin",
  "unstorable-timeout",
  "not-open",
  "raw-body-required",
  "locked",
] as const;

describe("why this phone's last connection failed", () => {
  it("tells a desktop that answered no from one that was never reached", () => {
    expect(faultOf(decodeClose(CLOSE.REJECTED, "rejected"))).toBe("refused");
    expect(faultOf(decodeClose(CLOSE.PAUSED, "desktop_paused"))).toBe(
      "desktopPaused",
    );
    // 1006 is the phone's own "the link failed"; nothing answered it.
    expect(faultOf(decodeClose(1006, "websocket failed"))).toBe("networkLost");
    expect(faultOf(undefined)).toBe("networkLost");
  });

  // The desktop's refusal is uniform on the wire by design, so a cause the
  // phone cannot see must never be invented into this vocabulary.
  it("names no cause behind a refusal", () => {
    const kinds: FaultKind[] = [
      "refused",
      "desktopPaused",
      "networkLost",
      "phoneLocked",
      "notPaired",
      "phoneFault",
    ];
    for (const kind of kinds) {
      const text = faultText(kind) ?? "";
      expect(text).not.toMatch(/key/i);
      expect(text.startsWith("Why: ")).toBe(true);
    }
    expect(faultText(null)).toBe(null);
  });

  // The native vocabulary is the phone's own, and it grows; the ONE answer that
  // can be wrong for all of it is a network this phone never touched.
  it("never reports a failure this phone raised itself as a lost network", () => {
    for (const kind of NATIVE_KINDS) {
      if (kind === "unreachable") continue;
      expect(faultOfPhone(kind)).not.toBe("networkLost");
      expect(faultTitle(faultOfPhone(kind))).not.toBe(null);
    }
    expect(faultOfPhone("locked")).toBe("phoneLocked");
    expect(faultOfPhone("not-paired")).toBe("notPaired");
    // A kind minted after this file was written still lands on the phone.
    expect(faultOfPhone("a-kind-nobody-here-has-seen")).toBe("phoneFault");
  });

  // A headline about the desktop belongs to the desktop's own faults.
  it("gives a phone-side headline only to phone-side faults", () => {
    expect(faultTitle("refused")).toBe(null);
    expect(faultTitle("desktopPaused")).toBe(null);
    expect(faultTitle("networkLost")).toBe(null);
    expect(faultTitle(null)).toBe(null);
  });
});
