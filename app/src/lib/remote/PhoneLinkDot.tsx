import type { JSX } from "react";
import { LinkDot } from "./LinkDot";
import {
  type PairingStatus,
  type PhoneLinkClient,
  tauriPhoneLinkClient,
  usePhoneLink,
} from "./phoneLink";

/**
 * The desktop's half of the phone indicator, in the spirit of the system
 * microphone dot: it appears while a phone is on the link — or while the user
 * is holding that link — and is absent the rest of the time, because a dot
 * that is always lit says nothing. Pause and Revoke sit one tap in, so the
 * desktop can end a phone's reach without walking to the settings panel.
 */
export function PhoneLinkDot({
  client = tauriPhoneLinkClient,
  onRevoke,
  always = false,
  pairing,
}: {
  client?: PhoneLinkClient;
  /** Absent where unpairing does not belong; Revoke is then not offered. */
  onRevoke?: (deviceId: string) => void;
  /**
   * Shown even with nothing on the link, for the pairing panel: someone who
   * opened it to manage phones is owed the hold before one dials in.
   */
  always?: boolean;
  /**
   * Whether Pairing listens, where the host knows. A green dot over a link
   * that is off or broken says the opposite of the truth.
   */
  pairing?: PairingStatus;
} = {}): JSX.Element | null {
  const { live, paused, hold, error } = usePhoneLink(client);

  if (!always && !paused && live.length === 0) return null;

  if (
    pairing !== undefined &&
    pairing !== "on" &&
    !paused &&
    live.length === 0
  ) {
    const off = pairing === "off";
    return (
      <span className="flex shrink-0 items-center" data-testid="phone-link">
        <LinkDot
          tone={off ? "off" : "fault"}
          label={off ? "Pairing off" : "Pairing error"}
          detail={
            off
              ? ["No device can reach this computer.", "Turn Pairing on below."]
              : [
                  "Pairing is on but not listening.",
                  "The reason is under the switch.",
                ]
          }
        />
      </span>
    );
  }

  const names = live.map((c) => c.label || c.deviceId);
  const label = paused
    ? "Devices paused"
    : live.length === 0
      ? pairing === "on"
        ? "Waiting for your device"
        : "No device connected"
      : live.length === 1
        ? `${names[0]} connected`
        : `${live.length} devices connected`;

  return (
    <span className="flex shrink-0 items-center" data-testid="phone-link">
      <LinkDot
        // Green means a phone is on the link; an empty link is not news.
        tone={paused || live.length === 0 ? "off" : "live"}
        label={label}
        detail={[
          // The hold is process state, not a stored setting: it is the mic-mute
          // gesture, answered here and now. Persisting it would keep phones off
          // after a restart with nothing on screen saying why, so the honest
          // move is to say how long it lasts where it is pressed.
          paused
            ? "No device can reach this computer until you resume, or until Hylla restarts."
            : names.length === 0
              ? "No device is on the link."
              : "On the link now:",
          ...names,
          ...(error === null ? [] : [error]),
        ]}
        actions={[
          paused
            ? { label: "Resume", onClick: () => hold(false) }
            : { label: "Pause", onClick: () => hold(true) },
          ...(onRevoke && live.length === 1
            ? [
                {
                  label: "Revoke",
                  destructive: true,
                  onClick: () => onRevoke(live[0].deviceId),
                },
              ]
            : []),
        ]}
      />
    </span>
  );
}
