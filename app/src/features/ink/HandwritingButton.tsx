import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { useTap } from "@/modules/terminal/lib/useTap";
import { Pen01Icon } from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import { useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import {
  handwriting,
  InkRefused,
  type InkRunOptions,
  type InkTarget,
} from "./handwriting";
import { leaveInk } from "./leftInk";

interface Props extends InkRunOptions {
  target: InkTarget;
  /**
   * Reads where the pad's keep switch starts, at each press, so a read that
   * failed is tried again by the next press. When it fails no pad opens: the
   * switch has no default to open at.
   */
  readKeepInk?: () => Promise<boolean>;
  /** Hides the control and keeps the run in flight and its words alive. */
  held?: boolean;
  /** Where its refusal is said, so a row with no room for words stays whole. */
  alertsIn?: HTMLElement | null;
}

interface Refused {
  title: string;
  words: string;
}

function wordsOf(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

/**
 * The handwriting ability's control for a host's text box: renders nothing
 * where the device does not offer it, so a host can place it unconditionally.
 * A type="button", so pressing it inside a form never submits the form.
 */
export function HandwritingButton({
  target,
  keepInk,
  takesFiles = false,
  readKeepInk,
  held = false,
  alertsIn,
}: Props) {
  const [offered, setOffered] = useState(false);
  const [busy, setBusy] = useState(false);
  const [refused, setRefused] = useState<Refused | null>(null);
  const running = useRef(false);
  const live = useRef(true);

  useEffect(() => {
    live.current = true;
    handwriting.available().then(
      (yes) => live.current && setOffered(yes),
      (e: unknown) => {
        if (live.current) {
          setRefused({
            title: "Handwriting is unavailable",
            words: wordsOf(e),
          });
        }
      },
    );
    return () => {
      live.current = false;
    };
  }, []);

  const write = async (): Promise<void> => {
    if (running.current) return;
    running.current = true;
    setRefused(null);
    setBusy(true);
    target.saveCaret?.();
    try {
      let start = keepInk;
      // The setting says only where a keep switch starts: a host with none to
      // start must not be stopped by a setting that is missing.
      if (takesFiles && readKeepInk !== undefined) {
        try {
          start = await readKeepInk();
        } catch (e) {
          const words = wordsOf(e);
          // With the control gone its own alert would never draw.
          if (live.current) {
            setRefused({ title: "Handwriting did not open", words });
          } else leaveInk({ says: `Handwriting did not open: ${words}` });
          return;
        }
        if (!live.current) return;
      }
      await handwriting.run(target, { keepInk: start, takesFiles });
    } catch (e) {
      const words =
        e instanceof InkRefused
          ? e.message
          : `Handwriting failed: ${wordsOf(e)}`;
      // With the control gone its own alert would never draw.
      if (live.current) {
        setRefused({ title: "Hylla could not read the handwriting", words });
      } else leaveInk({ says: words });
    } finally {
      running.current = false;
      setBusy(false);
    }
  };
  const tap = useTap(() => void write());

  if (!offered && refused === null) return null;

  const alert = refused !== null && (
    <Alert variant="destructive" data-tone="error">
      <AlertTitle>{refused.title}</AlertTitle>
      <AlertDescription>{refused.words}</AlertDescription>
    </Alert>
  );

  return (
    <>
      {offered && !held && (
        <Button
          type="button"
          variant="ghost"
          size="touch"
          // Never disabled: a disabled button lets a press through to what is
          // under it, and that press takes focus and the selection off the box.
          aria-disabled={busy || undefined}
          aria-busy={busy || undefined}
          // A press keeps focus and the selection in the box being written in.
          onMouseDown={(e) => e.preventDefault()}
          {...tap}
          data-ability="handwriting"
        >
          <HugeiconsIcon icon={Pen01Icon} strokeWidth={2} aria-hidden="true" />
          Write by hand
        </Button>
      )}
      {alert !== false && alertsIn ? createPortal(alert, alertsIn) : alert}
    </>
  );
}
