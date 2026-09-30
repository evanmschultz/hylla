import { PhoneDrawerSection } from "@/modules/sidebar/PhoneDrawerSection";
import type { Tab } from "@/modules/tabs/lib/useTabs";
import type { RemoteTarget } from "@/modules/terminal/lib/remote-bridge";
import { useEffect, useMemo, useRef, useState } from "react";
import { PhoneTabBar } from "./PhoneTabBar";
import { phoneAreaOf, terminalToShow } from "./route";
import { TerminalsSheet } from "./TerminalsSheet";

type Props = {
  tabs: readonly Tab[];
  activeId: number;
  sidebarOpen: boolean;
  /** The app's own way to open a board or graph screen. */
  openFeature: (kind: "kanban" | "graph") => void;
  /** The app's own way to bring a tab forward. */
  jumpToTab: (id: number) => void;
  openNewTab: () => void;
  toggleSidebar: () => void;
  /** The paired computer, or null where none is paired. */
  desktop: { device: string; onAttach: (target: RemoteTarget) => void } | null;
};

/**
 * Everything the phone draws at the bottom and what each tap there does, in
 * one place, so the app hands over its own actions and nothing else: which
 * area a tap opens, and where Terminals goes, are decided here and tested
 * here, against the component the app actually renders.
 */
export function PhoneNav({
  tabs,
  activeId,
  sidebarOpen,
  openFeature,
  jumpToTab,
  openNewTab,
  toggleSidebar,
  desktop,
}: Props) {
  const [listOpen, setListOpen] = useState(false);
  const active = tabs.find((t) => t.id === activeId);
  // The terminal Terminals goes back to from another screen.
  const lastTerminal = useRef<number | null>(null);
  useEffect(() => {
    if (active?.kind === "terminal") lastTerminal.current = active.id;
  }, [active]);

  const showTerminals = () => {
    const to = terminalToShow(tabs, activeId, lastTerminal.current);
    if (to.kind === "tab") jumpToTab(to.id);
    else setListOpen(true);
  };
  const terminals = useMemo(
    () => tabs.filter((t) => t.kind === "terminal"),
    [tabs],
  );
  const computer = useMemo(
    () =>
      desktop
        ? {
            device: desktop.device,
            onAttach: (target: RemoteTarget) => {
              setListOpen(false);
              desktop.onAttach(target);
            },
          }
        : null,
    [desktop],
  );

  return (
    <>
      <PhoneTabBar
        current={phoneAreaOf(active)}
        sidebarOpen={sidebarOpen}
        onBoard={() => openFeature("kanban")}
        onTerminals={showTerminals}
        onGraph={() => openFeature("graph")}
        onSidebar={toggleSidebar}
      />
      <TerminalsSheet
        open={listOpen}
        onOpenChange={setListOpen}
        terminals={terminals}
        activeId={activeId}
        onPick={jumpToTab}
        onNew={openNewTab}
        computer={<PhoneDrawerSection desktop={computer} />}
      />
    </>
  );
}
