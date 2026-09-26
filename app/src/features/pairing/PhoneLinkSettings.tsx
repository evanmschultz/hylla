import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Switch } from "@/components/ui/switch";
import { Textarea } from "@/components/ui/textarea";
import { invoke } from "@tauri-apps/api/core";
import { type JSX, useCallback, useEffect, useId, useState } from "react";

/** `PhoneLinkTuning` in `crates/hylla-settings/src/phone_link.rs`. */
export type PhoneLinkTuning = Record<string, number | number[] | string[]>;

/** `PhoneLink` in `crates/hylla-settings/src/phone_link.rs`. */
export interface PhoneLinkSettings {
  enabled: boolean;
  /** `ip:port`, IPv6 bracketed. */
  listen: string | null;
  /** Empty: the phone starts nothing of its own. */
  commands: string[];
  tuning: PhoneLinkTuning;
}

/** `PhoneLinkSettingsView` in `src-tauri/src/lib.rs`. */
export interface PhoneLinkSettingsView {
  /** `null`: no row saved yet, or it cannot be read; the link is off. */
  settings: PhoneLinkSettings | null;
  /** Why the stored row cannot be read; a save replaces it. */
  unreadable: string | null;
  shipped: PhoneLinkSettings;
  fullAppCommands: string[];
  alwaysAllowed: string[];
}

export interface PhoneLinkSettingsClient {
  settings(): Promise<PhoneLinkSettingsView>;
  saveSettings(settings: PhoneLinkSettings): Promise<PhoneLinkSettingsView>;
}

export const tauriPhoneLinkSettingsClient: PhoneLinkSettingsClient = {
  settings: () => invoke<PhoneLinkSettingsView>("remote_link_settings_show"),
  saveSettings: (settings) =>
    invoke<PhoneLinkSettingsView>("remote_link_settings_save", { settings }),
};

/**
 * The backend names fields as the row spells them, which MCP callers read;
 * this screen calls `listen` "Address".
 */
function forScreen(line: string): string {
  return line.replace(/^listen:/, "Address:");
}

/** A refused save arrives as `{ errors: string[] }` (`SaveRefused`). */
function refusal(e: unknown): string[] {
  if (
    typeof e === "object" &&
    e !== null &&
    Array.isArray((e as { errors?: unknown }).errors)
  ) {
    return (e as { errors: unknown[] }).errors.map(String).map(forScreen);
  }
  return [forScreen(e instanceof Error ? e.message : String(e))];
}

function parseCommands(text: string): string[] {
  return text
    .split("\n")
    .map((line) => line.trim())
    .filter((line) => line.length > 0);
}

function sameSet(a: string[], b: string[]): boolean {
  const left = new Set(a);
  const right = new Set(b);
  return left.size === right.size && [...left].every((x) => right.has(x));
}

function sameList(a: string[], b: string[]): boolean {
  return a.length === b.length && a.every((x, i) => x === b[i]);
}

export function PhoneLinkSettingsForm({
  client = tauriPhoneLinkSettingsClient,
  onSaved,
}: {
  client?: PhoneLinkSettingsClient;
  /** Runs after every save the backend accepted, so the pairing view re-reads. */
  onSaved?: () => void;
}): JSX.Element {
  const [view, setView] = useState<PhoneLinkSettingsView | null>(null);
  const [listen, setListen] = useState("");
  const [commands, setCommands] = useState("");
  const [errors, setErrors] = useState<string[]>([]);
  const [saved, setSaved] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const addressId = useId();
  const commandsId = useId();
  const hintId = useId();

  const current = view?.settings ?? view?.shipped ?? null;

  const adopt = useCallback((next: PhoneLinkSettingsView) => {
    setView(next);
    const s = next.settings ?? next.shipped;
    setListen(s.listen ?? "");
    setCommands(s.commands.join("\n"));
  }, []);

  useEffect(() => {
    let live = true;
    client.settings().then(
      (next) => live && adopt(next),
      (e) => live && setErrors(refusal(e)),
    );
    return () => {
      live = false;
    };
  }, [client, adopt]);

  const save = async (enabled: boolean, message: string) => {
    if (current === null) return;
    setBusy(true);
    setErrors([]);
    setSaved(null);
    try {
      const trimmed = listen.trim();
      adopt(
        await client.saveSettings({
          ...current,
          enabled,
          listen: trimmed === "" ? null : trimmed,
          commands: parseCommands(commands),
        }),
      );
      setSaved(message);
      onSaved?.();
    } catch (e) {
      setErrors(refusal(e));
    } finally {
      setBusy(false);
    }
  };

  const enabled = view?.settings?.enabled ?? false;
  const listed = parseCommands(commands);
  const wholeApp =
    listed.length > 0 && view !== null && sameSet(listed, view.fullAppCommands);
  const unsaved =
    current !== null &&
    ((listen.trim() || null) !== (current.listen ?? null) ||
      !sameList(listed, current.commands));
  const summary =
    listed.length === 0
      ? [
          "Nothing.",
          "The phone can watch and type in terminals opened here.",
          "It cannot open a shell.",
        ]
      : wholeApp
        ? ["The whole app.", "The phone can open terminals and run commands."]
        : [`${listed.length} command${listed.length === 1 ? "" : "s"}.`];

  return (
    <section
      aria-label="Phone link settings"
      data-testid="phone-link-settings"
      className="flex flex-col gap-4 rounded-md border px-4 py-3"
    >
      <div className="flex items-center justify-between gap-3">
        <label
          htmlFor={`${addressId}-switch`}
          className="text-[13px] font-medium"
        >
          Phone link
        </label>
        <Switch
          id={`${addressId}-switch`}
          aria-describedby={hintId}
          checked={enabled}
          disabled={busy || current === null}
          onCheckedChange={(next) =>
            void save(next, next ? "Phone link is on." : "Phone link is off.")
          }
        />
      </div>
      <p id={hintId} className="text-[12px] text-muted-foreground">
        {enabled ? "On. Pair your phone below." : "Off. Nothing listens."}
      </p>

      <div className="flex flex-col gap-1.5">
        <label htmlFor={addressId} className="text-[12px] font-medium">
          Address
        </label>
        <Input
          id={addressId}
          value={listen}
          placeholder="100.64.0.1:4960"
          spellCheck={false}
          autoCapitalize="off"
          autoCorrect="off"
          disabled={busy || current === null}
          onChange={(e) => setListen(e.target.value)}
          className="font-mono text-[12px]"
        />
        <span className="text-[11px] text-muted-foreground">
          This computer's own address and a port. 0.0.0.0 is not allowed.
        </span>
        <details className="text-[11px] text-muted-foreground">
          <summary className="cursor-pointer">Which address?</summary>
          <p className="mt-1">
            Use this computer's Tailscale address (starts with 100.) so only
            your own devices can reach it. A home network address works too.
            IPv6 goes in brackets: [fd7a::1]:4960.
          </p>
        </details>
      </div>

      <fieldset className="m-0 flex min-w-0 flex-col gap-1.5 border-0 p-0">
        <legend className="mb-1.5 p-0 text-[12px] font-medium">
          What the phone may start
        </legend>
        <p
          data-testid="phone-link-commands-summary"
          data-tone={wholeApp ? "warning" : undefined}
          className={`flex flex-col text-[12px] ${
            wholeApp
              ? "text-amber-700 dark:text-amber-400"
              : "text-muted-foreground"
          }`}
        >
          {summary.map((line) => (
            <span key={line}>{line}</span>
          ))}
        </p>
        <div className="flex flex-wrap gap-2">
          <Button
            variant="outline"
            size="sm"
            disabled={busy || listed.length === 0}
            onClick={() => setCommands("")}
          >
            Allow nothing
          </Button>
          <Button
            variant="outline"
            size="sm"
            disabled={busy || view === null}
            onClick={() =>
              setCommands((view?.fullAppCommands ?? []).join("\n"))
            }
          >
            Allow the whole app
          </Button>
        </div>
        <details className="text-[11px] text-muted-foreground">
          <summary className="cursor-pointer">Edit the list</summary>
          <label htmlFor={commandsId} className="mt-1 block">
            Commands, one per line
          </label>
          <Textarea
            id={commandsId}
            value={commands}
            rows={6}
            spellCheck={false}
            disabled={busy || current === null}
            onChange={(e) => setCommands(e.target.value)}
            className="mt-1 font-mono text-[11px]"
          />
        </details>
      </fieldset>

      {view?.unreadable ? (
        <div
          role="alert"
          data-tone="error"
          data-testid="phone-link-unreadable"
          className="text-[12px] text-destructive"
        >
          {view.unreadable}
        </div>
      ) : null}
      {unsaved && (
        <p
          data-testid="phone-link-unsaved"
          className="flex flex-col text-[12px] text-amber-700 dark:text-amber-400"
        >
          <span>Not saved yet.</span>
          <span>Save keeps it. The switch saves it too.</span>
        </p>
      )}
      {errors.length > 0 && (
        <div
          role="alert"
          data-tone="error"
          className="flex flex-col gap-1 text-[12px] text-destructive"
        >
          {errors.map((line) => (
            <span key={line}>{line}</span>
          ))}
        </div>
      )}
      {saved !== null && errors.length === 0 && (
        <div role="status" className="text-[12px] text-muted-foreground">
          {saved}
        </div>
      )}

      <div>
        <Button
          size="sm"
          disabled={busy || current === null}
          onClick={() => void save(enabled, "Saved.")}
        >
          Save
        </Button>
      </div>
    </section>
  );
}
