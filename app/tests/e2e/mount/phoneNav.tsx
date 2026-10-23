/**
 * The phone's chrome, alone, for a spec to lay out and drive in a real
 * browser: the tab bar at the bottom (the phone has no top bar, DL-556 item
 * 1), and the one drawer it opens, inside the same layout and sheet the app
 * uses. The phone build's own page needs a paired desktop; this mounts the
 * same pieces with a board, a graph and two terminals, and records every
 * action a tap hands back to the app.
 *
 * `news` puts agents waiting and runs done into the app's own agent store, as
 * the terminals report them, and a count of new cards on the board, so the
 * counts and the terminal picker can be seen.
 *
 * Served by Vite as source: a spec imports it into a page of the app, so the
 * app's own stylesheet lays it out.
 */
// The phone build's own sheet of phone rules, as its entry loads it: the bar
// lays its items out sideways from it.
import "@/mobile/phoneInputs.css";
import { WorkspaceLayout } from "@/app/WorkspaceLayout";
import { type LinkStatus, setLinkStatus } from "@/lib/remote/linkStatus";
import { loadKeptComputerName } from "@/mobile/computerName";
import { KeyboardBar } from "@/mobile/KeyboardKeysBar";
import { useAgentStore } from "@/modules/agents/store/agentStore";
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
  {
    id: 1,
    kind: "terminal",
    spaceId: "s",
    title: "shell",
    paneTree: leaf(1),
    activeLeafId: 10,
  },
  // Shows the computer's terminal 1; the tab above is one this phone started.
  {
    id: 2,
    kind: "terminal",
    spaceId: "s",
    title: "Terminal 1",
    customTitle: "Terminal 1",
    paneTree: leaf(2),
    activeLeafId: 20,
    remote: { connection: {}, sessionId: 1, shellPid: 100 },
  },
  {
    id: 3,
    kind: "terminal",
    spaceId: "s",
    title: "Quiet terminal",
    customTitle: "Quiet terminal",
    paneTree: leaf(3),
    activeLeafId: 30,
    remote: { connection: {}, sessionId: 4, shellPid: 101 },
  },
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
  minPx: 0,
  maxSize: "0px",
  collapsedSize: 0,
  onResize: () => {},
  onSizedByPerson: () => {},
  wantedPx: () => 0,
  openByPerson: () => false,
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

type Invoke = (cmd: string, args?: Record<string, unknown>) => Promise<unknown>;

/** The paired computer, as `MobileApp` hands its fingerprint to the store read. */
const FINGERPRINT = "e2e-paired-computer";
/** The store's handle for `hylla-mobile.json` on this page. */
const PHONE_STORE_RID = 7001;

/**
 * The phone's own store as a phone paired with `computer` keeps it, so the
 * product's read (`loadKeptComputerName`) finds the name as it does at launch
 * (DL-686 item 3). Null keeps no name: a computer that never said it.
 */
function keepInPhoneStore(computer: string | null): void {
  const internals = (
    window as unknown as { __TAURI_INTERNALS__: { invoke: Invoke } }
  ).__TAURI_INTERNALS__;
  const rest = internals.invoke;
  internals.invoke = async (cmd, args) => {
    if (cmd === "plugin:store|load" && args?.path === "hylla-mobile.json")
      return PHONE_STORE_RID;
    if (cmd === "plugin:store|get" && args?.rid === PHONE_STORE_RID)
      return args.key === "computer_names" && computer !== null
        ? [{ [FINGERPRINT]: computer }, true]
        : [null, false];
    return rest(cmd, args);
  };
}

/** What is new, per terminal tab, and on the board. */
export type PhoneNews = { terminals: Record<number, number>; board: number };

/** Each count as notices of finished runs in that tab, unread. */
function seedNews(news: PhoneNews): void {
  useAgentStore.setState({
    notifications: Object.entries(news.terminals).flatMap(([tab, n]) =>
      Array.from({ length: n }, (_, i) => ({
        id: `seed-${tab}-${i}`,
        source: "terminal" as const,
        leafId: Number(tab) * 10,
        tabId: Number(tab),
        agent: "claude",
        kind: "finished" as const,
        at: Date.now(),
        read: false,
      })),
    ),
  });
}

function Chrome({ field, boardNews }: { field: boolean; boardNews: number }) {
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
        terminals={{
          terminals: tabs.filter((t) => t.kind === "terminal"),
          activeId,
          onPick: (id: number) => {
            note(`jump ${id}`);
            setActiveId(id);
          },
          onNew: () => note("new terminal"),
          desktop: null,
          shells: SHELLS,
        }}
        boardNews={boardNews}
      />
      {field && <KeyboardBar />}
    </div>
  );
}

/**
 * Mounts the chrome over the whole page, as the phone frame sizes the app.
 *
 * @param field a screen with a field and the bar above the keyboard
 * @param news what is new in the terminals and on the board
 * @param link the phone's link to the computer: live by default, because the
 *   phone draws this chrome over a live link and a terminal it shows is on
 *   screen only then
 * @param computer the paired computer's name the phone kept from pairing, or
 *   null for a computer that never said its name
 */
export async function mountPhoneNav({
  field = false,
  news = { terminals: {}, board: 0 },
  link = "live",
  computer,
}: {
  field?: boolean;
  news?: PhoneNews;
  link?: LinkStatus;
  computer: string | null;
}): Promise<void> {
  window.__phoneNav = [];
  keepInPhoneStore(computer);
  // Read before anything draws, as the phone's launch reads it.
  await loadKeptComputerName(FINGERPRINT);
  setLinkStatus(link);
  seedNews(news);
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
  createRoot(host).render(<Chrome field={field} boardNews={news.board} />);
}
