import type { CloseInfo } from "@/lib/remote/frames";

/**
 * Why THIS phone's last connection failed, named as the desktop names the same
 * thing beside the device in its own settings (`FaultKind::name`, `pairing.rs`),
 * so one vocabulary answers "why will this device not connect" on both screens.
 *
 * The desktop's refusal is deliberately uniform on the wire, so a phone cannot
 * tell most noes apart — and must not pretend to. `refused` says the desktop
 * answered no and points at the screen that knows why. The one exception is
 * `removed`: told only to a phone that proved its key, after it was unpaired.
 */
export type FaultKind =
  | "refused"
  | "removed"
  | "desktopPaused"
  | "networkLost"
  | "phoneLocked"
  | "notPaired"
  | "phoneFault"
  | "unknown";

export function faultOf(close: CloseInfo | undefined): FaultKind {
  switch (close?.kind) {
    case "rejected":
      return "refused";
    case "device-removed":
      return "removed";
    case "desktop-paused":
      return "desktopPaused";
    default:
      return "networkLost";
  }
}

/**
 * The phone's own refusal to dial, by the native `LinkCommandError::kind`. A kind
 * this side does not name falls to the general phone fault and never to the
 * network, because a phone that never opened a socket cannot have lost one — and
 * the native message travels with it, so the unnamed case still says something true.
 * `unknown` is the native side saying it could not place the cause either; blaming
 * this phone for it would be as invented as blaming the network.
 */
export function faultOfPhone(kind: string): FaultKind {
  switch (kind) {
    case "locked":
      return "phoneLocked";
    case "not-paired":
      return "notPaired";
    case "unknown":
      return "unknown";
    default:
      return "phoneFault";
  }
}

/** Short label, because it sits under a status line that already said WHAT. */
const SAID: Record<FaultKind, string> = {
  refused: "Why: the computer refused this device. Check its settings.",
  removed: "Why: this computer removed this device. Pair again.",
  desktopPaused: "Why: the computer was holding every device off.",
  // A computer with no paired device left listens nowhere, so a phone it
  // removed while away cannot be told so and lands here.
  networkLost:
    "Why: this device could not reach the computer. If this computer removed this device, pair again.",
  phoneLocked: "Why: this device is locked.",
  notPaired: "Why: this device is not paired with a computer.",
  phoneFault: "Why: this device could not start the link.",
  unknown: "Why: this device could not tell what went wrong.",
};

export function faultText(fault: FaultKind | null): string | null {
  return fault === null ? null : SAID[fault];
}

/**
 * The headline when the phone itself is the cause, in place of one about the
 * desktop: it names the act that fixes it, which is on this phone.
 */
const PHONE_TITLE: Partial<Record<FaultKind, string>> = {
  phoneLocked: "Unlock this device to connect",
  notPaired: "This device is not paired",
  phoneFault: "This device can't start the link",
};

export function faultTitle(fault: FaultKind | null): string | null {
  return fault === null ? null : (PHONE_TITLE[fault] ?? null);
}
