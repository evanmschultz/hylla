/**
 * The phone's chrome, alone, for a spec to lay out and drive in a real
 * browser: the header the phone build draws at the top, and the tab bar and
 * terminal list it draws at the bottom. The phone build's own page needs a
 * paired desktop; this mounts the same header and the same `PhoneNav` the app
 * renders, with a board, a graph and two terminals, and records every action
 * a tap hands back to the app.
 *
 * Served by Vite as source: a spec imports it into a page of the app, so the
 * app's own stylesheet lays it out.
 */
import { Header } from "@/modules/header";
import { PhoneNav } from "@/modules/phoneNav";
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
  { id: 2, kind: "terminal", spaceId: "s", title: "desktop 1", customTitle: "desktop 1", paneTree: leaf(2), activeLeafId: 20 },
] as Tab[];

function Chrome() {
  const [tabs, setTabs] = useState<Tab[]>(TABS);
  const [activeId, setActiveId] = useState(2);
  const [drawer, setDrawer] = useState(false);
  const note = (what: string) => window.__phoneNav.push(what);
  const open = (kind: "kanban" | "graph", title: string) => {
    note(`open ${kind}`);
    const found = tabs.find((t) => t.kind === kind);
    if (found) return setActiveId(found.id);
    const id = Math.max(...tabs.map((t) => t.id)) + 1;
    setTabs([...tabs, { id, kind, spaceId: "s", title } as Tab]);
    setActiveId(id);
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
      <main style={{ flex: 1 }} data-testid="phone-screen">
        {active?.title}
      </main>
      <PhoneNav
        tabs={tabs}
        activeId={activeId}
        sidebarOpen={drawer}
        openFeature={(kind) =>
          open(kind, kind === "kanban" ? "Board" : "Graph")
        }
        jumpToTab={(id) => {
          note(`jump ${id}`);
          setActiveId(id);
        }}
        openNewTab={() => note("new terminal")}
        toggleSidebar={() => {
          note("sidebar");
          setDrawer((d) => !d);
        }}
        desktop={null}
      />
    </div>
  );
}

/** Mounts the chrome over the whole page, as the phone frame sizes the app. */
export function mountPhoneNav(): void {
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
  createRoot(host).render(<Chrome />);
}
