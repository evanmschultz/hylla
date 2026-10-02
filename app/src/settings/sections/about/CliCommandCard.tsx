import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useState } from "react";

/** Mirrors `CliStatus` in src-tauri/src/cli_install.rs. */
export type CliStatus = {
  state: "installed" | "missing" | "stale" | "other_hylla" | "foreign";
  link: string;
  linkDir: string;
  pointsAt: string | null;
  pathChecked: boolean;
  onPath: boolean;
  shadowedBy: string | null;
  profile: string;
  pathLine: string;
};

function message(err: unknown): string {
  return err instanceof Error ? err.message : String(err);
}

function StatusLine({ status }: { status: CliStatus }) {
  switch (status.state) {
    case "installed":
      return (
        <>
          Installed at{" "}
          <code className="font-mono break-words">{status.link}</code>
        </>
      );
    case "missing":
      return <>Not installed.</>;
    case "stale":
      return (
        <>
          Not installed. The old link points to an app that is gone. Install to
          fix it.
        </>
      );
    case "other_hylla":
      return (
        <>
          <code className="font-mono break-words">{status.link}</code> opens
          another Hylla app
          {status.pointsAt ? (
            <>
              {" "}
              (<code className="font-mono break-words">{status.pointsAt}</code>)
            </>
          ) : null}
          . Install to use this one instead.
        </>
      );
    case "foreign":
      return (
        <>
          <code className="font-mono break-words">{status.link}</code> is taken
          by another program
          {status.pointsAt ? (
            <>
              {" "}
              (<code className="font-mono break-words">{status.pointsAt}</code>)
            </>
          ) : null}
          . Remove it, then check again.
        </>
      );
  }
}

/**
 * The app carries the `hylla` CLI; this puts it on the terminal's PATH. The
 * Rust side does the work and re-reads a terminal's PATH on each check,
 * so "Check again" sees a line the user just added.
 */
export function CliCommandCard() {
  const [status, setStatus] = useState<CliStatus | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<{ title: string; text: string } | null>(
    null,
  );
  const [copy, setCopy] = useState<"idle" | "copied" | "failed">("idle");

  useEffect(() => {
    if (copy !== "copied") return;
    const t = setTimeout(() => setCopy("idle"), 1500);
    return () => clearTimeout(t);
  }, [copy]);

  const run = useCallback(async (command: "check" | "install") => {
    setBusy(true);
    setError(null);
    try {
      setStatus(
        command === "install"
          ? await invoke<CliStatus>("hylla_cli_install")
          : await invoke<CliStatus>("hylla_cli_status"),
      );
    } catch (err) {
      setError({
        title:
          command === "install"
            ? "Could not install the hylla command"
            : "Could not check the hylla command",
        text: message(err),
      });
    } finally {
      setBusy(false);
    }
  }, []);

  useEffect(() => {
    void run("check");
  }, [run]);

  // A failed copy is said out loud: a button that quietly does nothing
  // leaves the user pasting whatever the clipboard held before.
  const copyLine = (line: string) => {
    setCopy("idle");
    Promise.resolve()
      .then(() => navigator.clipboard.writeText(line))
      .then(
        () => setCopy("copied"),
        () => setCopy("failed"),
      );
  };

  // Only what the backend will replace; it refuses anything else anyway.
  const canInstall =
    status?.state === "missing" ||
    status?.state === "stale" ||
    status?.state === "other_hylla";
  const installed = status?.state === "installed";

  return (
    <section
      aria-labelledby="about-cli-heading"
      className="flex flex-col gap-3"
      data-testid="about-cli"
    >
      <h2 id="about-cli-heading" className="text-sm font-semibold">
        The hylla command
      </h2>
      <p className="text-[0.8125rem] text-muted-foreground">
        Use Hylla from a terminal. It comes with the app.
      </p>

      <p
        className="text-[0.8125rem]"
        role="status"
        data-testid="about-cli-status"
      >
        {status ? (
          <StatusLine status={status} />
        ) : error ? (
          "Not checked."
        ) : (
          "Checking…"
        )}
      </p>

      {error ? (
        <Alert variant="destructive" data-tone="error">
          <AlertTitle>{error.title}</AlertTitle>
          <AlertDescription>{error.text}</AlertDescription>
        </Alert>
      ) : null}

      {installed && status.pathChecked && !status.onPath ? (
        <div
          className="flex flex-col gap-2 rounded-xl border border-border/60 bg-card/60 p-3 text-[0.8125rem]"
          data-testid="about-cli-path-hint"
        >
          <p className="font-medium">Your terminal can't find it yet.</p>
          <p className="text-muted-foreground">
            Add this line to{" "}
            <code className="font-mono break-words">{status.profile}</code>,
            then open a new terminal:
          </p>
          <div className="flex items-center gap-2">
            {/* Wraps rather than scrolls: a line cut off at the edge hides
                the part that would be copied wrong. */}
            <code className="min-w-0 flex-1 rounded-md bg-muted px-2 py-1.5 font-mono text-[0.75rem] break-words whitespace-pre-wrap select-text">
              {status.pathLine}
            </code>
            <Button
              variant="outline"
              size="sm"
              onClick={() => copyLine(status.pathLine)}
              aria-label="Copy the PATH line"
            >
              Copy
            </Button>
          </div>
          <p
            role="status"
            data-testid="about-cli-copy-status"
            className={
              copy === "failed" ? "text-destructive" : "text-muted-foreground"
            }
          >
            {copy === "copied"
              ? "Copied."
              : copy === "failed"
                ? "Could not copy. Select the line and copy it yourself."
                : ""}
          </p>
        </div>
      ) : null}

      {installed && !status.pathChecked ? (
        <p className="text-[0.8125rem] text-muted-foreground">
          Could not check your terminal's PATH. If{" "}
          <code className="font-mono">hylla</code> is not found, add{" "}
          <code className="font-mono break-words">{status.linkDir}</code> to it.
        </p>
      ) : null}

      {installed && status.onPath && status.shadowedBy ? (
        <p className="text-[0.8125rem]" data-testid="about-cli-shadowed">
          Another <code className="font-mono">hylla</code> runs first:{" "}
          <code className="font-mono break-words">{status.shadowedBy}</code>.
          Remove it to use this one.
        </p>
      ) : null}

      {installed && status.onPath && !status.shadowedBy ? (
        <p className="text-[0.8125rem] text-muted-foreground">
          Try it in a new terminal:{" "}
          <code className="font-mono text-foreground">hylla --help</code>
        </p>
      ) : null}

      <div className="flex gap-2">
        {canInstall ? (
          <Button size="sm" disabled={busy} onClick={() => void run("install")}>
            {busy ? "Installing…" : "Install hylla command"}
          </Button>
        ) : (
          <Button
            variant="outline"
            size="sm"
            disabled={busy}
            onClick={() => void run("check")}
          >
            {busy ? "Checking…" : "Check again"}
          </Button>
        )}
      </div>
    </section>
  );
}
