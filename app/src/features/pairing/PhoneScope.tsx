import { Button } from "@/components/ui/button";
import {
  type ElementType,
  type JSX,
  type ReactNode,
  type Ref,
  useState,
} from "react";
import type {
  PhoneLinkSettingsClient,
  PhoneLinkSettingsView,
} from "./PhoneLinkSettings";

/** The saved row lets a phone start nothing, so an allowed phone can only watch. */
export function startsNothing(view: PhoneLinkSettingsView): boolean {
  return (view.settings ?? view.shipped).commands.length === 0;
}

function message(e: unknown): string {
  if (
    typeof e === "object" &&
    e !== null &&
    Array.isArray((e as { errors?: unknown }).errors)
  ) {
    return (e as { errors: unknown[] }).errors.map(String).join("\n");
  }
  return e instanceof Error ? e.message : String(e);
}

/**
 * Asked the moment the owner allows a phone while it may start nothing:
 * whether it may use the whole app. Allow saves that, built on the row as it
 * stands now so nothing set elsewhere is undone; "Choose less" goes to the
 * list. Never an empty list nobody chose.
 */
export function PhoneScopeAsk({
  client,
  label,
  onDone,
  onChooseLess,
  allowRef,
  Heading = "p",
}: {
  client: PhoneLinkSettingsClient;
  label: string;
  /** The whole app was saved. */
  onDone: () => void;
  onChooseLess: () => void;
  allowRef?: Ref<HTMLButtonElement>;
  /** The question's element: a dialog names itself by its title. */
  Heading?: ElementType<{ className?: string; children?: ReactNode }>;
}): JSX.Element {
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);

  const allow = async () => {
    setBusy(true);
    setProblem(null);
    try {
      const fresh = await client.settings();
      const row = fresh.settings ?? fresh.shipped;
      await client.saveSettings({ ...row, commands: fresh.fullAppCommands });
      onDone();
    } catch (e) {
      setProblem(`Couldn't save that.\n${message(e)}`);
    } finally {
      setBusy(false);
    }
  };

  return (
    <div data-testid="phone-scope-ask" className="flex flex-col gap-3">
      {/* A question waiting on the person: bold, at a section title's size. */}
      <Heading className="text-section font-bold">
        Let “{label || "this device"}” use the whole app?
      </Heading>
      <p className="flex flex-col text-body text-muted-foreground">
        <span>It can open terminals and run commands here.</span>
        <span>Choose less to pick what it may start.</span>
      </p>
      <div className="flex flex-wrap gap-2">
        <Button ref={allowRef} disabled={busy} onClick={() => void allow()}>
          Allow
        </Button>
        <Button variant="outline" disabled={busy} onClick={onChooseLess}>
          Choose less
        </Button>
      </div>
      {problem !== null ? (
        <p
          role="alert"
          data-tone="error"
          className="whitespace-pre-line text-body text-destructive"
        >
          {problem}
        </p>
      ) : null}
    </div>
  );
}
