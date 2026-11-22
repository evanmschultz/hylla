import { Button } from "@/components/ui/button";
import { useId, useRef, useState } from "react";
import type { EditorDraft } from "./lib/drafts";

/** Kept words have no disk base: only the person's choice restores them. */
export function EditorRecovery({
  draft,
  unopened = false,
}: {
  draft: EditorDraft;
  unopened?: boolean;
}) {
  const title = useId();
  const locked = useRef(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const choose = async (action: () => Promise<void>) => {
    if (locked.current) return;
    locked.current = true;
    setBusy(true);
    setError(null);
    try {
      await action();
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause));
    } finally {
      locked.current = false;
      setBusy(false);
    }
  };
  if (draft.asides?.length === 0 && !busy && error === null) return null;
  return (
    <section
      aria-labelledby={title}
      aria-busy={busy}
      className="max-h-64 shrink-0 overflow-auto border-b border-border px-3 py-2 text-body"
    >
      <h2 id={title}>Kept copies</h2>
      {draft.asides === null ? (
        <p role="status">Kept copies are not available yet.</p>
      ) : (
        <>
          <p>
            Restore replaces the editor text. Unsaved words stay in a kept copy.
          </p>
          {unopened ? <p>Open the file before restoring a kept copy.</p> : null}
          {draft.asides.map((aside, index) => (
            <details key={aside.key} open>
              <summary>Kept copy {index + 1}</summary>
              {aside.text.trim() === "" ? (
                <p>
                  {aside.text === ""
                    ? "Empty copy (no text)."
                    : "Whitespace-only copy."}
                </p>
              ) : null}
              <pre className="max-h-32 overflow-auto whitespace-pre-wrap break-words font-mono">
                {aside.text}
              </pre>
              <div className="flex flex-wrap gap-2">
                <Button
                  variant="outline"
                  size="touch"
                  disabled={busy || unopened}
                  onClick={() =>
                    void choose(() => draft.restoreAside(aside.key))
                  }
                >
                  Restore kept copy
                </Button>
                <Button
                  variant="ghost"
                  size="touch"
                  disabled={busy}
                  onClick={() =>
                    void choose(() => draft.discardAside(aside.key))
                  }
                >
                  Discard kept copy
                </Button>
              </div>
            </details>
          ))}
        </>
      )}
      {busy ? <p role="status">Keeping your choice…</p> : null}
      {error ? (
        <p role="alert" data-tone="error">
          Could not finish your choice. {error}
        </p>
      ) : null}
    </section>
  );
}
