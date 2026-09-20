/**
 * Start a declared workflow from the app.
 *
 * THE TOKEN IS NOT MINTED HERE, and that is the whole shape of this surface. DL-186 keeps minting
 * on the CLI because a spawned agent is held out of it by having no tool that reaches it — a mint
 * on a port would hand that authority to anything on the machine that can make a request. So the
 * dialog BUILDS the exact mint command from what the developer chose, and takes the token back.
 *
 * Rule Zero: one idea per line, the next action always visible, and the run's outcome in plain
 * words rather than a status enum.
 */

import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import {
  createHyllaClient,
  type HyllaClient,
  type WorkflowStartOutcome,
} from "@/lib/hylla";
import * as React from "react";

export interface RunWorkflowDialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  /** Opens the board, so a started run can be watched where it reports. */
  onShowBoard: () => void;
  /** Injected by tests; production builds its own. */
  client?: HyllaClient;
}

/** Shell-quotes one argument so a path or branch holding a space survives copy-paste. */
function quote(value: string): string {
  return /^[\w./@-]+$/.test(value)
    ? value
    : `'${value.split("'").join(`'\\''`)}'`;
}

/**
 * A fresh replay identity per run. NOT a default Hylla picked and hid: it is shown, it is
 * editable, and the runtime refuses a run with no seed at all — a compiled one would pin every run
 * on this install to a single replay identity.
 */
function freshSeed(): number {
  return Math.floor(Math.random() * 2 ** 31);
}

/** Plain-words reading of a run's disposition. */
function said(outcome: WorkflowStartOutcome): string {
  switch (outcome.status) {
    case "suspended":
      return outcome.waiting_step
        ? `Running. It is waiting for an answer at: ${outcome.waiting_step}`
        : "Running. It is waiting for an answer.";
    case "completed":
      return "Finished.";
    case "cancelled":
      return "Cancelled.";
    default:
      return outcome.error ? `Stopped: ${outcome.error}` : "Stopped.";
  }
}

export function RunWorkflowDialog({
  open,
  onOpenChange,
  onShowBoard,
  client: injected,
}: RunWorkflowDialogProps): React.ReactElement {
  const clientRef = React.useRef<HyllaClient | null>(injected ?? null);
  clientRef.current ??= createHyllaClient();
  const client = clientRef.current;

  const [workflowId, setWorkflowId] = React.useState("");
  const [artifactId, setArtifactId] = React.useState("");
  const [branch, setBranch] = React.useState("");
  const [snapshot, setSnapshot] = React.useState("");
  const [capability, setCapability] = React.useState("");
  const [seed, setSeed] = React.useState(() => String(freshSeed()));
  const [busy, setBusy] = React.useState(false);
  /**
   * The command that was copied, not a flag: editing a field rebuilds the command, and a stale
   * "Copied" would claim the clipboard holds what is now on screen when it holds the old one.
   */
  const [copiedCommand, setCopiedCommand] = React.useState("");
  const [error, setError] = React.useState<string | null>(null);
  const [outcome, setOutcome] = React.useState<WorkflowStartOutcome | null>(
    null,
  );

  const scoped =
    workflowId.trim() !== "" &&
    artifactId.trim() !== "" &&
    branch.trim() !== "" &&
    snapshot.trim() !== "";

  const mintCommand = scoped
    ? `hylla capability mint ${quote(workflowId.trim())} --artifact-id ${quote(
        artifactId.trim(),
      )} --branch ${quote(branch.trim())} --snapshot ${snapshot.trim()}`
    : "";

  const submit = React.useCallback(
    async (e: React.FormEvent) => {
      e.preventDefault();
      setError(null);
      setOutcome(null);
      setBusy(true);
      try {
        setOutcome(
          await client.workflowRun({
            workflow_id: workflowId.trim(),
            artifact_id: artifactId.trim(),
            branch: branch.trim(),
            snapshot: Number(snapshot.trim()),
            capability,
            hook_seed: Number(seed.trim()),
          }),
        );
        // One token admits one run; keeping it in a field invites a second press that reuses it.
        setCapability("");
        setSeed(String(freshSeed()));
      } catch (err) {
        setError(err instanceof Error ? err.message : String(err));
      } finally {
        setBusy(false);
      }
    },
    [client, workflowId, artifactId, branch, snapshot, capability, seed],
  );

  const runnable =
    scoped &&
    capability.trim() !== "" &&
    seed.trim() !== "" &&
    Number.isInteger(Number(snapshot.trim())) &&
    Number.isInteger(Number(seed.trim()));

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent
        className="max-h-[85dvh] max-w-lg overflow-y-auto"
        data-testid="run-workflow-dialog"
      >
        <DialogHeader>
          <DialogTitle>Run a workflow</DialogTitle>
          <DialogDescription>
            Pick what to run. Get a token. Start it.
          </DialogDescription>
        </DialogHeader>

        <form onSubmit={submit} className="flex flex-col gap-5">
          <div className="flex flex-col gap-3">
            <p className="text-sm font-medium">1. Pick what to run</p>

            <div className="flex flex-col gap-2">
              <Label htmlFor="run-workflow-id">Workflow</Label>
              <Input
                id="run-workflow-id"
                value={workflowId}
                onChange={(e) => setWorkflowId(e.target.value)}
                placeholder="the id you declared"
                data-testid="run-workflow-id"
                disabled={busy}
              />
            </div>

            <div className="grid gap-2 sm:grid-cols-3">
              <div className="flex flex-col gap-2 sm:col-span-2">
                <Label htmlFor="run-workflow-artifact">Artifact</Label>
                <Input
                  id="run-workflow-artifact"
                  value={artifactId}
                  onChange={(e) => setArtifactId(e.target.value)}
                  data-testid="run-workflow-artifact"
                  disabled={busy}
                />
              </div>
              <div className="flex flex-col gap-2">
                <Label htmlFor="run-workflow-branch">Branch</Label>
                <Input
                  id="run-workflow-branch"
                  value={branch}
                  onChange={(e) => setBranch(e.target.value)}
                  data-testid="run-workflow-branch"
                  disabled={busy}
                />
              </div>
            </div>

            <div className="grid gap-2 sm:grid-cols-2">
              <div className="flex flex-col gap-2">
                <Label htmlFor="run-workflow-snapshot">Snapshot</Label>
                <Input
                  id="run-workflow-snapshot"
                  inputMode="numeric"
                  value={snapshot}
                  onChange={(e) => setSnapshot(e.target.value)}
                  data-testid="run-workflow-snapshot"
                  disabled={busy}
                />
              </div>
              <div className="flex flex-col gap-2">
                <Label htmlFor="run-workflow-seed">Replay seed</Label>
                <Input
                  id="run-workflow-seed"
                  inputMode="numeric"
                  value={seed}
                  onChange={(e) => setSeed(e.target.value)}
                  aria-describedby="run-workflow-seed-hint"
                  data-testid="run-workflow-seed"
                  disabled={busy}
                />
                <p
                  id="run-workflow-seed-hint"
                  className="text-xs text-muted-foreground"
                >
                  A fresh number each run. Change it only to replay one.
                </p>
              </div>
            </div>
          </div>

          <div className="flex flex-col gap-2">
            <p className="text-sm font-medium">2. Get a token</p>
            <p className="text-xs text-muted-foreground">
              Tokens are minted in the terminal, never here. Run this:
            </p>
            <div className="flex items-start gap-2">
              <code
                // `break-words`, never `break-all`: a shell command wraps at its spaces, so a
                // reader still sees whole flags.
                className="min-w-0 flex-1 select-all break-words rounded-md bg-muted px-2 py-1 font-mono text-xs"
                data-testid="run-workflow-mint-command"
              >
                {mintCommand || "Fill in the four fields above."}
              </code>
              <Button
                type="button"
                variant="secondary"
                size="sm"
                disabled={!scoped}
                onClick={() => {
                  void navigator.clipboard
                    ?.writeText(mintCommand)
                    .then(() => setCopiedCommand(mintCommand))
                    .catch(() => setCopiedCommand(""));
                }}
                data-testid="run-workflow-copy-mint"
              >
                {copiedCommand !== "" && copiedCommand === mintCommand
                  ? "Copied"
                  : "Copy"}
              </Button>
            </div>
          </div>

          <div className="flex flex-col gap-2">
            <p className="text-sm font-medium">3. Start it</p>
            <Label htmlFor="run-workflow-capability">Token</Label>
            <Input
              id="run-workflow-capability"
              type="password"
              autoComplete="off"
              value={capability}
              onChange={(e) => setCapability(e.target.value)}
              placeholder="paste it here"
              data-testid="run-workflow-capability"
              disabled={busy}
            />
          </div>

          {outcome && (
            <div
              className="flex flex-col gap-2 rounded-md bg-muted px-3 py-2"
              role="status"
              data-testid="run-workflow-outcome"
            >
              <p className="text-sm">{said(outcome)}</p>
              <p className="break-all font-mono text-xs text-muted-foreground">
                {outcome.run_id}
              </p>
              <Button
                type="button"
                variant="secondary"
                onClick={onShowBoard}
                data-testid="run-workflow-show-board"
              >
                Show it on the board
              </Button>
            </div>
          )}

          {error && (
            <Alert
              variant="destructive"
              data-tone="error"
              data-testid="run-workflow-error"
            >
              <AlertTitle>It did not start</AlertTitle>
              <AlertDescription>{error}</AlertDescription>
            </Alert>
          )}

          <DialogFooter>
            <Button
              type="submit"
              disabled={busy || !runnable}
              data-testid="run-workflow-submit"
            >
              {busy ? "Starting…" : "Run"}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}

export default RunWorkflowDialog;
