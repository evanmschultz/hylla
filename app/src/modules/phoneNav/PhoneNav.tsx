import { OptionsSheet, TerminalPicker } from "@/devOptions/UiOptionParts";
import {
  setPickerOpen,
  useSampleNotices,
  useUiOptions,
} from "@/devOptions/uiOptions";
// The store alone: the module's index pulls in the terminal, whose import
// binds a Tauri listener.
import { useAgentAttention } from "@/modules/agents/store/attention";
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
 *
 * Agent activity is a count on Terminals (DL-559 item 2): the agents run in
 * terminals, so that is the place a tap should take the reader.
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
  const agents = useAgentAttention();
  const [picking, setPicking] = useState(false);
  const [anchor, setAnchor] = useState<HTMLElement | null>(null);
  const active = tabs.find((t) => t.id === activeId);
  const sampleTerminals = notices.terminals.reduce((a, b) => a + b, 0);
  const several = notices.terminals.filter((n) => n > 0).length > 1;
  const items = PHONE_BARS[context].map((item) => ({
    item,
    state: barStateOf(item, active, drawer.showing),
    badge:
      item.id === "terminals"
        ? options === null
          ? agents
          : sampleTerminals
        : options !== null && item.id === "board"
          ? notices.board
          : 0,
  }));
  const bar = (
    <PhoneTabBar
      items={items}
      onHold={
        options === null
          ? undefined
          : (item) => {
              if (item.id === "sidebar") setPickerOpen(true);
            }
      }
      onTap={({ id, action }, button) => {
        if (
          options !== null &&
          id === "terminals" &&
          several &&
          options.D !== 3
        ) {
          setAnchor(button);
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
          anchor={anchor}
        >
          <PickerRows {...terminalPicker} onDone={() => setPicking(false)} />
        </TerminalPicker>
      ) : null}
      <OptionsSheet />
      {bar}
    </div>
  );
}

/** D1 and D2: the drawer's terminal rows alone, in the picker. */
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
