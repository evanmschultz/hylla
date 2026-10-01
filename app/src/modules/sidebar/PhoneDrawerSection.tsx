import type { RemoteTarget } from "@/modules/terminal/lib/remote-bridge";
import { DesktopSessions } from "./DesktopSessions";
import type { DesktopSessionInfo } from "./lib/desktopSession";

type Props = {
  /** Null where no desktop is paired: there are no desktop sessions to list. */
  desktop: { device: string; onAttach: (target: RemoteTarget) => void } | null;
  /** Whether a desktop session already has a tab on this phone. */
  isOpenHere: (session: DesktopSessionInfo) => boolean;
};

/**
 * The paired computer's terminals, as the phone's terminal list shows them.
 * They sit with the phone's own terminals rather than in the sidebar, so every
 * terminal is found in one place.
 */
export function PhoneDrawerSection({ desktop, isOpenHere }: Props) {
  if (!desktop) return null;
  return (
    <div className="flex shrink-0 flex-col gap-2 border-t border-border/60 p-2">
      <DesktopSessions
        device={desktop.device}
        onAttach={desktop.onAttach}
        isOpenHere={isOpenHere}
      />
    </div>
  );
}
