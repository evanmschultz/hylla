import { InfoTip } from "@/components/ui/info-tip";
import { Switch } from "@/components/ui/switch";
import { cn } from "@/lib/utils";
import { KeepBoardSetting } from "@/mobile/KeepBoardSetting";
import { UnlockWithSetting } from "@/mobile/UnlockWithSetting";
import { FONT_SIZES } from "@/modules/settings/fontSettings";
import { usePreferencesStore } from "@/modules/settings/preferences";
import { isPhoneBuild } from "@/modules/settings/settingsSheet";
import type { ThemePref } from "@/modules/settings/store";
import {
  setAgentNotifications,
  setAutostart,
  setBoldStep,
  setCodeFontFamily,
  setCodeFontWeight,
  setFontSize,
  setRestoreWindowState,
  setUiFontFamily,
} from "@/modules/settings/store";
import { useTheme } from "@/modules/theme";
import {
  ComputerIcon,
  Moon02Icon,
  Sun03Icon,
} from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import { disable, enable, isEnabled } from "@tauri-apps/plugin-autostart";
import { useEffect, useState } from "react";
import { SectionHeader } from "../components/SectionHeader";
import { SettingRow } from "../components/SettingRow";
import { ClockSetting } from "./ClockSetting";
import {
  BoldStepSelect,
  FontFamilyInput,
  GroupLabel,
  SizeSelect,
  useTerminalFontProblem,
  WeightSelect,
} from "./fontRows";
import { NoticesSettings } from "./NoticesSettings";
import { PhoneTextSizeMaxSetting } from "./PhoneTextSizeMaxSetting";
import { UpdatesSettings } from "./UpdatesSettings";
import { ZoomSetting } from "./ZoomSetting";

const APPEARANCE: {
  id: ThemePref;
  label: string;
  icon: typeof ComputerIcon;
}[] = [
  { id: "system", label: "System", icon: ComputerIcon },
  { id: "light", label: "Light", icon: Sun03Icon },
  { id: "dark", label: "Dark", icon: Moon02Icon },
];

/** What the circled "i" beside Fonts says. */
export const FONTS_NOTE =
  "By default every part of the app uses the same font and size. Change a part in its own settings.";

/** The login item changed and the preference that records it did not. */
function unsavedAutostart(on: boolean): string {
  return `Launch at login is now ${on ? "on" : "off"}, but Hylla could not save the setting.`;
}

export function GeneralSection() {
  const { mode, setMode } = useTheme();
  // Login launch and window restore describe the desktop process, not the phone.
  const phone = isPhoneBuild();

  const autostart = usePreferencesStore((s) => s.autostart);
  const restoreWindowState = usePreferencesStore((s) => s.restoreWindowState);
  const agentNotifications = usePreferencesStore((s) => s.agentNotifications);
  // The login item lives in the OS and the preference in Hylla's store: two
  // writes. When they end up apart, the switch shows what the OS holds and the
  // line under it says so.
  const [autostartError, setAutostartError] = useState<string | null>(null);
  const [autostartHeld, setAutostartHeld] = useState<boolean | null>(null);
  const unsaved = (on: boolean) => {
    setAutostartHeld(on);
    setAutostartError(unsavedAutostart(on));
  };

  useEffect(() => {
    if (phone) return;
    let alive = true;
    void isEnabled()
      .then((on) => {
        if (!alive) return;
        if (on !== usePreferencesStore.getState().autostart) {
          setAutostart(on).catch((e) => {
            console.error("autostart preference save failed", e);
            if (!alive) return;
            setAutostartHeld(on);
            setAutostartError(unsavedAutostart(on));
          });
        }
      })
      .catch(() => undefined);
    return () => {
      alive = false;
    };
  }, [phone]);

  const onToggleAutostart = async (next: boolean) => {
    setAutostartError(null);
    try {
      if (next) await enable();
      else await disable();
    } catch (e) {
      console.error("autostart toggle failed", e);
      return setAutostartError(
        `Could not change Launch at login: ${String(e)}`,
      );
    }
    try {
      await setAutostart(next);
      setAutostartHeld(null);
    } catch (e) {
      console.error("autostart preference save failed", e);
      try {
        if (next) await disable();
        else await enable();
      } catch (undo) {
        console.error("autostart roll back failed", undo);
        return unsaved(next);
      }
      setAutostartHeld(null);
      setAutostartError("Could not save. Launch at login is unchanged.");
    }
  };

  return (
    <div className="flex flex-col gap-6">
      <SectionHeader title="General" description="Look, fonts and startup." />

      <div className="flex flex-col gap-2" data-setting-title="Appearance">
        <GroupLabel>Appearance</GroupLabel>
        <div className="grid grid-cols-3 gap-2">
          {APPEARANCE.map((o) => (
            <button
              key={o.id}
              type="button"
              onClick={() => setMode(o.id)}
              className={cn(
                "group flex h-20 flex-col items-center justify-center gap-1.5 rounded-lg border bg-card transition-all",
                mode === o.id
                  ? "border-foreground/60 ring-1 ring-foreground/20"
                  : "border-border/60 hover:border-border",
              )}
            >
              <HugeiconsIcon icon={o.icon} size={18} strokeWidth={1.5} />
              <span className="text-label">{o.label}</span>
            </button>
          ))}
        </div>
        <p className="text-small text-muted-foreground">
          Colours are in <span className="text-foreground">Themes</span>.
        </p>
      </div>

      <ClockSetting />

      <ZoomSetting phone={phone} />

      <FontSettings phone={phone} />

      {phone && (
        <div className="flex flex-col gap-2">
          <GroupLabel>App lock</GroupLabel>
          <UnlockWithSetting />
        </div>
      )}

      {phone && (
        <div className="flex flex-col gap-2">
          <GroupLabel>Away from your computer</GroupLabel>
          <KeepBoardSetting />
        </div>
      )}

      {/* The desktop sends every notice, so it holds both devices' choices. */}
      {!phone && (
        <div className="flex flex-col gap-2">
          <GroupLabel>Notices</GroupLabel>
          <NoticesSettings />
        </div>
      )}

      <div className="flex flex-col gap-2">
        <GroupLabel>Agents</GroupLabel>
        <SettingRow
          title="Coding agent notifications"
          description="When a terminal agent needs you or ends."
        >
          <Switch
            aria-label="Coding agent notifications"
            checked={agentNotifications}
            onCheckedChange={(v) => void setAgentNotifications(v)}
          />
        </SettingRow>
      </div>

      {!phone && (
        <div className="flex flex-col gap-2">
          <GroupLabel>Startup</GroupLabel>
          <div className="flex flex-col gap-2">
            <SettingRow
              title="Launch at login"
              description="Open Hylla when you sign in."
            >
              <Switch
                aria-label="Launch at login"
                checked={autostartHeld ?? autostart}
                onCheckedChange={(v) => void onToggleAutostart(v)}
              />
            </SettingRow>
            {autostartError ? (
              <p
                role="alert"
                data-testid="autostart-error"
                className="text-small text-destructive"
              >
                {autostartError}
              </p>
            ) : null}
            <SettingRow
              title="Restore window position & size"
              description="From the next launch."
            >
              <Switch
                aria-label="Restore window position and size"
                checked={restoreWindowState}
                onCheckedChange={(v) => void setRestoreWindowState(v)}
              />
            </SettingRow>
          </div>
        </div>
      )}

      {/* The desktop process is what updates; the phone follows it. */}
      {!phone && <UpdatesSettings />}
    </div>
  );
}

/**
 * The global fonts and nothing else: one size, one weight,
 * one bold step and two faces that every part of the app draws with until
 * that part is given its own, in its own settings.
 */
function FontSettings({ phone }: { phone: boolean }) {
  const fontSize = usePreferencesStore((s) => s.fontSize);
  const uiFontFamily = usePreferencesStore((s) => s.uiFontFamily);
  const codeFontFamily = usePreferencesStore((s) => s.codeFontFamily);
  const codeFontWeight = usePreferencesStore((s) => s.codeFontWeight);
  const boldStep = usePreferencesStore((s) => s.boldStep);
  const problem = useTerminalFontProblem(phone);
  return (
    <div
      className="flex flex-col gap-2"
      data-testid="global-fonts"
      data-setting-title="Fonts"
    >
      <span className="flex items-center gap-1">
        <GroupLabel>Fonts</GroupLabel>
        <InfoTip label="About fonts" touch={phone}>
          {FONTS_NOTE}
        </InfoTip>
      </span>
      <SettingRow title="Font size">
        <SizeSelect
          label="Font size"
          testId="font-size"
          value={fontSize}
          sizes={FONT_SIZES}
          onChange={(v) => void setFontSize(v)}
        />
      </SettingRow>
      {/* Only the phone follows a system text size. */}
      {phone && <PhoneTextSizeMaxSetting />}
      <FontFamilyInput
        title="Interface font"
        description="Blank uses the system font."
        placeholder="System font"
        testId="ui-font-family"
        value={uiFontFamily}
        onCommit={(v) => void setUiFontFamily(v)}
      />
      <FontFamilyInput
        title="Code font"
        description="Blank finds a Nerd Font."
        placeholder="Auto-detect"
        testId="code-font-family"
        value={codeFontFamily}
        onCommit={(v) => void setCodeFontFamily(v)}
        problem={problem?.field === "code" ? problem.reason : null}
      />
      <SettingRow title="Font weight">
        <WeightSelect
          label="Font weight"
          value={codeFontWeight}
          onChange={(v) => void setCodeFontWeight(v)}
        />
      </SettingRow>
      <SettingRow title="Bold step" description="Bold is the weight plus this.">
        <BoldStepSelect
          label="Bold step"
          weight={codeFontWeight}
          value={boldStep}
          onChange={(v) => void setBoldStep(v)}
        />
      </SettingRow>
    </div>
  );
}
