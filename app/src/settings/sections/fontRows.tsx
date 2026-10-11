import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { detectMonoFontFamily, resolveFontFamily } from "@/lib/fonts";
import {
  BOLD_STEPS,
  boldWeight,
  FONT_SIZES,
  type PlainSurface,
  type TerminalFontField,
  terminalFontField,
} from "@/modules/settings/fontSettings";
import { usePreferencesStore } from "@/modules/settings/preferences";
import { FONT_WEIGHTS, setSurfaceFontSize } from "@/modules/settings/store";
import { terminalFontProblem } from "@/modules/terminal/lib/terminalFace";
import { type ReactNode, useEffect, useId, useState } from "react";
import { SettingRow } from "../components/SettingRow";

/**
 * The font controls the settings tabs share: General's global ones, and each
 * part's own size beside that part's other settings (DL-608 item 1).
 */

/** A group's name inside a settings tab. */
export function GroupLabel({ children }: { children: ReactNode }) {
  return (
    <span className="text-section tracking-tight text-muted-foreground">
      {children}
    </span>
  );
}

export function WeightSelect({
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

/** Each step names the weight bold then draws at, so the choice is seen. */
export function BoldStepSelect({
  label,
  weight,
  value,
  onChange,
}: {
  label: string;
  /** The text weight the step sits on. */
  weight: string;
  value: number;
  onChange: (v: number) => void;
}) {
  return (
    <Select value={String(value)} onValueChange={(v) => onChange(Number(v))}>
      <SelectTrigger
        aria-label={label}
        data-testid="bold-step"
        className="h-8 w-44 text-label"
      >
        <SelectValue />
      </SelectTrigger>
      <SelectContent>
        {BOLD_STEPS.map((step) => (
          <SelectItem key={step} value={String(step)} className="text-label">
            +{step}, bold {boldWeight(weight, step)}
          </SelectItem>
        ))}
      </SelectContent>
    </Select>
  );
}

export function SizeSelect({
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

/** What a part's size picker holds while the part follows the global size. */
const FOLLOWS = "follows";

/**
 * A part's own text size, beside its other settings: the global size until
 * one is picked, which the global size then no longer moves (DL-599, DL-608).
 */
export function OwnSizeSetting({
  surface,
  title,
}: {
  surface: PlainSurface;
  title: string;
}) {
  const global = usePreferencesStore((s) => s.fontSize);
  const own = usePreferencesStore((s) => s.surfaceFontSizes[surface] ?? null);
  return (
    <SettingRow title={title}>
      <Select
        value={own === null ? FOLLOWS : String(own)}
        onValueChange={(v) =>
          void setSurfaceFontSize(surface, v === FOLLOWS ? null : Number(v))
        }
      >
        <SelectTrigger
          aria-label={title}
          data-testid={`surface-size-${surface}`}
          size="sm"
          className="h-8 w-36 max-w-full text-label"
        >
          <SelectValue />
        </SelectTrigger>
        <SelectContent>
          <SelectItem value={FOLLOWS} className="text-label">
            Global, {global} px
          </SelectItem>
          {FONT_SIZES.map((s) => (
            <SelectItem key={s} value={String(s)} className="text-label">
              {s} px
            </SelectItem>
          ))}
        </SelectContent>
      </Select>
    </SettingRow>
  );
}

export type TerminalFontProblem = { field: TerminalFontField; reason: string };

/**
 * Why the terminal cannot draw the font it is set to, and which field sets
 * that font (`terminalFontField`). Asked of the host the terminal asks, so the
 * two always agree.
 */
export function useTerminalFontProblem(
  phone: boolean,
): TerminalFontProblem | null {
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

export function FontFamilyInput({
  title,
  description,
  placeholder,
  testId,
  value,
  onCommit,
  problem,
}: {
  title: string;
  description?: string;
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
