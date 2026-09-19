import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { thisDevice } from "@/modules/sidebar/lib/desktopSession";
import * as React from "react";

type Props = {
  onPair: (link: string, label: string) => Promise<void>;
  error: string | null;
};

/** Paste-only for now: the desktop shows the link, the phone never guesses it. */
export function PairScreen({ onPair, error }: Props): React.ReactElement {
  const [code, setCode] = React.useState("");
  // The desktop lists enrolled phones by this name, and a typist refused by
  // this phone is told it.
  const [label, setLabel] = React.useState(thisDevice);
  const [busy, setBusy] = React.useState(false);
  const trimmed = code.trim();
  const name = label.trim();

  async function submit(e: React.FormEvent): Promise<void> {
    e.preventDefault();
    if (!trimmed || !name || busy) return;
    setBusy(true);
    try {
      await onPair(trimmed, name);
    } finally {
      setBusy(false);
    }
  }

  return (
    <main className="flex flex-1 flex-col justify-center gap-6 overflow-y-auto p-6">
      <header className="flex flex-col gap-1">
        <h1 className="text-xl font-semibold">Pair with Hylla</h1>
        <p className="text-sm text-muted-foreground">
          Use this phone to watch and type into the terminals open in Hylla on
          your desktop.
        </p>
      </header>
      <ol className="flex list-decimal flex-col gap-1 pl-5 text-sm text-muted-foreground">
        <li>On the desktop, open Hylla Settings → Pairing.</li>
        <li>Copy the pairing link it shows.</li>
        <li>Paste it below and tap Pair. You only do this once.</li>
      </ol>
      <form className="flex flex-col gap-3" onSubmit={submit}>
        <label htmlFor="pairing-link" className="text-sm font-medium">
          Pairing link
        </label>
        <Input
          id="pairing-link"
          value={code}
          onChange={(e) => setCode(e.target.value)}
          autoCapitalize="off"
          autoCorrect="off"
          autoComplete="off"
          spellCheck={false}
          inputMode="url"
          enterKeyHint="next"
          placeholder="http://…/#v=2&k=…&p=…"
          // The link carries a one-time secret: masked so a shoulder or a screenshot does not carry it.
          className={trimmed ? "[-webkit-text-security:disc]" : undefined}
        />
        <p className="text-xs text-muted-foreground">
          Pairing link from the desktop (hidden once pasted)
        </p>
        <label htmlFor="device-name" className="text-sm font-medium">
          Device name
        </label>
        <Input
          id="device-name"
          value={label}
          onChange={(e) => setLabel(e.target.value)}
          autoComplete="off"
          enterKeyHint="go"
        />
        <Button type="submit" disabled={!trimmed || !name || busy}>
          Pair
        </Button>
      </form>
      {error ? (
        <Alert variant="destructive" data-tone="error">
          <AlertTitle>Pairing failed</AlertTitle>
          <AlertDescription>{error}</AlertDescription>
        </Alert>
      ) : null}
    </main>
  );
}
