import {
  BackArrow,
  BarLinkDot,
  TerminalPicker,
} from "@/devOptions/UiOptionParts";
import {
  clearBoardNotices,
  useSampleNotices,
  useUiOptions,
} from "@/devOptions/uiOptions";
import { desktopSession } from "@/modules/sidebar/lib/desktopSession";
import { PhoneDrawerSection } from "@/modules/sidebar/PhoneDrawerSection";
import type { FeatureKind } from "@/modules/tabs/lib/useTabs";
import { useState } from "react";
import { DEFAULT_PHONE_CONTEXT, PHONE_BARS, type PhoneContextId } from "./bar";
import { PhoneTabBar } from "./PhoneTabBar";
import { barStateOf } from "./route";
import { type TerminalsListProps, useTerminalRows } from "./TerminalsList";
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
  /** THROWAWAY (dev options build): what the terminal picker lists. */
  terminalPicker?: TerminalsListProps;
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
  terminalPicker,
}: Props) {
  const options = useUiOptions();
  const notices = useSampleNotices();
  const [picking, setPicking] = useState(false);
  const active = tabs.find((t) => t.id === activeId);
  const terminalCount = notices.terminals.reduce((a, b) => a + b, 0);
  const several = notices.terminals.filter((n) => n > 0).length > 1;
  const items = PHONE_BARS[context].map((item) => ({
    item,
    state: barStateOf(item, active, drawer.showing),
    badge:
      options === null
        ? 0
        : item.id === "board"
          ? notices.board
          : item.id === "terminals"
            ? terminalCount
            : 0,
  }));
  const bar = (
    <PhoneTabBar
      items={items}
      lead={
        options !== null && options.B === 3 ? (
          <BackArrow className="h-auto min-h-[3.0625rem]" />
        ) : null
      }
      trail={options !== null && options.B === 3 ? <BarLinkDot /> : null}
      onTap={({ id, action }) => {
        if (options !== null && id === "board") clearBoardNotices();
        if (
          options !== null &&
          id === "terminals" &&
          several &&
          options.D !== 3
        ) {
          setPicking(true);
          return;
        }
        if (action.kind === "feature") openFeature(action.feature);
        else drawer.toggle(action.show);
      }}
    />
  );
  if (options === null) return bar;
  return (
    <div className="relative shrink-0">
      {terminalPicker && options.D !== 3 ? (
        <TerminalPicker
          how={options.D}
          open={picking}
          onOpenChange={setPicking}
        >
          <PickerRows {...terminalPicker} onDone={() => setPicking(false)} />
        </TerminalPicker>
      ) : null}
      {bar}
    </div>
  );
}

/** D2: the rows alone, in a small list rising from the bar. */
function PickerRows({
  onDone,
  ...props
}: TerminalsListProps & { onDone: () => void }) {
  const { computer, rows } = useTerminalRows(props);
  const { desktop } = props;
  return (
    <PhoneDrawerSection
      rows={rows}
      activeId={props.activeId}
      computer={computer}
      onPick={(id) => {
        onDone();
        props.onPick(id);
      }}
      onOpen={(s) => {
        onDone();
        desktop?.onAttach({
          ...desktopSession(desktop.device),
          sessionId: s.id,
          shellPid: s.shell_pid,
        });
      }}
    />
  );
}
