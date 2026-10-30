import { goBoardHome } from "@/lib/boardHome";
import type { FeatureKind } from "@/modules/tabs/lib/useTabs";
import { DEFAULT_PHONE_CONTEXT, PHONE_BARS, type PhoneContextId } from "./bar";
import { PhoneTabBar } from "./PhoneTabBar";
import { barStateOf } from "./route";
import type { TerminalsListProps } from "./TerminalsList";
import { useTerminalNews } from "./terminalNews";
import type { PhoneDrawerControl } from "./usePhoneDrawer";

type Props = {
  tabs: readonly { id: number; kind: string }[];
  activeId: number;
  /** What the phone is in, which names the bar's items. */
  context?: PhoneContextId;
  /** The app's own way to open a board or graph screen. */
  openFeature: (kind: FeatureKind) => void;
  /** The one drawer, which holds both the panels and the terminal list. */
  drawer: Pick<PhoneDrawerControl, "showing" | "toggle">;
  /** The terminals available in the shared drawer. */
  terminals: TerminalsListProps;
  /** Cards holding something this reader has not seen (`useBoardNews`). */
  boardNews?: number;
};

/**
 * The bar the phone draws at the bottom and what each tap there does, in one
 * place, so the app hands over its own actions and nothing else. Which items
 * show is the context's list; what each does is its declared action.
 *
 * What is new shows as a dot on the item for its place, never a count, and
 * goes once the reader goes there (DL-612): agents waiting or done on
 * Terminals, since they run in terminals (`terminalNews.ts`), and new
 * questions and comments on Board (`boardNews.ts`). The terminal drawer
 * keeps every terminal available, whether or not it has news.
 */
export function PhoneNav({
  tabs,
  activeId,
  context = DEFAULT_PHONE_CONTEXT,
  openFeature,
  drawer,
  boardNews = 0,
}: Props) {
  const active = tabs.find((t) => t.id === activeId);
  const terminalNews = useTerminalNews({
    listShown: drawer.showing === "terminals",
    onTab: active?.kind === "terminal" ? active.id : null,
  });
  const news: Record<string, boolean> = {
    terminals: terminalNews,
    board: boardNews > 0,
  };
  const items = PHONE_BARS[context].map((item) => ({
    item,
    state: barStateOf(item, active, drawer.showing),
    news: news[item.id] ?? false,
  }));
  return (
    <>
      <PhoneTabBar
        items={items}
        onTap={({ action }) => {
          if (action.kind === "drawer") {
            drawer.toggle(action.show);
            return;
          }
          openFeature(action.feature);
          // The board's item always goes to the board's home, closing a card
          // open on it, wherever the board was (developer, 2026-10-09).
          if (action.feature === "kanban") goBoardHome();
        }}
      />
    </>
  );
}
