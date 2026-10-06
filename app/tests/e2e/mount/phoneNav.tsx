/**
 * The phone's chrome, alone, for a spec to lay out and drive in a real
 * browser: the header the phone build draws at the top, the tab bar at the
 * bottom, and the one drawer both open, inside the same layout and sheet the
 * app uses. The phone build's own page needs a paired desktop; this mounts the
 * same pieces with a board, a graph and two terminals, and records every
 * action a tap hands back to the app.
 *
 * Served by Vite as source: a spec imports it into a page of the app, so the
 * app's own stylesheet lays it out.
 */
import { WorkspaceLayout } from "@/app/WorkspaceLayout";
import { KeyboardBar } from "@/mobile/KeyboardKeysBar";
import { Header } from "@/modules/header";
import { PhoneNav, terminalsPanel, usePhoneDrawer } from "@/modules/phoneNav";
import { PhoneDrawer } from "@/modules/sidebar/PhoneDrawer";
import {
  type HyllaSidebarPanel,
  SIDEBAR_PANELS,
  type SidebarPanelContext,
} from "@/modules/sidebar/panels";
import type { Tab } from "@/modules/tabs";
import { createRef, useState } from "react";
import { createRoot } from "react-dom/client";

declare global {
  interface Window {
    __phoneNav: string[];
  }
}

const leaf = (id: number) => ({ kind: "leaf" as const, id: id * 10 });

const TABS: Tab[] = [
  { id: 1, kind: "terminal", spaceId: "s", title: "shell", paneTree: leaf(1), activeLeafId: 10 },
  // Shows the computer's terminal 1; the tab above is one this phone started.
  { id: 2, kind: "terminal", spaceId: "s", title: "Terminal 1", customTitle: "Terminal 1", paneTree: leaf(2), activeLeafId: 20, remote: { connection: {}, sessionId: 1, shellPid: 100 } },
] as unknown as Tab[];

/** The started terminal's shell, as the computer numbers it. */
const SHELLS = {
  of: (leafId: number) => (leafId === 10 ? 3 : null),
  subscribe: () => () => {},
};

const named = (p: HyllaSidebarPanel): HyllaSidebarPanel => ({
  ...p,
  badge: undefined,
  render: () => <p className="p-3 text-sm">{`${p.label} panel`}</p>,
});
const PANELS = SIDEBAR_PANELS.map(named);

// The layout's docked sidebars; the phone never draws them.
const unused = {
  panelRef: createRef<never>(),
  defaultSize: "0px",
  minSize: "0px",
  maxSize: "0px",
  collapsedSize: 0,
  onResize: () => {},
  content: null,
};

/**
 * A screen with a field to type in, and the bar the phone's shell stands
 * above the keyboard for it (`MobileShell`).
 */
function TypingScreen({ title }: { title?: string }) {
  return (
    <div data-testid="phone-screen" className="flex flex-col gap-2 p-3">
      <span>{title}</span>
      <textarea aria-label="Notes" className="rounded-md border p-2" />
    </div>
  );
}

function Chrome({ field }: { field: boolean }) {
  const [tabs, setTabs] = useState<Tab[]>(TABS);
  const [activeId, setActiveId] = useState(2);
  const [open, setOpen] = useState(false);
  const drawer = usePhoneDrawer(open, (o) => {
    window.__phoneNav.push(o ? "drawer open" : "drawer shut");
    setOpen(o);
  });
  const note = (what: string) => window.__phoneNav.push(what);
  const openFeature = (kind: "kanban" | "graph") => {
    note(`open ${kind}`);
    const found = tabs.find((t) => t.kind === kind);
    if (found) return setActiveId(found.id);
    const id = Math.max(...tabs.map((t) => t.id)) + 1;
    const title = kind === "kanban" ? "Board" : "Graph";
    setTabs([...tabs, { id, kind, spaceId: "s", title } as Tab]);
    setActiveId(id);
  };
  const after =
    <A extends unknown[]>(fn: (...a: A) => void) =>
    (...a: A) => {
      fn(...a);
      setOpen(false);
    };
  const active = tabs.find((t) => t.id === activeId);
  return (
    <div
      data-testid="phone-chrome"
      style={{ display: "flex", flexDirection: "column", height: "100%" }}
    >
      <Header
        tabs={tabs}
        activeId={activeId}
        onSelect={setActiveId}
        onNew={() => note("new tab")}
        onNewBlock={() => {}}
        onNewPrivate={() => {}}
        onNewPreview={() => {}}
        onNewEditor={() => {}}
        onNewGitGraph={() => {}}
        onClose={() => {}}
        onPin={() => {}}
        onRename={() => {}}
        onSetLaunch={() => {}}
        onReorder={() => {}}
        onToggleSidebar={() => note("sidebar from header")}
        onOpenCommandPalette={() => note("commands")}
        onOpenGraph={() => note("graph from header")}
        onActivateAgent={() => {}}
        onActivateLocalAgent={() => {}}
        onOpenSettings={() => note("settings")}
        spaceSwitcher={() => null}
        onOpenSpaces={() => {}}
        searchTarget={null as never}
        searchRef={createRef()}
        onOverrideLanguage={() => {}}
        touch
      />
      <main style={{ flex: 1, minHeight: 0, display: "flex" }}>
        <WorkspaceLayout
          compact
          drawerOpen={open}
          onDrawerOpenChange={setOpen}
          docked={[
            { id: "a", ...unused },
            { id: "b", ...unused },
          ]}
          drawer={
            <PhoneDrawer
              primary={{
                panels: PANELS.filter((p) => p.group === "primary"),
                activeView: "explorer",
              }}
              secondary={{
                panels: PANELS.filter((p) => p.group === "secondary"),
                activeView: null,
              }}
              lead={[
                terminalsPanel({
                  terminals: tabs.filter((t) => t.kind === "terminal"),
                  activeId,
                  onPick: after((id: number) => {
                    note(`jump ${id}`);
                    setActiveId(id);
                  }),
                  onNew: after(() => note("new terminal")),
                  desktop: null,
                  shells: SHELLS,
                }),
              ]}
              ctx={{} as SidebarPanelContext}
              pick={drawer.view}
              onPick={drawer.pick}
              onSelectView={() => {}}
            />
          }
          workspace={
            field ? (
              <TypingScreen title={active?.title} />
            ) : (
              <div data-testid="phone-screen">{active?.title}</div>
            )
          }
        />
      </main>
      <PhoneNav
        tabs={tabs}
        activeId={activeId}
        openFeature={openFeature}
        drawer={drawer}
      />
      {field && <KeyboardBar />}
    </div>
  );
}

/**
 * Mounts the chrome over the whole page, as the phone frame sizes the app.
 *
 * @param field a screen with a field and the bar above the keyboard
 */
export function mountPhoneNav({ field = false }: { field?: boolean } = {}): void {
  window.__phoneNav = [];
  const host = document.createElement("div");
  // Above the page it mounts on, and below the sheets the chrome opens, which
  // portal to the body at z-50 as they do in the app.
  Object.assign(host.style, {
    position: "fixed",
    inset: "0",
    zIndex: "1",
    background: "var(--background)",
  });
  document.body.append(host);
  createRoot(host).render(<Chrome field={field} />);
}
