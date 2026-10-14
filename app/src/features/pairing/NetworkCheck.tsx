import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { invoke } from "@tauri-apps/api/core";
import { type JSX, useEffect, useId, useState } from "react";
import { ProblemDetails, problemHeadline } from "./PhoneLinkSettings";

/** `NetworkCheckView` in `src-tauri/src/lib.rs`. */
export interface NetworkCheckView {
  /** `null`: the row is missing or unreadable, and `problem` says which. */
  everyMs: number | null;
  shippedMs: number;
  problem: string | null;
}

export interface NetworkCheckClient {
  show(): Promise<NetworkCheckView>;
  save(everyMs: number): Promise<NetworkCheckView>;
}

export const tauriNetworkCheckClient: NetworkCheckClient = {
  show: () => invoke<NetworkCheckView>("remote_link_network_check_show"),
  save: (everyMs) =>
    invoke<NetworkCheckView>("remote_link_network_check_save", { everyMs }),
};

/** A refused save arrives as `{ errors: string[] }` (`SaveRefused`). */
function refusal(e: unknown): string {
  if (
    typeof e === "object" &&
    e !== null &&
    Array.isArray((e as { errors?: unknown }).errors)
  ) {
    return (e as { errors: unknown[] }).errors.map(String).join("\n");
  }
  return e instanceof Error ? e.message : String(e);
}

/** A whole number of milliseconds, 1 or more; `null` for anything else. */
function parsed(text: string): number | null {
  const t = text.trim();
  if (!/^\d+$/.test(t)) return null;
  const n = Number(t);
  return Number.isSafeInteger(n) && n > 0 ? n : null;
}

/**
 * How often this computer looks whether its Wi-Fi or Tailscale changed. A
 * missing or unreadable setting is said in red, never filled in quietly: the
 * field then starts at the shipped value, and saving it is the fix.
 */
export function NetworkCheckSetting({
  client = tauriNetworkCheckClient,
}: {
  client?: NetworkCheckClient;
}): JSX.Element {
  const [view, setView] = useState<NetworkCheckView | null>(null);
  const [text, setText] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [saved, setSaved] = useState(false);
  const [busy, setBusy] = useState(false);
  const id = useId();

  const adopt = (next: NetworkCheckView) => {
    setView(next);
    setText(String(next.everyMs ?? next.shippedMs));
  };

  // biome-ignore lint/correctness/useExhaustiveDependencies: adopt only sets state.
  useEffect(() => {
    let live = true;
    client.show().then(
      (next) => live && adopt(next),
      (e) => live && setError(refusal(e)),
    );
    return () => {
      live = false;
    };
  }, [client]);

  const value = parsed(text);
  const unsaved = view !== null && value !== view.everyMs;

  const save = async () => {
    if (busy) return;
    if (value === null) {
      setError("Check every: use a whole number of milliseconds, 1 or more.");
      return;
    }
    setBusy(true);
    setError(null);
    setSaved(false);
    try {
      adopt(await client.save(value));
      setSaved(true);
    } catch (e) {
      setError(refusal(e));
    } finally {
      setBusy(false);
    }
  };

  const problem = view?.problem ?? null;
  return (
    <div data-testid="network-check" className="flex flex-col gap-1.5">
      <label htmlFor={id} className="text-label">
        Check for a network change every
      </label>
      <span id={`${id}-hint`} className="text-small text-muted-foreground">
        Milliseconds. Lower notices a new network sooner.
      </span>
      {problem !== null ? (
        <div className="flex flex-col gap-1">
          <p
            role="alert"
            data-tone="error"
            data-testid="network-check-problem"
            className="text-body text-destructive"
          >
            {problemHeadline(problem)}
          </p>
          <ProblemDetails problem={problem} />
        </div>
      ) : null}
      <div className="flex flex-wrap items-center gap-2">
        <Input
          id={id}
          inputMode="numeric"
          value={text}
          disabled={view === null}
          aria-invalid={error !== null}
          aria-describedby={
            error !== null ? `${id}-hint ${id}-error` : `${id}-hint`
          }
          onChange={(e) => {
            setText(e.target.value);
            setSaved(false);
            setError(null);
          }}
          className="w-32 font-mono text-label"
        />
        <Button
          size="sm"
          variant="outline"
          disabled={view === null}
          // Its own name: More settings holds the address's Save too.
          aria-label="Save network check"
          aria-disabled={busy || undefined}
          onClick={() => void save()}
          className="aria-disabled:cursor-progress aria-disabled:opacity-50"
        >
          Save
        </Button>
        {unsaved ? (
          <span className="text-body text-muted-foreground">
            Not saved yet.
          </span>
        ) : saved ? (
          <span role="status" className="text-body text-muted-foreground">
            Saved.
          </span>
        ) : null}
      </div>
      {error !== null ? (
        <p
          id={`${id}-error`}
          role="alert"
          data-tone="error"
          className="text-body text-destructive"
        >
          {error}
        </p>
      ) : null}
    </div>
  );
}
