import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { WindowControls } from "@/components/WindowControls";
import { PairingPanel } from "@/features/pairing/PairingPanel";
import { IS_MAC, USE_CUSTOM_WINDOW_CONTROLS } from "@/lib/platform";
import { useSecondaryWindowZoom } from "@/lib/useZoom";
import type { SettingsTab } from "@/modules/settings/openSettingsWindow";
import { usePreferencesStore } from "@/modules/settings/preferences";
import { visibleSettingsTabs } from "@/modules/settings/settingsSheet";
import { useApplyFonts } from "@/modules/settings/useApplyFonts";
import {
  AiScanIcon,
  CommandLineIcon,
  InformationCircleIcon,
  KeyboardIcon,
  MessageProgrammingIcon,
  PaintBoardIcon,
  SecurityCheckIcon,
  Settings01Icon,
  SmartPhone01Icon,
  SourceCodeIcon,
  UserMultiple02Icon,
} from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import {
  type JSX,
  lazy,
  type ReactNode,
  Suspense,
  useEffect,
  useId,
  useState,
} from "react";
import { ShippedDefaultsNotice } from "./components/ShippedDefaultsNotice";
import { AboutSection } from "./sections/AboutSection";
import { AgentsSection } from "./sections/AgentsSection";
import { EditorSection } from "./sections/EditorSection";
import { GeneralSection } from "./sections/GeneralSection";
import { HarnessSection } from "./sections/HarnessSection";
import { ModelsSection } from "./sections/ModelsSection";
import { ShortcutsSection } from "./sections/ShortcutsSection";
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
        <div className="text-sm text-muted-foreground" role="status">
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

function readInitialTab(): SettingsTab {
  if (typeof window === "undefined") return "general";
  const url = new URL(window.location.href);
  const t = url.searchParams.get("tab");
  // Back-compat: legacy "ai" / "connections" → "models".
  if (t === "ai" || t === "connections") return "models";
  if (t && (VALID_TABS as string[]).includes(t)) return t as SettingsTab;
  return "general";
}

type SettingsAppProps = {
  /** Hosted inside the main window (compact sheet): no window chrome, no window events. */
  embedded?: boolean;
  initialTab?: SettingsTab;
  /** The host's own control at the header's end, in the tabs' row so it never covers one. */
  headerEnd?: ReactNode;
};

export function SettingsApp({
  embedded = false,
  initialTab,
  headerEnd,
}: SettingsAppProps) {
  const [active, setActive] = useState<SettingsTab>(
    () => initialTab ?? readInitialTab(),
  );
  const init = usePreferencesStore((s) => s.init);
  const ActiveSection = VISIBLE_TABS.find((t) => t.id === active)?.component;
  const ids = useId();
  const panelId = `${ids}-panel`;
  const tabId = (tab: SettingsTab) => `${ids}-tab-${tab}`;

  useEffect(() => {
    void init();
  }, [init]);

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
      if (detail === "ai" || detail === "connections") {
        setActive("models");
        return;
      }
      if ((VALID_TABS as string[]).includes(detail)) {
        setActive(detail as SettingsTab);
      }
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
      value={active}
      id={panelId}
      aria-labelledby={tabId(active)}
      className={PANEL_CLASS}
    >
      {ActiveSection && <ActiveSection />}
    </TabsContent>
  );

  if (embedded) {
    return (
      <Tabs
        value={active}
        onValueChange={(v) => setActive(v as SettingsTab)}
        orientation="horizontal"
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
                  className="h-7 shrink-0 grow-0 gap-1.5 px-2.5 text-[0.75rem]"
                >
                  <HugeiconsIcon icon={t.icon} size={13} strokeWidth={1.75} />
                  <span>{t.label}</span>
                </TabsTrigger>
              ))}
            </TabsList>
          </div>
          {headerEnd}
        </header>
        <main className="min-h-0 flex-1 overflow-y-auto px-4 pt-4 pb-[max(1.75rem,var(--safe-bottom))]">
          <ShippedDefaultsNotice />
          {panel}
        </main>
      </Tabs>
    );
  }

  return (
    <Tabs
      value={active}
      onValueChange={(v) => setActive(v as SettingsTab)}
      orientation="horizontal"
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
                className="h-6 shrink-0 grow-0 gap-1.5 px-2.5 text-[0.71875rem]"
              >
                <HugeiconsIcon icon={t.icon} size={12} strokeWidth={1.75} />
                <span>{t.label}</span>
              </TabsTrigger>
            ))}
          </TabsList>
        </div>
        {USE_CUSTOM_WINDOW_CONTROLS && <WindowControls closeOnly />}
      </header>

      <main className="min-h-0 flex-1 overflow-y-auto px-8 pt-6 pb-7 [-ms-overflow-style:none] [scrollbar-width:none] [&::-webkit-scrollbar]:hidden">
        <div className="mx-auto w-full max-w-160">
          <ShippedDefaultsNotice />
          {panel}
        </div>
      </main>
    </Tabs>
  );
}

/** Sections set their own type sizes; the panel only adds a visible focus ring. */
const PANEL_CLASS =
  "flex-none rounded-md text-[length:inherit] focus-visible:ring-3 focus-visible:ring-ring/30";
