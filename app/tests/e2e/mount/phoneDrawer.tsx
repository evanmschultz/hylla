/**
 * The phone's drawer, alone, for a spec to lay out in a real browser. The phone
 * build's own page needs a paired desktop; this mounts the same component with
 * the shipped panel list and the phone's terminal list first, each sidebar
 * panel drawing only its name.
 *
 * Served by Vite as source: a spec imports it into a page of the app, so the
 * app's own stylesheet lays it out.
 */
import { terminalsPanel } from "@/modules/phoneNav";
import { PhoneDrawer } from "@/modules/sidebar/PhoneDrawer";
import {
  type HyllaSidebarPanel,
  SIDEBAR_PANELS,
  type SidebarPanelContext,
} from "@/modules/sidebar/panels";
import { useState } from "react";
import { createRoot } from "react-dom/client";

const named = (p: HyllaSidebarPanel): HyllaSidebarPanel => ({
  ...p,
  badge: undefined,
  render: () => <p className="p-3 text-sm">{p.label}</p>,
});

function Drawer() {
  const [pick, setPick] = useState<string | null>(null);
  const panels = SIDEBAR_PANELS.map(named);
  return (
    <PhoneDrawer
      primary={{
        panels: panels.filter((p) => p.group === "primary"),
        activeView: "explorer",
      }}
      secondary={{
        panels: panels.filter((p) => p.group === "secondary"),
        activeView: null,
      }}
      lead={[
        terminalsPanel({
          terminals: [],
          activeId: 0,
          onPick: () => {},
          onNew: () => {},
          desktop: null,
          shells: { of: () => null, subscribe: () => () => {} },
        }),
      ]}
      ctx={{} as SidebarPanelContext}
      pick={pick}
      onPick={setPick}
      onSelectView={() => {}}
    />
  );
}

/** Mounts the drawer at the phone's drawer width, as its sheet sizes it. */
export function mountPhoneDrawer(): void {
  const host = document.createElement("div");
  host.setAttribute("data-testid", "phone-drawer");
  // The drawer sheet's own box: 85% of the screen, at most 24rem, full height.
  Object.assign(host.style, {
    position: "fixed",
    inset: "0 auto 0 0",
    width: "85%",
    maxWidth: "24rem",
    zIndex: "1000",
    display: "flex",
    flexDirection: "column",
    background: "var(--background)",
  });
  document.body.append(host);
  createRoot(host).render(<Drawer />);
}
