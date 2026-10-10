import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Switch } from "@/components/ui/switch";
import {
  Tooltip,
  TooltipContent,
  TooltipProvider,
  TooltipTrigger,
} from "@/components/ui/tooltip";
import { detectMonoFontFamily, resolveFontFamily } from "@/lib/fonts";
import { cn } from "@/lib/utils";
import { UnlockWithSetting } from "@/mobile/UnlockWithSetting";
import {
  BOLD_WEIGHT_AUTO,
  boldWeight,
  FONT_SIZES,
  FONT_SURFACES,
  SURFACE_NAMES,
  surfaceOwnSize,
  type TerminalFontField,
  terminalFontField,
} from "@/modules/settings/fontSettings";
import { usePreferencesStore } from "@/modules/settings/preferences";
import { isPhoneBuild } from "@/modules/settings/settingsSheet";
import type { ThemePref } from "@/modules/settings/store";
import {
  BOLD_WEIGHTS,
  clearTerminalFontNotice,
  FONT_WEIGHTS,
  setAgentNotifications,
  setAutostart,
  setCodeFontBoldWeight,
  setCodeFontFamily,
  setCodeFontWeight,
  setDefaultWorkspaceEnv,
  setExplorerGitDecorations,
  setFontSize,
  setPhoneTerminalFontSize,
  setRestoreWindowState,
  setShowHidden,
  setSurfaceFontSize,
  setTerminalComposeAutocorrect,
  setTerminalCursorBlink,
  setTerminalFontBoldWeight,
  setTerminalFontFamily,
  setTerminalFontOverride,
  setTerminalFontSize,
  setTerminalFontWeight,
  setTerminalLetterSpacing,
  setTerminalScrollback,
  setTerminalShell,
  setTerminalWebglEnabled,
  setUiFontFamily,
  TERMINAL_FONT_SIZES,
  TERMINAL_SCROLLBACK_PRESETS,
  terminalOwnFontSize,
  weightLabel,
} from "@/modules/settings/store";
import { terminalFontProblem } from "@/modules/terminal/lib/terminalFace";
import { useTheme } from "@/modules/theme";
import {
  ComputerIcon,
  Moon02Icon,
  Sun03Icon,
} from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import { invoke } from "@tauri-apps/api/core";
import { disable, enable, isEnabled } from "@tauri-apps/plugin-autostart";
import { useEffect, useId, useState } from "react";
import { useShallow } from "zustand/react/shallow";
import { SectionHeader } from "../components/SectionHeader";
import { SettingRow } from "../components/SettingRow";
import { AttachmentLimitSetting } from "./AttachmentLimitSetting";
import { BoardSearchSetting } from "./BoardSearchSetting";
import { NoticesSettings } from "./NoticesSettings";
import { PhoneTextSizeMaxSetting } from "./PhoneTextSizeMaxSetting";
import { ReplayRingSetting } from "./ReplayRingSetting";
import { SearchMatchSetting } from "./SearchMatchSetting";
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

const LETTER_SPACINGS = [-4, -3, -2, -1, 0, 1, 2, 3, 4] as const;

type ShellInfo = { name: string; path: string; integrated: boolean };
const SHELL_AUTO = "auto";

export function GeneralSection() {
  const { mode, setMode } = useTheme();
  // Login launch and window restore describe the desktop process, not the phone.
  const phone = isPhoneBuild();

  const autostart = usePreferencesStore((s) => s.autostart);
  const restoreWindowState = usePreferencesStore((s) => s.restoreWindowState);
  const showHidden = usePreferencesStore((s) => s.showHidden);
  const explorerGitDecorations = usePreferencesStore(
    (s) => s.explorerGitDecorations,
  );
  const terminalWebglEnabled = usePreferencesStore(
    (s) => s.terminalWebglEnabled,
  );
  const terminalCursorBlink = usePreferencesStore((s) => s.terminalCursorBlink);
  const terminalFontFamily = usePreferencesStore((s) => s.terminalFontFamily);
  const terminalFontWeight = usePreferencesStore((s) => s.terminalFontWeight);
  const terminalFontBoldWeight = usePreferencesStore(
    (s) => s.terminalFontBoldWeight,
  );
  const terminalShell = usePreferencesStore((s) => s.terminalShell);
  const [shells, setShells] = useState<ShellInfo[]>([]);
  const [wslDistros, setWslDistros] = useState<{ name: string }[]>([]);
  const defaultWorkspaceEnv = usePreferencesStore((s) => s.defaultWorkspaceEnv);
  const terminalLetterSpacing = usePreferencesStore(
    (s) => s.terminalLetterSpacing,
  );
  const terminalOwnSize = usePreferencesStore(terminalOwnFontSize);
  const terminalFontOverride = usePreferencesStore(
    (s) => s.terminalFontOverride,
  );
  const terminalScrollback = usePreferencesStore((s) => s.terminalScrollback);
  const agentNotifications = usePreferencesStore((s) => s.agentNotifications);
  const terminalComposeAutocorrect = usePreferencesStore(
    (s) => s.terminalComposeAutocorrect,
  );
  const fontProblem = useTerminalFontProblem(phone);

  useEffect(() => {
    if (phone) return;
    let alive = true;
    void isEnabled()
      .then((on) => {
        if (!alive) return;
        if (on !== usePreferencesStore.getState().autostart) {
          void setAutostart(on);
        }
      })
      .catch(() => undefined);
    return () => {
      alive = false;
    };
  }, [phone]);

  useEffect(() => {
    void invoke<ShellInfo[]>("pty_list_shells")
      .then(setShells)
      .catch(() => {});
    void invoke<{ name: string }[]>("wsl_list_distros")
      .then(setWslDistros)
      .catch(() => {});
  }, []);

  const onToggleAutostart = async (next: boolean) => {
    try {
      if (next) await enable();
      else await disable();
      await setAutostart(next);
    } catch (e) {
      console.error("autostart toggle failed", e);
    }
  };

  return (
    <div className="flex flex-col gap-6">
      <SectionHeader
        title="General"
        description="Mode, fonts, terminal, and startup."
      />

      <div className="flex flex-col gap-2" data-setting-title="Appearance">
        <Label>Appearance</Label>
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
          For theme, background and customization, see the{" "}
          <span className="text-foreground">Themes</span> tab.
        </p>
      </div>

      <ZoomSetting phone={phone} />

      <FontSettings
        codeProblem={fontProblem?.field === "code" ? fontProblem.reason : null}
      />

      {phone && (
        <div className="flex flex-col gap-2">
          <Label>App lock</Label>
          <UnlockWithSetting />
        </div>
      )}

      <div className="flex flex-col gap-2">
        <Label>Explorer</Label>
        <SettingRow
          title="Show hidden files"
          description="Include dot-prefixed files and folders (.env, .gitignore, .config) in the file explorer and search."
        >
          <Switch
            aria-label="Show hidden files"
            checked={showHidden}
            onCheckedChange={(v) => void setShowHidden(v)}
          />
        </SettingRow>
        <SettingRow
          title="Git decorations"
          description="Tint changed files and dim gitignored entries in the file explorer."
        >
          <Switch
            aria-label="Git decorations"
            checked={explorerGitDecorations}
            onCheckedChange={(v) => void setExplorerGitDecorations(v)}
          />
        </SettingRow>
        <SearchMatchSetting />
      </div>

      <div className="flex flex-col gap-2">
        <Label>Terminal</Label>
        <SettingRow
          searchTitle="Use WebGL renderer"
          title={
            <span className="inline-flex items-center gap-1.5">
              Use WebGL renderer
              <TooltipProvider delayDuration={200}>
                <Tooltip>
                  <TooltipTrigger asChild>
                    <button
                      type="button"
                      className="cursor-help text-small text-muted-foreground/70 leading-none"
                      aria-label="More info about WebGL renderer"
                    >
                      ⓘ
                    </button>
                  </TooltipTrigger>
                  <TooltipContent side="top" className="max-w-65 text-small">
                    xterm's WebGL renderer caches glyphs in a GPU texture atlas.
                    On some macOS setups (especially with Nerd Fonts), the atlas
                    corrupts and terminal text becomes unreadable. Turn this off
                    as a fallback — performance dips slightly, but text renders
                    correctly via the DOM renderer.
                  </TooltipContent>
                </Tooltip>
              </TooltipProvider>
            </span>
          }
          description="Hardware-accelerated rendering. Turn off if text shows corruption or blank tiles."
        >
          <Switch
            aria-label="Use WebGL renderer"
            checked={terminalWebglEnabled}
            onCheckedChange={(v) => void setTerminalWebglEnabled(v)}
          />
        </SettingRow>
        <SettingRow
          title="Cursor blinking"
          description="Blink the terminal cursor. Off by default for lower idle CPU, matching VS Code and the macOS terminal."
        >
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
              ? "Command blocks and directory tracking are unavailable for this shell."
              : wslDistros.length > 0
                ? "Shell for the integrated terminal. WSL spaces use the distro login shell. Existing tabs keep their shell."
                : "Shell for new terminal tabs. Existing tabs keep their shell."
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
            description="Where new spaces run: Windows or a WSL distro. Existing spaces keep theirs; switch any from the status bar."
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
        <TerminalFontNotice />
        <SettingRow
          title="Own font for the terminal"
          description={
            terminalFontOverride
              ? "On: the terminal uses the settings below."
              : "Off: the terminal uses Font size, Code font and the weights from Fonts above."
          }
        >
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
              description={
                phone
                  ? "Terminal text on this device only."
                  : "Terminal text only."
              }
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
              description='A font name, such as "CaskaydiaCove Nerd Font Mono". Blank uses the Code font.'
              placeholder="Code font"
              testId="terminal-font-family"
              value={terminalFontFamily}
              onCommit={(v) => void setTerminalFontFamily(v)}
              problem={
                fontProblem?.field === "terminal" ? fontProblem.reason : null
              }
            />
            <SettingRow
              title="Terminal font weight"
              description="How thick terminal letters are."
            >
              <WeightSelect
                label="Terminal font weight"
                value={terminalFontWeight}
                onChange={(v) => void setTerminalFontWeight(v)}
              />
            </SettingRow>
            <SettingRow
              title="Terminal bold weight"
              description="How thick bold terminal text is, like a prompt's bold parts. Auto is the weight above, plus 300."
            >
              <BoldWeightSelect
                label="Terminal bold weight"
                weight={terminalFontWeight}
                value={terminalFontBoldWeight}
                onChange={(v) => void setTerminalFontBoldWeight(v)}
              />
            </SettingRow>
            <SettingRow
              title="Terminal letter spacing"
              description="Extra space between terminal letters, in px. Below 0 tightens Nerd Fonts."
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
                    <SelectItem
                      key={v}
                      value={String(v)}
                      className="text-label"
                    >
                      {v > 0 ? `+${v}` : v} px
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            </SettingRow>
          </>
        )}
        <SettingRow
          title="Scrollback"
          description="Lines of history kept per terminal. Higher uses more RAM (~3 KB / line)."
        >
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
            description="Fixes spelling and capitals as you write. Turn off to write commands exactly as typed."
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

      {/* The desktop holds the files and checks their size, and runs every
          board search, the phone's included. */}
      {!phone && (
        <div className="flex flex-col gap-2">
          <Label>Board</Label>
          <AttachmentLimitSetting />
          <BoardSearchSetting />
        </div>
      )}

      {/* The desktop sends every notice, so it holds both devices' choices. */}
      {!phone && (
        <div className="flex flex-col gap-2">
          <Label>Notices</Label>
          <NoticesSettings />
        </div>
      )}

      <div className="flex flex-col gap-2">
        <Label>Agents</Label>
        <SettingRow
          title="Coding agent notifications"
          description="Alert when Claude Code or Codex running in a terminal needs your input or finishes. Off turns all of them off. Notices chooses where the ones that need you go."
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
          <Label>Startup</Label>
          <div className="flex flex-col gap-2">
            <SettingRow
              title="Launch at login"
              description="Open Hylla automatically when you sign in."
            >
              <Switch
                aria-label="Launch at login"
                checked={autostart}
                onCheckedChange={(v) => void onToggleAutostart(v)}
              />
            </SettingRow>
            <SettingRow
              title="Restore window position & size"
              description="Reopen the main window where you left it. Applies on next launch."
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

function Label({ children }: { children: React.ReactNode }) {
  return (
    <span className="text-section tracking-tight text-muted-foreground">
      {children}
    </span>
  );
}

/**
 * The General fonts: one size, one weight and two faces that every surface
 * draws with, unless that surface has its own size.
 */
function FontSettings({ codeProblem }: { codeProblem: string | null }) {
  const fontSize = usePreferencesStore((s) => s.fontSize);
  const uiFontFamily = usePreferencesStore((s) => s.uiFontFamily);
  const codeFontFamily = usePreferencesStore((s) => s.codeFontFamily);
  const codeFontWeight = usePreferencesStore((s) => s.codeFontWeight);
  const codeFontBoldWeight = usePreferencesStore((s) => s.codeFontBoldWeight);
  return (
    <div className="flex flex-col gap-2">
      <Label>Fonts</Label>
      <SettingRow
        title="Font size"
        description="Global: every surface follows it unless you give that surface its own size below. Headings and small text keep their share of it."
      >
        <SizeSelect
          label="Font size"
          testId="font-size"
          value={fontSize}
          sizes={FONT_SIZES}
          onChange={(v) => void setFontSize(v)}
        />
      </SettingRow>
      <SurfaceSizes />
      {/* Only the phone follows a system text size. */}
      {isPhoneBuild() && <PhoneTextSizeMaxSetting />}
      <FontFamilyInput
        title="Interface font"
        description="Menus, board, graph, settings and dialogs. Blank uses Inter."
        placeholder="Inter"
        testId="ui-font-family"
        value={uiFontFamily}
        onCommit={(v) => void setUiFontFamily(v)}
      />
      <FontFamilyInput
        title="Code font"
        description="Terminal, editor and code. Blank uses an installed Nerd Font, else JetBrains Mono."
        placeholder="Auto-detect"
        testId="code-font-family"
        value={codeFontFamily}
        onCommit={(v) => void setCodeFontFamily(v)}
        problem={codeProblem}
      />
      <SettingRow
        title="Font weight"
        description="How thick letters are, everywhere: interface, editor and terminal."
      >
        <WeightSelect
          label="Font weight"
          value={codeFontWeight}
          onChange={(v) => void setCodeFontWeight(v)}
        />
      </SettingRow>
      <SettingRow
        title="Bold weight"
        description="How thick bold text is. Bold is never bigger. Auto is the weight above, plus 300."
      >
        <BoldWeightSelect
          label="Bold weight"
          weight={codeFontWeight}
          value={codeFontBoldWeight}
          onChange={(v) => void setCodeFontBoldWeight(v)}
        />
      </SettingRow>
    </div>
  );
}

/** What a surface's size picker shows while it follows the global size. */
const FOLLOWS = "follows";

/**
 * One row per surface: it follows the global size, or has its own, which the
 * global size then no longer moves (DL-598). The terminal's own size is its
 * Own font switch under Terminal; the editor's is the Editor tab's switch.
 */
function SurfaceSizes() {
  const fontSize = usePreferencesStore((s) => s.fontSize);
  const phone = isPhoneBuild();
  const own = usePreferencesStore(
    useShallow((s) =>
      FONT_SURFACES.map((surface) => surfaceOwnSize(s, surface, phone)),
    ),
  );
  return (
    <div
      data-testid="surface-font-sizes"
      data-setting-title="Sizes by surface"
      className="flex flex-col gap-2 rounded-lg border border-border/60 px-3 py-2.5"
    >
      <span className="text-body">Sizes by surface</span>
      <span className="text-small text-muted-foreground">
        Each follows the global size unless you pick its own here.
      </span>
      <ul className="flex flex-col gap-1.5">
        {FONT_SURFACES.map((surface, i) => {
          const size = own[i];
          const name = SURFACE_NAMES[surface];
          return (
            <li
              key={surface}
              data-surface-size={surface}
              className="flex flex-wrap items-center justify-between gap-x-4 gap-y-1"
            >
              <span className="flex min-w-0 flex-col">
                <span className="text-body">{name}</span>
                <span className="text-small text-muted-foreground">
                  {size === null
                    ? `Follows the global size, ${fontSize} px`
                    : `Own size, ${size} px: the global size does not move it`}
                </span>
              </span>
              <Select
                value={size === null ? FOLLOWS : String(size)}
                onValueChange={(v) =>
                  void setSurfaceFontSize(
                    surface,
                    v === FOLLOWS ? null : Number(v),
                  )
                }
              >
                <SelectTrigger
                  aria-label={`${name} size`}
                  data-testid={`surface-size-${surface}`}
                  size="sm"
                  // Never wider than its row: at 200% on a small phone the
                  // row is narrower than the box's own width.
                  className="h-8 w-44 max-w-full text-label"
                >
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  {/* Short, so the box shows it whole: the line beside the
                      name says the rest. */}
                  <SelectItem value={FOLLOWS}>Global, {fontSize} px</SelectItem>
                  {FONT_SIZES.map((s) => (
                    <SelectItem key={s} value={String(s)}>
                      {s} px
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            </li>
          );
        })}
      </ul>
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
      <AlertTitle>
        The font update turned on Own font for the terminal
      </AlertTitle>
      <AlertDescription>
        It kept your terminal's font as it was. To use Font size and Code font
        above, turn it off.
      </AlertDescription>
    </Alert>
  );
}

function WeightSelect({
  label,
  value,
  onChange,
}: {
  label: string;
  value: string;
  onChange: (v: string) => void;
}) {
  return (
    <Select value={value} onValueChange={onChange}>
      <SelectTrigger
        aria-label={label}
        value={value}
        className="h-8 w-28 text-label"
      >
        <SelectValue />
      </SelectTrigger>
      <SelectContent>
        {FONT_WEIGHTS.map((w) => (
          <SelectItem key={w.value} value={w.value} className="text-label">
            {w.label}
          </SelectItem>
        ))}
      </SelectContent>
    </Select>
  );
}

/** Auto names the weight it resolves to, so the reader sees what bold draws at. */
function BoldWeightSelect({
  label,
  weight,
  value,
  onChange,
}: {
  label: string;
  /** The text weight beside it, which Auto follows. */
  weight: string;
  value: string;
  onChange: (v: string) => void;
}) {
  const auto = `Auto: ${weightLabel(boldWeight(weight, BOLD_WEIGHT_AUTO))}`;
  return (
    <Select value={value} onValueChange={onChange}>
      <SelectTrigger
        aria-label={label}
        value={value}
        className="h-8 w-36 text-label"
      >
        <SelectValue />
      </SelectTrigger>
      <SelectContent>
        <SelectItem value={BOLD_WEIGHT_AUTO} className="text-label">
          {auto}
        </SelectItem>
        {BOLD_WEIGHTS.map((w) => (
          <SelectItem key={w.value} value={w.value} className="text-label">
            {w.label}
          </SelectItem>
        ))}
      </SelectContent>
    </Select>
  );
}

function SizeSelect({
  label,
  testId,
  value,
  sizes,
  onChange,
}: {
  label: string;
  testId: string;
  value: number;
  sizes: readonly number[];
  onChange: (v: number) => void;
}) {
  return (
    <Select value={String(value)} onValueChange={(v) => onChange(Number(v))}>
      <SelectTrigger
        aria-label={label}
        data-testid={testId}
        size="sm"
        className="h-8 w-28 text-label"
      >
        <SelectValue />
      </SelectTrigger>
      <SelectContent>
        {sizes.map((size) => (
          <SelectItem key={size} value={String(size)} className="text-label">
            {size} px
          </SelectItem>
        ))}
      </SelectContent>
    </Select>
  );
}

type TerminalFontProblem = { field: TerminalFontField; reason: string };

/**
 * Why the terminal cannot draw the font it is set to, and which field sets
 * that font (`terminalFontField`). Asked of the host the terminal asks, so the
 * two always agree.
 */
function useTerminalFontProblem(phone: boolean): TerminalFontProblem | null {
  const own = usePreferencesStore((s) => s.terminalFontFamily);
  const code = usePreferencesStore((s) => s.codeFontFamily);
  const field = usePreferencesStore(terminalFontField);
  const family = field === "terminal" ? own.trim() : code;
  const [found, setFound] = useState<{ family: string; reason: string }>();
  useEffect(() => {
    // The phone mirrors a desktop's terminal and looks up no fonts of its own.
    if (phone) return;
    let alive = true;
    void detectMonoFontFamily()
      .then(() => terminalFontProblem(resolveFontFamily(family)))
      .then((reason) => {
        if (alive) setFound(reason ? { family, reason } : undefined);
      });
    return () => {
      alive = false;
    };
  }, [family, phone]);
  return found && found.family === family && !phone
    ? { field, reason: found.reason }
    : null;
}

function FontFamilyInput({
  title,
  description,
  placeholder,
  testId,
  value,
  onCommit,
  problem,
}: {
  title: string;
  description: string;
  placeholder: string;
  testId: string;
  value: string;
  onCommit: (v: string) => void;
  /** Why the terminal cannot draw this font, said beside the box. */
  problem?: string | null;
}) {
  const [draft, setDraft] = useState(value);
  const problemId = useId();

  useEffect(() => {
    setDraft(value);
  }, [value]);

  // Commit (and trim) only on blur/Enter so a trailing space can be typed
  // mid-edit, e.g. "JetBrains Mono ".
  const commit = () => {
    const next = draft.trim();
    if (next !== draft) setDraft(next);
    if (next !== value) onCommit(next);
  };

  return (
    <>
      <SettingRow title={title} description={description}>
        <input
          type="text"
          aria-label={title}
          aria-invalid={problem ? true : undefined}
          aria-describedby={problem ? problemId : undefined}
          data-testid={testId}
          value={draft}
          placeholder={placeholder}
          onChange={(e) => setDraft(e.target.value)}
          onBlur={commit}
          onKeyDown={(e) => {
            if (e.key === "Enter") e.currentTarget.blur();
          }}
          className="h-8 w-48 rounded-md border border-border bg-background px-2.5 text-label outline-none focus:border-foreground/40 focus-visible:ring-2 focus-visible:ring-ring aria-invalid:border-destructive"
        />
      </SettingRow>
      {problem ? (
        <Alert
          id={problemId}
          variant="destructive"
          data-tone="error"
          data-testid={`${testId}-problem`}
        >
          <AlertTitle>The terminal can't use this font</AlertTitle>
          <AlertDescription>
            {problem.charAt(0).toUpperCase() + problem.slice(1)}. The terminal
            uses a fallback font until this is fixed.
          </AlertDescription>
        </Alert>
      ) : null}
    </>
  );
}
