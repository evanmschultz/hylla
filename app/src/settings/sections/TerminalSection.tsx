import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Switch } from "@/components/ui/switch";
import { usePreferencesStore } from "@/modules/settings/preferences";
import { isPhoneBuild } from "@/modules/settings/settingsSheet";
import {
  clearTerminalFontNotice,
  setDefaultWorkspaceEnv,
  setPhoneTerminalFontSize,
  setTerminalComposeAutocorrect,
  setTerminalCursorBlink,
  setTerminalFontFamily,
  setTerminalFontOverride,
  setTerminalFontSize,
  setTerminalFontWeight,
  setTerminalLetterSpacing,
  setTerminalScrollback,
  setTerminalShell,
  setTerminalWebglEnabled,
  TERMINAL_FONT_SIZES,
  TERMINAL_SCROLLBACK_PRESETS,
  terminalOwnFontSize,
} from "@/modules/settings/store";
import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";
import { SectionHeader } from "../components/SectionHeader";
import { SettingRow } from "../components/SettingRow";
import {
  FontFamilyInput,
  GroupLabel,
  SizeSelect,
  useTerminalFontProblem,
  WeightSelect,
} from "./fontRows";
import { ReplayRingSetting } from "./ReplayRingSetting";
import { TerminalSessionsSection } from "./TerminalSessionsSection";

const LETTER_SPACINGS = [-4, -3, -2, -1, 0, 1, 2, 3, 4] as const;

type ShellInfo = { name: string; path: string; integrated: boolean };
const SHELL_AUTO = "auto";

/**
 * Everything about the terminal in one place: its own font, how it draws and
 * runs, and the terminals this computer runs (DL-608 item 1).
 */
export function TerminalSection() {
  const phone = isPhoneBuild();
  return (
    <div className="flex flex-col gap-6">
      <SectionHeader title="Terminal" description="Font, shell and sessions." />
      <TerminalFontSettings phone={phone} />
      <TerminalBehaviour phone={phone} />
      <TerminalSessionsSection />
    </div>
  );
}

function TerminalFontSettings({ phone }: { phone: boolean }) {
  const terminalFontOverride = usePreferencesStore(
    (s) => s.terminalFontOverride,
  );
  const terminalFontFamily = usePreferencesStore((s) => s.terminalFontFamily);
  const terminalFontWeight = usePreferencesStore((s) => s.terminalFontWeight);
  const terminalLetterSpacing = usePreferencesStore(
    (s) => s.terminalLetterSpacing,
  );
  const terminalOwnSize = usePreferencesStore(terminalOwnFontSize);
  const fontProblem = useTerminalFontProblem(phone);
  return (
    <div className="flex flex-col gap-2">
      <GroupLabel>Font</GroupLabel>
      <TerminalFontNotice />
      <SettingRow title="Own font for the terminal">
        <Switch
          aria-label="Own font for the terminal"
          data-testid="terminal-font-override"
          checked={terminalFontOverride}
          onCheckedChange={(v) => void setTerminalFontOverride(v)}
        />
      </SettingRow>
      {terminalFontOverride && (
        <>
          <SettingRow
            title="Terminal font size"
            description={phone ? "This device only." : undefined}
          >
            <SizeSelect
              label="Terminal font size"
              testId="terminal-font-size"
              value={terminalOwnSize}
              sizes={TERMINAL_FONT_SIZES}
              onChange={(v) =>
                void (phone
                  ? setPhoneTerminalFontSize(v)
                  : setTerminalFontSize(v))
              }
            />
          </SettingRow>
          <FontFamilyInput
            title="Terminal font"
            description="Blank uses the Code font."
            placeholder="Code font"
            testId="terminal-font-family"
            value={terminalFontFamily}
            onCommit={(v) => void setTerminalFontFamily(v)}
            problem={
              fontProblem?.field === "terminal" ? fontProblem.reason : null
            }
          />
          <SettingRow title="Terminal font weight">
            <WeightSelect
              label="Terminal font weight"
              value={terminalFontWeight}
              onChange={(v) => void setTerminalFontWeight(v)}
            />
          </SettingRow>
          <SettingRow
            title="Terminal letter spacing"
            description="Extra px between letters."
          >
            <Select
              value={String(terminalLetterSpacing)}
              onValueChange={(v) => void setTerminalLetterSpacing(Number(v))}
            >
              <SelectTrigger
                aria-label="Terminal letter spacing"
                size="sm"
                className="h-8 w-28 text-label"
              >
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                {LETTER_SPACINGS.map((v) => (
                  <SelectItem key={v} value={String(v)} className="text-label">
                    {v > 0 ? `+${v}` : v} px
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          </SettingRow>
        </>
      )}
    </div>
  );
}

function TerminalBehaviour({ phone }: { phone: boolean }) {
  const terminalWebglEnabled = usePreferencesStore(
    (s) => s.terminalWebglEnabled,
  );
  const terminalCursorBlink = usePreferencesStore((s) => s.terminalCursorBlink);
  const terminalShell = usePreferencesStore((s) => s.terminalShell);
  const defaultWorkspaceEnv = usePreferencesStore((s) => s.defaultWorkspaceEnv);
  const terminalScrollback = usePreferencesStore((s) => s.terminalScrollback);
  const terminalComposeAutocorrect = usePreferencesStore(
    (s) => s.terminalComposeAutocorrect,
  );
  const [shells, setShells] = useState<ShellInfo[]>([]);
  const [wslDistros, setWslDistros] = useState<{ name: string }[]>([]);

  useEffect(() => {
    void invoke<ShellInfo[]>("pty_list_shells")
      .then(setShells)
      .catch(() => {});
    void invoke<{ name: string }[]>("wsl_list_distros")
      .then(setWslDistros)
      .catch(() => {});
  }, []);

  return (
    <div className="flex flex-col gap-2">
      <GroupLabel>Shell and drawing</GroupLabel>
      <SettingRow
        title="Use WebGL renderer"
        description="Turn off if text looks broken."
      >
        <Switch
          aria-label="Use WebGL renderer"
          checked={terminalWebglEnabled}
          onCheckedChange={(v) => void setTerminalWebglEnabled(v)}
        />
      </SettingRow>
      <SettingRow title="Cursor blinking" description="Off saves CPU.">
        <Switch
          aria-label="Cursor blinking"
          checked={terminalCursorBlink}
          onCheckedChange={(v) => void setTerminalCursorBlink(v)}
        />
      </SettingRow>
      <SettingRow
        title="Integrated terminal shell"
        description={
          shells.find((s) => s.path === terminalShell)?.integrated === false
            ? "No command blocks in this shell."
            : "For new terminal tabs."
        }
      >
        <Select
          value={terminalShell || SHELL_AUTO}
          onValueChange={(v) =>
            void setTerminalShell(v === SHELL_AUTO ? "" : v)
          }
        >
          <SelectTrigger
            value={terminalShell || SHELL_AUTO}
            className="h-8 w-40 text-label"
            aria-label="Integrated terminal shell"
          >
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            <SelectItem value={SHELL_AUTO} className="text-label">
              Auto
            </SelectItem>
            {shells.map((s) => (
              <SelectItem key={s.path} value={s.path} className="text-label">
                {s.name}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      </SettingRow>
      {(wslDistros.length > 0 || defaultWorkspaceEnv !== "local") && (
        <SettingRow
          title="Workspace environment"
          description="Where new spaces run."
        >
          <Select
            value={defaultWorkspaceEnv}
            onValueChange={(v) => void setDefaultWorkspaceEnv(v)}
          >
            <SelectTrigger
              value={defaultWorkspaceEnv}
              className="h-8 w-40 text-label"
              aria-label="Workspace environment"
            >
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="local" className="text-label">
                Windows
              </SelectItem>
              {wslDistros.map((d) => (
                <SelectItem
                  key={d.name}
                  value={`wsl:${d.name}`}
                  className="text-label"
                >
                  WSL: {d.name}
                </SelectItem>
              ))}
              {defaultWorkspaceEnv.startsWith("wsl:") &&
                !wslDistros.some(
                  (d) => `wsl:${d.name}` === defaultWorkspaceEnv,
                ) && (
                  <SelectItem
                    value={defaultWorkspaceEnv}
                    className="text-label"
                  >
                    {defaultWorkspaceEnv.slice("wsl:".length)} (unavailable)
                  </SelectItem>
                )}
            </SelectContent>
          </Select>
        </SettingRow>
      )}
      <SettingRow title="Scrollback" description="Lines kept per terminal.">
        <Select
          value={String(terminalScrollback)}
          onValueChange={(v) => void setTerminalScrollback(Number(v))}
        >
          <SelectTrigger
            size="sm"
            className="h-8 w-36 text-label"
            aria-label="Scrollback"
          >
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            {TERMINAL_SCROLLBACK_PRESETS.map((lines) => (
              <SelectItem
                key={lines}
                value={String(lines)}
                className="text-label"
              >
                {lines.toLocaleString()} lines
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      </SettingRow>
      {/* Compose lives on the phone's terminal bar only. */}
      {phone && (
        <SettingRow
          title="Autocorrect in Compose"
          description="Off writes commands as typed."
        >
          <Switch
            aria-label="Autocorrect in Compose"
            data-testid="terminal-compose-autocorrect"
            checked={terminalComposeAutocorrect}
            onCheckedChange={(v) => void setTerminalComposeAutocorrect(v)}
          />
        </SettingRow>
      )}
      {/* Only the desktop reloads a page over running shells. */}
      {!phone && <ReplayRingSetting />}
    </div>
  );
}

/**
 * Says, once, that the font update turned the terminal's own font on so the
 * terminal kept its look, and how to follow General instead. Cleared as soon
 * as it shows, so the next visit to Settings is quiet.
 */
function TerminalFontNotice() {
  const pending = usePreferencesStore((s) => s.terminalFontNotice);
  const on = usePreferencesStore((s) => s.terminalFontOverride);
  const [shown, setShown] = useState(false);
  useEffect(() => {
    if (!pending) return;
    setShown(true);
    void clearTerminalFontNotice();
  }, [pending]);
  if (!shown || !on) return null;
  return (
    <Alert role="status" aria-label="Font update">
      <AlertTitle>The update turned on Own font for the terminal</AlertTitle>
      <AlertDescription>
        It kept your terminal's font. To use the global font, turn it off.
      </AlertDescription>
    </Alert>
  );
}
