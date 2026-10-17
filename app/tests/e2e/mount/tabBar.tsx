/**
 * The phone's tab bar under a page of the app that already shows a real
 * screen, the board's card: on the phone the shell lays the screen out above
 * it (`App.tsx`), and it steps aside while the keyboard or the bar over the
 * keyboard stands. The phone build's own page needs a paired desktop, so this
 * draws the app's own bar, which says its height on the page's root, and the
 * board page is framed to end on its top edge, as the shell's screen does.
 *
 * `safeBottom` is the home indicator's inset, which the shell pads under the
 * tab bar and gives up to the bar over the keyboard (`MobileShell`): 21 px on
 * an iPhone held sideways.
 *
 * Served by Vite as source, as `keyboardBar.tsx` is.
 */
import { DEFAULT_PHONE_CONTEXT, PHONE_BARS } from "@/modules/phoneNav/bar";
import { PhoneTabBar } from "@/modules/phoneNav/PhoneTabBar";
import { createRoot } from "react-dom/client";

/** The inset under the tab bar while it stands, none while it is hidden. */
const UNDER_BAR =
  "min(var(--safe-bottom, 0px), var(--phone-tab-bar-height, 0px) * 1000)";

const FRAME_CSS = `
[data-testid="tab-bar-host"] {
  position: fixed;
  left: 0;
  right: 0;
  bottom: calc(var(--vv-bottom, 0px) + ${UNDER_BAR});
  z-index: 50;
}
#kanban-root {
  height: calc(
    var(--vv-height, 100dvh) - var(--phone-tab-bar-height, 0px) - ${UNDER_BAR}
  );
}
`;

export function mountTabBar(safeBottom = 0): void {
  document.documentElement.style.setProperty(
    "--safe-bottom",
    `${safeBottom}px`,
  );
  const style = document.createElement("style");
  style.textContent = FRAME_CSS;
  document.head.append(style);
  const host = document.createElement("div");
  host.setAttribute("data-testid", "tab-bar-host");
  document.body.append(host);
  createRoot(host).render(
    <PhoneTabBar
      items={PHONE_BARS[DEFAULT_PHONE_CONTEXT].map((item) => ({
        item,
        state: { current: item.id === "board", expanded: undefined },
      }))}
      onTap={() => {}}
    />,
  );
}
