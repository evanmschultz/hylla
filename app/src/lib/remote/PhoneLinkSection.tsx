import { useSyncExternalStore } from "react";
import { LinkDot } from "./LinkDot";
import { linkPanel, onLinkPanel } from "./linkStatus";

/**
 * The phone's link to its desktop, as its sidebar shows it (DL-578 item 2):
 * the dot and its state, and one tap in, the key, Pause and Forget. Nothing
 * is shown over the screen while the link is up, so this is where they are.
 * Draws nothing where no phone link is (the desktop build).
 */
export function PhoneLinkSection() {
  const link = useSyncExternalStore(onLinkPanel, linkPanel);
  if (link === null) return null;
  return (
    <span data-testid="phone-drawer-link" data-link-place className="mr-auto">
      <LinkDot
        tone={link.tone}
        label={link.label}
        detail={link.detail}
        actions={link.actions}
        touch
        align="start"
      />
    </span>
  );
}
