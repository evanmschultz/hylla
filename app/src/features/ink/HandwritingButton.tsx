import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { Pen01Icon } from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import { useEffect, useState } from "react";
import {
  handwriting,
  InkRefused,
  type InkRunOptions,
  type InkTarget,
} from "./handwriting";

interface Props extends InkRunOptions {
  target: InkTarget;
}

/**
 * The handwriting ability's control for a host's text box: renders nothing
 * where the device does not offer it, so a host can place it unconditionally.
 * A type="button", so pressing it inside a form never submits the form.
 */
export function HandwritingButton({ target, keepInk }: Props) {
  const [offered, setOffered] = useState(false);
  const [busy, setBusy] = useState(false);
  const [refused, setRefused] = useState<string | null>(null);

  useEffect(() => {
    let live = true;
    handwriting.available().then(
      (yes) => live && setOffered(yes),
      (e: unknown) => {
        // A device that cannot say is a device that does not offer it, but a
        // developer reading the console learns why.
        console.error("hylla: handwriting availability check failed", e);
      },
    );
    return () => {
      live = false;
    };
  }, []);

  if (!offered) return null;

  const write = async () => {
    setRefused(null);
    setBusy(true);
    try {
      await handwriting.run(target, { keepInk });
    } catch (e) {
      setRefused(
        e instanceof InkRefused
          ? e.message
          : `Handwriting failed: ${e instanceof Error ? e.message : String(e)}`,
      );
    } finally {
      setBusy(false);
    }
  };

  return (
    <>
      <Button
        type="button"
        variant="ghost"
        size="touch"
        disabled={busy}
        onClick={() => void write()}
        data-ability="handwriting"
      >
        <HugeiconsIcon icon={Pen01Icon} strokeWidth={2} aria-hidden="true" />
        Write by hand
      </Button>
      {refused !== null && (
        <Alert variant="destructive" data-tone="error">
          <AlertTitle>Hylla could not read the handwriting</AlertTitle>
          <AlertDescription>{refused}</AlertDescription>
        </Alert>
      )}
    </>
  );
}
