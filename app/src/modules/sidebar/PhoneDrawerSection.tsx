import type { RemoteTarget } from "@/modules/terminal/lib/remote-bridge";
import { DesktopSessions } from "./DesktopSessions";

type Props = {
  /** Null where no desktop is paired: there are no desktop sessions to list. */
  desktop: { device: string; onAttach: (target: RemoteTarget) => void } | null;
};

/**
 * The drawer's reach beyond panels: the paired desktop's terminals.
 * Graph and Board are registry panels now, so the phone and the desktop read
 * ONE list and cannot drift apart again.
 */
export function PhoneDrawerSection({ desktop }: Props) {
  if (!desktop) return null;
  return (
    <div className="flex shrink-0 flex-col gap-2 border-t border-border/60 p-2">
      <DesktopSessions device={desktop.device} onAttach={desktop.onAttach} />
    </div>
  );
}
