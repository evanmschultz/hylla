/**
 * The graph and the terminal list on a device the computer removed. The
 * phone build's page shows them only over a board saved from a paired
 * computer, so this mounts the same components with the same removal:
 * everything drawn is the components' own, and nothing answers in place of
 * the computer.
 *
 * Served by Vite as source, as `compose.tsx` is.
 */
import GraphPage from "@/features/graph/GraphPage";
import { setLinkRemoved } from "@/lib/remote/linkStatus";
import { TerminalsList } from "@/modules/phoneNav/TerminalsList";
import type { Tab } from "@/modules/tabs/lib/useTabs";
import { createRoot } from "react-dom/client";

function host(testId: string, style: Partial<CSSStyleDeclaration>) {
  const el = document.createElement("div");
  el.setAttribute("data-testid", testId);
  Object.assign(el.style, {
    position: "fixed",
    top: "0",
    left: "0",
    bottom: "0",
    zIndex: "40",
    background: "var(--background)",
    ...style,
  });
  document.body.append(el);
  return el;
}

export function mountGraphOff(): void {
  setLinkRemoved(true);
  createRoot(host("graph-host", { right: "0" })).render(<GraphPage />);
}

/**
 * A tab whose shell never started, which must not be listed, and one showing
 * the computer's 2.
 */
const TABS = [
  {
    id: 1,
    kind: "terminal",
    spaceId: "s",
    title: "",
    paneTree: { kind: "leaf", id: 10 },
    activeLeafId: 10,
  },
  {
    id: 2,
    kind: "terminal",
    spaceId: "s",
    title: "Terminal 2",
    customTitle: "Terminal 2",
    paneTree: { kind: "leaf", id: 20 },
    activeLeafId: 20,
    remote: { connection: {}, sessionId: 2, shellPid: 200 },
  },
] as unknown as Tab[];

export function mountTerminalsOff(): void {
  setLinkRemoved(true);
  const nothing = () => {};
  // The drawer's width on a phone.
  createRoot(host("terminals-host", { width: "300px" })).render(
    <TerminalsList
      terminals={TABS}
      activeId={2}
      onPick={nothing}
      onNew={nothing}
      desktop={{ device: "iPhone", onAttach: nothing }}
      shells={{ of: () => null, subscribe: () => nothing }}
    />,
  );
}
