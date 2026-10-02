import { RadioGroup, RadioGroupItem } from "@/components/ui/radio-group";
import * as React from "react";
import { phoneStore } from "./phoneStore";

/** `KEY_KEYCHAIN_POLICY` in `mobile/src-tauri/src/phone_lock.rs`. */
export const UNLOCK_KEY = "lock.keychain_policy";

/**
 * `KEYCHAIN_POLICY_VALUES` and `KeychainPolicy::words` in
 * `mobile/src-tauri/src/phone_lock.rs`, in the same order. The shell reads the
 * stored value at launch, so a value it does not know locks the phone.
 */
export const UNLOCK_METHODS = [
  { value: "user-presence", label: "Face ID or passcode" },
  { value: "device-passcode", label: "Passcode only" },
] as const;

type Method = (typeof UNLOCK_METHODS)[number]["value"];

function isMethod(v: unknown): v is Method {
  return UNLOCK_METHODS.some((m) => m.value === v);
}

export const UNLOCK_NOTE = "Takes effect the next time you unlock Hylla.";

type State =
  | { kind: "loading" }
  | { kind: "ready"; value: Method | null; error: string | null };

/**
 * How the phone lock asks for the owner. Writes the phone's own declaration
 * store, the one the shell parses at launch; the device key moves to the new
 * method at the next unlock.
 */
export function UnlockWithSetting(): React.ReactElement {
  const [state, setState] = React.useState<State>({ kind: "loading" });
  const titleId = React.useId();
  const noteId = React.useId();

  React.useEffect(() => {
    let live = true;
    phoneStore()
      .get<unknown>(UNLOCK_KEY)
      .then(
        (stored) => {
          if (live) {
            setState({
              kind: "ready",
              value: isMethod(stored) ? stored : null,
              error: null,
            });
          }
        },
        (e: unknown) => {
          console.error("hylla: the unlock method could not be read:", e);
          if (live) {
            setState({
              kind: "ready",
              value: null,
              error: "Couldn't read this setting.",
            });
          }
        },
      );
    return () => {
      live = false;
    };
  }, []);

  async function choose(next: string): Promise<void> {
    if (state.kind !== "ready" || !isMethod(next)) return;
    const before = state.value;
    setState({ kind: "ready", value: next, error: null });
    try {
      const s = phoneStore();
      await s.set(UNLOCK_KEY, next);
      // autoSave is off: an unsaved choice is lost at the next launch.
      await s.save();
    } catch (e) {
      console.error("hylla: the unlock method could not be saved:", e);
      // The store still holds the unsaved choice, and any later save would
      // write it; put back the one in force.
      if (before !== null) {
        await phoneStore()
          .set(UNLOCK_KEY, before)
          .catch((undo: unknown) =>
            console.error(
              "hylla: the unlock method could not be put back:",
              undo,
            ),
          );
      }
      setState({
        kind: "ready",
        value: before,
        error: "Couldn't save. Try again.",
      });
    }
  }

  const value = state.kind === "ready" ? state.value : null;
  return (
    <div className="flex flex-col gap-2 rounded-lg border border-border/60 bg-card/60 px-3 py-2.5">
      <span id={titleId} className="text-[0.78125rem] font-medium">
        Unlock with
      </span>
      <RadioGroup
        aria-labelledby={titleId}
        aria-describedby={noteId}
        aria-busy={state.kind === "loading"}
        disabled={state.kind === "loading"}
        value={value ?? ""}
        onValueChange={(v) => void choose(v)}
        className="gap-2"
      >
        {UNLOCK_METHODS.map((m) => (
          <label
            key={m.value}
            htmlFor={`${titleId}-${m.value}`}
            className="flex min-h-11 cursor-pointer items-center gap-3 rounded-md border border-border/60 px-3 text-[0.8125rem] has-[[aria-checked=true]]:border-foreground/60 has-[:focus-visible]:ring-2 has-[:focus-visible]:ring-ring"
          >
            <RadioGroupItem id={`${titleId}-${m.value}`} value={m.value} />
            <span>{m.label}</span>
          </label>
        ))}
      </RadioGroup>
      <p id={noteId} className="text-[0.8125rem] text-muted-foreground">
        {UNLOCK_NOTE}
      </p>
      {state.kind === "ready" && state.error ? (
        <p
          role="alert"
          data-tone="error"
          className="text-[0.8125rem] text-destructive"
        >
          {state.error}
        </p>
      ) : null}
    </div>
  );
}
