import type { FeatureKind } from "@/modules/tabs/lib/useTabs";
import { DEFAULT_PHONE_CONTEXT, PHONE_BARS, type PhoneContextId } from "./bar";
import { PhoneTabBar } from "./PhoneTabBar";
import { barStateOf } from "./route";
import type { PhoneDrawerControl } from "./usePhoneDrawer";

type Props = {
  /** A file tab's path says whether a board card opened it (`screenOf`). */
  tabs: readonly { id: number; kind: string; path?: string }[];
  activeId: number;
  /** What the phone is in, which names the bar's items. */
  context?: PhoneContextId;
  /** The app's own way to open a board or graph screen. */
  openFeature: (kind: FeatureKind) => void;
  /** The one drawer, which holds both the panels and the terminal list. */
  drawer: Pick<PhoneDrawerControl, "showing" | "toggle">;
};

/**
 * The bar the phone draws at the bottom and what each tap there does, in one
 * place, so the app hands over its own actions and nothing else. Which items
 * show is the context's list; what each does is its declared action.
 */
export function PhoneNav({
  tabs,
  activeId,
  context = DEFAULT_PHONE_CONTEXT,
  openFeature,
  drawer,
}: Props) {
  const active = tabs.find((t) => t.id === activeId);
  const items = PHONE_BARS[context].map((item) => ({
    item,
    state: barStateOf(item, active, drawer.showing),
  }));
  return (
    <PhoneTabBar
      items={items}
      onTap={({ action }) => {
        if (action.kind === "feature") openFeature(action.feature);
        else drawer.toggle(action.show);
      }}
    />
  );
}
