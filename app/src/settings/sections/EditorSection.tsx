import { Input } from "@/components/ui/input";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Switch } from "@/components/ui/switch";
import { fmtShortcut } from "@/lib/platform";
import {
  FORMATTER_LABELS,
  FORMATTERS,
} from "@/modules/editor/lib/externalFormat";
import { EXPOSED_LANGUAGES } from "@/modules/editor/lib/languageDefinitions";
import {
  AUTO_SAVE_MODES,
  type AutoSaveMode,
  isAutoSaveMode,
} from "@/modules/settings/autoSaveMode";
import { usePreferencesStore } from "@/modules/settings/preferences";
import { isPhoneBuild } from "@/modules/settings/settingsSheet";
import {
  AUTO_SAVE_DELAY_MAX,
  AUTO_SAVE_DELAY_MIN,
  clampAutoSaveDelay,
  EDITOR_FONT_SIZES,
  type EditorFormatter,
  setEditorAutoSaveDelay,
  setEditorAutoSaveMode,
  setEditorCustomFormatCommand,
  setEditorFontOverride,
  setEditorFontSize,
  setEditorFormatOnSave,
  setEditorFormatter,
  setEditorFormatterByLang,
  setEditorWordWrap,
  setVimMode,
} from "@/modules/settings/store";
import { useShortcutLabel } from "@/modules/shortcuts";
import { Cancel01Icon } from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import { useEffect, useId, useState } from "react";
import { LspServersGroup } from "../components/LspServersGroup";
import { SectionHeader } from "../components/SectionHeader";
import { SettingRow } from "../components/SettingRow";

const AUTO_SAVE_STEP_SECONDS = 0.1;

function msToSeconds(ms: number): string {
  return String(ms / 1000);
}

export function EditorSection() {
  const editorFontSize = usePreferencesStore((s) => s.editorFontSize);
  const editorFontOverride = usePreferencesStore((s) => s.editorFontOverride);
  const vimMode = usePreferencesStore((s) => s.vimMode);
  const editorWordWrap = usePreferencesStore((s) => s.editorWordWrap);
  const editorFormatOnSave = usePreferencesStore((s) => s.editorFormatOnSave);
  const editorFormatter = usePreferencesStore((s) => s.editorFormatter);
  const editorFormatterByLang = usePreferencesStore(
    (s) => s.editorFormatterByLang,
  );
  const usesCustom =
    editorFormatter === "custom" ||
    Object.values(editorFormatterByLang).includes("custom");

  return (
    <div className="flex flex-col gap-6">
      <SectionHeader
        title="Editor"
        description="Editing behavior, saving, and language servers."
      />

      <div className="flex flex-col gap-2">
        <Label>Appearance</Label>
        <SettingRow
          title="Own font size for the editor"
          description={
            editorFontOverride
              ? "On: the editor uses the size below."
              : "Off: the editor follows Font size in General."
          }
        >
          <Switch
            aria-label="Own font size for the editor"
            data-testid="editor-font-override"
            checked={editorFontOverride}
            onCheckedChange={(v) => void setEditorFontOverride(v)}
          />
        </SettingRow>
        {editorFontOverride && (
          <SettingRow
            title="Editor font size"
            description="Code editor text only."
          >
            <Select
              value={String(editorFontSize)}
              onValueChange={(v) => void setEditorFontSize(Number(v))}
            >
              <SelectTrigger
                aria-label="Editor font size"
                data-testid="editor-font-size"
                size="sm"
                className="h-8 w-28 text-[0.75rem]"
              >
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                {EDITOR_FONT_SIZES.map((size) => (
                  <SelectItem
                    key={size}
                    value={String(size)}
                    className="text-[0.75rem]"
                  >
                    {size} px
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          </SettingRow>
        )}
      </div>

      <div className="flex flex-col gap-2">
        <Label>Editing</Label>
        <SettingRow
          title="Vim mode"
          description="Enable Vim keybindings in the code editor."
        >
          <Switch
            aria-label="Vim mode"
            checked={vimMode}
            onCheckedChange={(v) => void setVimMode(v)}
          />
        </SettingRow>
        <SettingRow
          title="Word wrap"
          description="Wrap long lines instead of scrolling horizontally."
        >
          <Switch
            aria-label="Word wrap"
            checked={editorWordWrap}
            onCheckedChange={(v) => void setEditorWordWrap(v)}
          />
        </SettingRow>
      </div>

      <div className="flex flex-col gap-2">
        <Label>Saving</Label>
        <AutoSaveSettings />
        <SettingRow
          title="Format on save"
          description="Format the file when it saves. Not when saving after a delay."
        >
          <Switch
            aria-label="Format on save"
            checked={editorFormatOnSave}
            onCheckedChange={(v) => void setEditorFormatOnSave(v)}
          />
        </SettingRow>
        {editorFormatOnSave && (
          <>
            <SettingRow
              title="Formatter"
              description="Language server formats the buffer before writing; external tools run on the saved file from your PATH."
            >
              <FormatterSelect
                label="Formatter"
                value={editorFormatter}
                onChange={(v) => void setEditorFormatter(v)}
              />
            </SettingRow>
            {usesCustom && <CustomFormatCommandInput />}
            <FormatterOverrides />
          </>
        )}
      </div>

      <LspServersGroup />
    </div>
  );
}

/** Short enough to fit the control on a phone (DL-461). */
const AUTO_SAVE_LABELS: Record<AutoSaveMode, string> = {
  off: "Off",
  afterDelay: "After a delay",
  onFocusChange: "On editor leave",
  onWindowChange: "On window leave",
};

/** How a person saves by hand: the phone has no Ctrl key, only its Save button. */
type SaveWords = { without: string; only: string; leave: string };

function saveWords(saveKey: string): SaveWords {
  return isPhoneBuild()
    ? {
        without: "tapping Save",
        only: "tap Save",
        leave: "tap or move out of the editor",
      }
    : {
        without: saveKey,
        only: `press ${saveKey}`,
        leave: "click or move out of the editor",
      };
}

/** What each mode does, under the control: the label only names it. */
function autoSaveHelp(mode: AutoSaveMode, words: SaveWords): string {
  switch (mode) {
    case "off":
      return `Saves only when you ${words.only}.`;
    case "afterDelay":
      return "Saves a moment after you stop typing.";
    case "onFocusChange":
      return `Saves when you ${words.leave}.`;
    case "onWindowChange":
      return "Saves when you switch to another window or app.";
  }
}

export function AutoSaveSettings() {
  const mode = usePreferencesStore((s) => s.editorAutoSaveMode);
  const delay = usePreferencesStore((s) => s.editorAutoSaveDelay);
  const words = saveWords(
    fmtShortcut(...useShortcutLabel("editor.save").split(" ")),
  );
  const helpId = useId();
  return (
    <>
      <SettingRow
        title="Auto save"
        description={`When to save without ${words.without}.`}
      >
        <div className="flex w-48 max-w-full flex-col gap-1">
          <Select
            value={mode}
            onValueChange={(v) => {
              if (isAutoSaveMode(v)) void setEditorAutoSaveMode(v);
            }}
          >
            <SelectTrigger
              size="sm"
              className="h-8 w-full text-[0.75rem]"
              aria-label="Auto save"
              aria-describedby={helpId}
            >
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              {AUTO_SAVE_MODES.map((m) => (
                <SelectItem key={m} value={m} className="text-[0.75rem]">
                  {AUTO_SAVE_LABELS[m]}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
          <p
            id={helpId}
            className="text-[0.65625rem] leading-relaxed text-muted-foreground"
          >
            {autoSaveHelp(mode, words)}
          </p>
        </div>
      </SettingRow>
      {mode === "afterDelay" && (
        <AutoSaveDelayInput
          value={delay}
          onChange={(v) => void setEditorAutoSaveDelay(v)}
        />
      )}
    </>
  );
}

const FORMATTER_OPTIONS: EditorFormatter[] = [
  "lsp",
  ...(Object.keys(FORMATTERS) as EditorFormatter[]),
  "custom",
];

function FormatterSelect({
  label,
  value,
  onChange,
}: {
  /** What a screen reader calls the select; the row around it is not a label. */
  label: string;
  value: EditorFormatter;
  onChange: (v: EditorFormatter) => void;
}) {
  return (
    <Select value={value} onValueChange={(v) => onChange(v as EditorFormatter)}>
      <SelectTrigger className="h-8 w-40 text-[0.75rem]" aria-label={label}>
        <SelectValue />
      </SelectTrigger>
      <SelectContent>
        {FORMATTER_OPTIONS.map((id) => (
          <SelectItem key={id} value={id}>
            {FORMATTER_LABELS[id]}
          </SelectItem>
        ))}
      </SelectContent>
    </Select>
  );
}

function CustomFormatCommandInput() {
  const stored = usePreferencesStore((s) => s.editorCustomFormatCommand);
  const [draft, setDraft] = useState(stored);

  useEffect(() => {
    setDraft(stored);
  }, [stored]);

  return (
    <SettingRow
      title="Custom command"
      description="Runs on the saved file; {file} is replaced with the quoted path (appended when omitted)."
    >
      <Input
        aria-label="Custom format command"
        value={draft}
        placeholder="mytool --fix {file}"
        onChange={(e) => setDraft(e.target.value)}
        onBlur={() => {
          if (draft !== stored) void setEditorCustomFormatCommand(draft);
        }}
        onKeyDown={(e) => {
          if (e.key === "Enter") e.currentTarget.blur();
        }}
        className="h-8 w-64 font-mono text-[0.75rem] md:text-[0.75rem]"
      />
    </SettingRow>
  );
}

function FormatterOverrides() {
  const byLang = usePreferencesStore((s) => s.editorFormatterByLang);
  const entries = Object.entries(byLang);
  const unused = EXPOSED_LANGUAGES.filter((l) => !(l.ext in byLang));

  const update = (next: Record<string, EditorFormatter>) =>
    void setEditorFormatterByLang(next);

  return (
    <>
      <SettingRow
        title="Language overrides"
        description="Use a different formatter for specific languages (e.g. Ruff for Python)."
      >
        <button
          type="button"
          disabled={unused.length === 0}
          className="h-8 rounded-md border border-border px-3 text-[0.75rem] text-muted-foreground hover:bg-accent hover:text-foreground disabled:opacity-50"
          onClick={() => {
            const first = unused[0];
            if (first) update({ ...byLang, [first.ext]: "lsp" });
          }}
        >
          Add override
        </button>
      </SettingRow>
      {entries.map(([lang, formatter]) => (
        <div
          key={lang}
          className="flex items-center justify-end gap-2 rounded-md border border-border/50 bg-muted/20 px-3 py-1.5"
        >
          <Select
            value={lang}
            onValueChange={(nextLang) => {
              if (nextLang === lang) return;
              const next = { ...byLang };
              delete next[lang];
              next[nextLang] = formatter;
              update(next);
            }}
          >
            <SelectTrigger
              className="h-7 w-44 text-[0.75rem]"
              aria-label="Override language"
            >
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              {EXPOSED_LANGUAGES.filter(
                (l) => l.ext === lang || !(l.ext in byLang),
              ).map((l) => (
                <SelectItem key={l.ext} value={l.ext}>
                  {l.name}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
          <FormatterSelect
            label={`Formatter for ${EXPOSED_LANGUAGES.find((l) => l.ext === lang)?.name ?? lang}`}
            value={formatter}
            onChange={(v) => update({ ...byLang, [lang]: v })}
          />
          <button
            type="button"
            className="rounded-sm p-1 text-muted-foreground hover:bg-accent hover:text-foreground"
            title="Remove override"
            onClick={() => {
              const next = { ...byLang };
              delete next[lang];
              update(next);
            }}
          >
            <HugeiconsIcon icon={Cancel01Icon} size={12} strokeWidth={2} />
          </button>
        </div>
      ))}
    </>
  );
}

function Label({ children }: { children: React.ReactNode }) {
  return (
    <span className="text-[0.6875rem] font-medium tracking-tight text-muted-foreground">
      {children}
    </span>
  );
}

function AutoSaveDelayInput({
  value,
  onChange,
}: {
  value: number;
  onChange: (v: number) => void;
}) {
  const [draft, setDraft] = useState(msToSeconds(value));

  useEffect(() => {
    setDraft(msToSeconds(value));
  }, [value]);

  const commit = () => {
    const n = Number(draft);
    if (!Number.isFinite(n)) {
      setDraft(msToSeconds(value));
      return;
    }
    const clamped = clampAutoSaveDelay(n * 1000);
    setDraft(msToSeconds(clamped));
    if (clamped !== value) onChange(clamped);
  };

  return (
    <SettingRow
      title="Wait time"
      description="How long to wait after you stop typing."
    >
      <div className="flex items-center gap-2">
        <Input
          type="number"
          aria-label="Wait time in seconds"
          min={AUTO_SAVE_DELAY_MIN / 1000}
          max={AUTO_SAVE_DELAY_MAX / 1000}
          step={AUTO_SAVE_STEP_SECONDS}
          value={draft}
          onChange={(e) => setDraft(e.target.value)}
          onBlur={commit}
          onKeyDown={(e) => {
            if (e.key === "Enter") {
              e.currentTarget.blur();
            }
          }}
          className="h-8 w-20 rounded-md border border-border bg-background px-2.5 text-right text-[0.75rem] md:text-[0.75rem] tabular-nums outline-none focus:border-foreground/40 focus-visible:ring-0 focus-visible:border-foreground/40 [appearance:textfield] [&::-webkit-outer-spin-button]:appearance-none [&::-webkit-inner-spin-button]:appearance-none"
        />
        <span className="text-[0.6875rem] text-muted-foreground">sec</span>
      </div>
    </SettingRow>
  );
}
