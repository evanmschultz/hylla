import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import * as React from "react";

type Props = {
  onPair: (link: string) => Promise<void>;
  error: string | null;
};

/** Paste-only for now: the desktop shows the code, the phone never guesses it. */
export function PairScreen({ onPair, error }: Props): React.ReactElement {
  const [code, setCode] = React.useState("");
  const [busy, setBusy] = React.useState(false);
  const trimmed = code.trim();

  async function submit(e: React.FormEvent): Promise<void> {
    e.preventDefault();
    if (!trimmed || busy) return;
    setBusy(true);
    try {
      await onPair(trimmed);
    } finally {
      setBusy(false);
    }
  }

  return (
    <main className="flex min-h-dvh flex-col justify-center gap-6 p-6">
      <header className="flex flex-col gap-1">
        <h1 className="text-xl font-semibold">Pair with Hylla</h1>
        <p className="text-sm text-muted-foreground">
          Open Hylla on your desktop and paste the pairing link it shows
          (http://host:port/#t=...).
        </p>
      </header>
      <form className="flex flex-col gap-3" onSubmit={submit}>
        <label htmlFor="pairing-code" className="text-sm font-medium">
          Pairing code
        </label>
        <Input
          id="pairing-code"
          value={code}
          onChange={(e) => setCode(e.target.value)}
          autoCapitalize="off"
          autoCorrect="off"
          autoComplete="off"
          spellCheck={false}
        />
        <Button type="submit" disabled={!trimmed || busy}>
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
