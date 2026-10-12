/**
 * Puts `text` on the clipboard and says so. Where the clipboard refuses, it
 * says that instead: the text beside it can still be selected by hand.
 */

import { Button } from "@/components/ui/button";
import { type ReactElement, useState } from "react";

export function CopyText({
  text,
  words = "Copy my text",
  name,
  size = "touch",
}: {
  text: string;
  /** The button's words. */
  words?: string;
  /** The button's accessible name where its words alone do not say what. */
  name?: string;
  size?: "touch" | "sm" | "xs";
}): ReactElement {
  const [copied, setCopied] = useState(false);
  const [refused, setRefused] = useState<string | null>(null);
  return (
    <>
      <Button
        type="button"
        variant="outline"
        size={size}
        aria-label={name}
        onClick={() => {
          const said = (why: string | null) => {
            setCopied(why === null);
            setRefused(why);
          };
          const done = navigator.clipboard?.writeText(text);
          if (done === undefined) said("this view has no clipboard");
          else
            done.then(
              () => said(null),
              (e: unknown) =>
                said(e instanceof Error ? e.message || e.name : String(e)),
            );
        }}
      >
        {words}
      </Button>
      {/* Always mounted: a live region inserted with its text is not announced. */}
      <span role="status" className="text-body text-muted-foreground">
        {copied ? "Copied." : null}
      </span>
      {refused !== null && (
        <p
          role="alert"
          data-tone="error"
          className="text-body text-destructive"
        >
          Couldn't copy. Select the text and copy it. Reason: {refused}
        </p>
      )}
    </>
  );
}
