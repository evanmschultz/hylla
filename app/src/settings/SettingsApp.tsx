import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { WindowControls } from "@/components/WindowControls";
import { PairingPanel } from "@/features/pairing/PairingPanel";
import { IS_MAC, USE_CUSTOM_WINDOW_CONTROLS } from "@/lib/platform";
import { useSecondaryWindowZoom } from "@/lib/useZoom";
import {
  isSettingsPart,
  SETTINGS_PARTS,
  type SettingsPart,
  type SettingsPlace,
  type SettingsTab,
} from "@/modules/settings/openSettingsWindow";
import { usePreferencesStore } from "@/modules/settings/preferences";
import {
  isPhoneBuild,
  visibleSettingsTabs,
} from "@/modules/settings/settingsSheet";
import { useApplyFonts } from "@/modules/settings/useApplyFonts";
import AiScanIcon from "@hugeicons/core-free-icons/AiScanIcon";
import CommandLineIcon from "@hugeicons/core-free-icons/CommandLineIcon";
import ComputerTerminal01Icon from "@hugeicons/core-free-icons/ComputerTerminal01Icon";
import FolderTreeIcon from "@hugeicons/core-free-icons/FolderTreeIcon";
import InformationCircleIcon from "@hugeicons/core-free-icons/InformationCircleIcon";
import KanbanIcon from "@hugeicons/core-free-icons/KanbanIcon";
import KeyboardIcon from "@hugeicons/core-free-icons/KeyboardIcon";
import MessageProgrammingIcon from "@hugeicons/core-free-icons/MessageProgrammingIcon";
import PaintBoardIcon from "@hugeicons/core-free-icons/PaintBoardIcon";
import SecurityCheckIcon from "@hugeicons/core-free-icons/SecurityCheckIcon";
import Settings01Icon from "@hugeicons/core-free-icons/Settings01Icon";
import SmartPhone01Icon from "@hugeicons/core-free-icons/SmartPhone01Icon";
import SourceCodeIcon from "@hugeicons/core-free-icons/SourceCodeIcon";
import UserMultiple02Icon from "@hugeicons/core-free-icons/UserMultiple02Icon";
import { HugeiconsIcon } from "@hugeicons/react";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import {
  type JSX,
  lazy,
  type ReactNode,
  Suspense,
  useCallback,
  useEffect,
  useId,
  useRef,
  useState,
} from "react";
import {
  clearSearchHit,
  SettingsSearch,
  useSettingJump,
} from "./components/SettingsSearch";
import { ShippedDefaultsNotice } from "./components/ShippedDefaultsNotice";
import { AboutSection } from "./sections/AboutSection";
import { AgentsSection } from "./sections/AgentsSection";
import { BoardSection } from "./sections/BoardSection";
import { EditorSection } from "./sections/EditorSection";
import { GeneralSection } from "./sections/GeneralSection";
import { HarnessSection } from "./sections/HarnessSection";
import { ModelsSection } from "./sections/ModelsSection";
import { ShortcutsSection } from "./sections/ShortcutsSection";
import { SidebarSection } from "./sections/SidebarSection";
import { TerminalSection } from "./sections/TerminalSection";
import { ThemesSection } from "./sections/ThemesSection";
import { TrustedFoldersSection } from "./sections/TrustedFoldersSection";

const LazyPromptTemplatesSection = lazy(() =>
  import("./sections/PromptTemplatesSection").then(
    ({ PromptTemplatesSection }) => ({
      default: PromptTemplatesSection,
    }),
  ),
);

function PromptTemplatesTab(): JSX.Element {
  return (
    <Suspense
      fallback={
        <div className="text-body text-muted-foreground" role="status">
          Loading prompts…
        </div>
      }
    >
      <LazyPromptTemplatesSection />
    </Suspense>
  );
}

const TABS: {
  id: SettingsTab;
  label: string;
  icon: typeof Settings01Icon;
  component: () => JSX.Element;
}[] = [
  {
    id: "general",
    label: "General",
    icon: Settings01Icon,
    component: GeneralSection,
  },
  {
    id: "editor",
    label: "Editor",
    icon: SourceCodeIcon,
    component: EditorSection,
  },
  {
    id: "terminals",
    label: "Terminal",
    icon: ComputerTerminal01Icon,
    component: TerminalSection,
  },
  {
    id: "sidebar",
    label: "Sidebar",
    icon: FolderTreeIcon,
    component: SidebarSection,
  },
  {
    id: "board",
    label: "Board",
    icon: KanbanIcon,
    component: BoardSection,
  },
  {
    id: "themes",
    label: "Themes",
    icon: PaintBoardIcon,
    component: ThemesSection,
  },
  {
    id: "shortcuts",
    label: "Shortcuts",
    icon: KeyboardIcon,
    component: ShortcutsSection,
  },
  { id: "models", label: "Models", icon: AiScanIcon, component: ModelsSection },
  {
    id: "agents",
    label: "Agents",
    icon: UserMultiple02Icon,
    component: AgentsSection,
  },
  {
    id: "harness",
    label: "Harnesses",
    icon: CommandLineIcon,
    component: HarnessSection,
  },
  {
    id: "prompts",
    label: "Prompts",
    icon: MessageProgrammingIcon,
    component: PromptTemplatesTab,
  },
  {
    id: "pairing",
    label: "Pairing",
    icon: SmartPhone01Icon,
    component: () => <PairingPanel />,
  },
  {
    id: "trust",
    label: "Trusted folders",
    icon: SecurityCheckIcon,
    component: () => <TrustedFoldersSection />,
  },
  {
    id: "about",
    label: "About & licences",
    icon: InformationCircleIcon,
    component: AboutSection,
  },
];

const VALID_TABS: SettingsTab[] = visibleSettingsTabs();
const VISIBLE_TABS = TABS.filter((t) => VALID_TABS.includes(t.id));

/** The place `name` asks for, or null when this build shows no such place. */
function placeOf(name: string): SettingsPlace | null {
  // Back-compat: legacy "ai" / "connections" → "models".
  if (name === "ai" || name === "connections") return "models";
  if ((VALID_TABS as string[]).includes(name)) return name as SettingsTab;
  if (isSettingsPart(name) && VALID_TABS.includes(SETTINGS_PARTS[name].tab))
    return name;
  return null;
}

const tabOf = (place: SettingsPlace): SettingsTab =>
  isSettingsPart(place) ? SETTINGS_PARTS[place].tab : place;

function readInitialTab(): SettingsPlace {
  if (typeof window === "undefined") return "general";
  const t = new URL(window.location.href).searchParams.get("tab");
  return (t && placeOf(t)) || "general";
}

type SettingsAppProps = {
  /** Hosted inside the main window (compact sheet): no window chrome, no window events. */
  embedded?: boolean;
  /** A tab, opened at its top, or a part of one, opened at that part. */
  initialTab?: SettingsPlace;
  /** The host's own control at the header's end, in the tabs' row so it never covers one. */
  headerEnd?: ReactNode;
};

export function SettingsApp({
  embedded = false,
  initialTab,
  headerEnd,
}: SettingsAppProps) {
  const [opening] = useState(() => initialTab ?? readInitialTab());
  const [active, setActive] = useState<SettingsTab>(() => tabOf(opening));
  // A part asked for and not yet landed on.
  const [landOn, setLandOn] = useState<SettingsPart | null>(() =>
    isSettingsPart(opening) ? opening : null,
  );
  const init = usePreferencesStore((s) => s.init);
  const hydrated = usePreferencesStore((s) => s.hydrated);
  const [loadError, setLoadError] = useState<string | null>(null);
  const load = useCallback(() => {
    setLoadError(null);
    init().catch((e: unknown) =>
      setLoadError(e instanceof Error ? e.message : String(e)),
    );
  }, [init]);
  const ActiveSection = VISIBLE_TABS.find((t) => t.id === active)?.component;
  const ids = useId();
  const panelId = `${ids}-panel`;
  const tabId = (tab: SettingsTab) => `${ids}-tab-${tab}`;
  // A ref, not the panel's id: the phone's sheet and a page behind it can
  // each hold a settings app, and React may give both the same ids.
  const panelRef = useRef<HTMLDivElement>(null);
  const { jump, said } = useSettingJump(panelRef, setActive);
  // What scrolls under the tab bar. A tab opened other than by a search opens
  // at its top: kept scrolled from the last tab, its title sat hidden under
  // the bar. A search scrolls to its own row instead.
  const scroller = useRef<HTMLElement>(null);
  // A part lands as a search's pick does: its tab, then its row, once drawn.
  useEffect(() => {
    if (landOn === null) return;
    setLandOn(null);
    jump(SETTINGS_PARTS[landOn]);
  }, [landOn, jump]);
  // A tab chosen by hand leaves whatever a search marked.
  const chooseTab = (v: string) => {
    clearSearchHit();
    if (scroller.current !== null) scroller.current.scrollTop = 0;
    setActive(v as SettingsTab);
  };
  const search = (
    <SettingsSearch
      tabs={VALID_TABS}
      phone={isPhoneBuild()}
      said={said}
      onPick={jump}
    />
  );

  useEffect(() => {
    load();
  }, [load]);

  // The settings window is its own webview; an embedded sheet shares the
  // main window's, which already zooms and owns the keys.
  useSecondaryWindowZoom(!embedded);
  // Unlike zoom, harmless when embedded: the same prefs write the same values.
  useApplyFonts();

  // The phone sheet's tab strip scrolls, so a tab opened by name must be
  // brought into view.
  useEffect(() => {
    document
      .querySelector(`[data-settings-tab="${active}"]`)
      ?.scrollIntoView?.({ block: "nearest", inline: "nearest" });
  }, [active]);

  useEffect(() => {
    // The tab event targets the settings WINDOW; an embedded host has none.
    if (embedded) return;
    const apply = (detail: string) => {
      const place = placeOf(detail);
      if (place === null) return;
      if (isSettingsPart(place)) {
        setLandOn(place);
        return;
      }
      if (scroller.current !== null) scroller.current.scrollTop = 0;
      setActive(place);
    };
    const unlistenPromise = getCurrentWebviewWindow().listen<string>(
      "hylla:settings-tab",
      (e) => apply(e.payload),
    );
    return () => {
      void unlistenPromise.then((un) => un());
    };
  }, [embedded]);

  // One mounted panel whose content follows the tab, inside one Tabs root.
  // Every tab controls THAT panel and it is named by the tab showing: Radix
  // would point each tab at a panel of its own, and only the open one exists.
  const panel = (
    <TabsContent
      ref={panelRef}
      value={active}
      id={panelId}
      aria-labelledby={tabId(active)}
      className={PANEL_CLASS}
    >
      {/* A row drawn before the saved settings arrive would show the
          defaults as if they were the person's own. */}
      {loadError !== null ? (
        <Alert variant="destructive" data-tone="error">
          <AlertTitle>Settings could not load</AlertTitle>
          <AlertDescription>
            <p>{loadError}</p>
            <Button size="sm" variant="outline" onClick={load}>
              Try again
            </Button>
          </AlertDescription>
        </Alert>
      ) : !hydrated ? (
        <p
          role="status"
          aria-label="Settings"
          className="text-body text-muted-foreground"
        >
          Loading settings…
        </p>
      ) : (
        ActiveSection && <ActiveSection />
      )}
    </TabsContent>
  );

  if (embedded) {
    return (
      <Tabs
        value={active}
        onValueChange={chooseTab}
        orientation="horizontal"
        // Settings' own text size, when the person gave it one.
        data-font-surface="settings"
        className="flex h-full min-h-0 flex-col gap-0 overflow-hidden bg-background text-foreground select-none"
      >
        <header className="flex h-12 shrink-0 items-center gap-2 border-b border-border/60 bg-card/60 px-3">
          <div className="flex min-w-0 flex-1 flex-col items-center">
            <TabsList className="h-8 max-w-full justify-start overflow-x-auto bg-muted/40 px-1 [scrollbar-width:none] [&::-webkit-scrollbar]:hidden">
              {VISIBLE_TABS.map((t) => (
                <TabsTrigger
                  key={t.id}
                  value={t.id}
                  id={tabId(t.id)}
                  aria-controls={panelId}
                  data-settings-tab={t.id}
                  className="h-7 shrink-0 grow-0 gap-1.5 px-2.5"
                >
                  <HugeiconsIcon icon={t.icon} size={13} strokeWidth={1.75} />
                  <span>{t.label}</span>
                </TabsTrigger>
              ))}
            </TabsList>
          </div>
          {headerEnd}
        </header>
        <main
          ref={scroller}
          className="min-h-0 flex-1 overflow-y-auto px-4 pt-4 pb-[max(1.75rem,var(--safe-bottom))]"
        >
          {search}
          <ShippedDefaultsNotice />
          {panel}
        </main>
      </Tabs>
    );
  }

  return (
    <Tabs
      value={active}
      onValueChange={chooseTab}
      orientation="horizontal"
      data-font-surface="settings"
      className="flex h-screen flex-col gap-0 overflow-hidden bg-background text-foreground select-none"
    >
      <header
        data-tauri-drag-region
        className={`flex min-h-11 shrink-0 items-center border-b border-border/60 bg-card/60 py-1.5 ${
          IS_MAC ? "mac-window-buttons-gap-settings pr-3" : "pr-0 pl-3"
        }`}
      >
        <div
          className="flex min-w-0 flex-1 flex-col items-center"
          data-tauri-drag-region
        >
          {/* Wraps rather than scrolls: a tab off the edge is a tab nobody finds. */}
          <TabsList className="mx-auto h-auto max-w-full flex-wrap justify-center gap-y-0.5 rounded-xl bg-muted/40 px-2 group-data-horizontal/tabs:h-auto">
            {VISIBLE_TABS.map((t) => (
              <TabsTrigger
                key={t.id}
                value={t.id}
                id={tabId(t.id)}
                aria-controls={panelId}
                data-settings-tab={t.id}
                className="h-6 shrink-0 grow-0 gap-1.5 px-2.5"
              >
                <HugeiconsIcon icon={t.icon} size={12} strokeWidth={1.75} />
                <span>{t.label}</span>
              </TabsTrigger>
            ))}
          </TabsList>
        </div>
        {USE_CUSTOM_WINDOW_CONTROLS && <WindowControls closeOnly />}
      </header>

      <main
        ref={scroller}
        className="min-h-0 flex-1 overflow-y-auto px-8 pt-6 pb-7 [-ms-overflow-style:none] [scrollbar-width:none] [&::-webkit-scrollbar]:hidden"
      >
        <div className="mx-auto w-full max-w-160">
          {search}
          <ShippedDefaultsNotice />
          {panel}
        </div>
      </main>
    </Tabs>
  );
}

/** Sections set their own text roles; the panel only adds a visible focus ring. */
const PANEL_CLASS =
  "flex-none rounded-md text-[length:inherit] focus-visible:ring-3 focus-visible:ring-ring/30";
