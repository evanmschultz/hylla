import { Switch } from "@/components/ui/switch";
import * as React from "react";
import { loadOfflineDecl, setKeepBoardList } from "./boardCache";

export const KEEP_BOARD_TITLE = "Keep the board list on this device";
export const KEEP_BOARD_NOTE =
  "Shown, marked as saved, when your computer can't be reached. Threads, files, graphs and code are never kept here.";

type State =
  | { kind: "loading" }
  | { kind: "ready"; keep: boolean | null; error: string | null };

/**
 * Whether this phone keeps the last board list it read from the computer,
 * written to the phone's own declarations (`offline.board_list`). A
 * declaration this build cannot read is said in full, never shown as off.
 */
export function KeepBoardSetting(): React.ReactElement {
  const [state, setState] = React.useState<State>({ kind: "loading" });
  const noteId = React.useId();

  React.useEffect(() => {
    let live = true;
    void loadOfflineDecl().then((decl) => {
      if (!live) return;
      setState(
        decl.ok
          ? { kind: "ready", keep: decl.boardList, error: null }
          : { kind: "ready", keep: null, error: decl.problem },
      );
    });
    return () => {
      live = false;
    };
  }, []);

  async function choose(keep: boolean): Promise<void> {
    if (state.kind !== "ready") return;
    const before = state.keep;
    setState({ kind: "ready", keep, error: null });
    try {
      await setKeepBoardList(keep);
    } catch (e) {
      console.error("hylla: keeping the board could not be saved:", e);
      setState({
        kind: "ready",
        keep: before,
        error: `Couldn't save. Try again. (${e instanceof Error ? e.message : String(e)})`,
      });
    }
  }

  return (
    <div className="flex flex-col gap-2 rounded-lg border border-border/60 bg-card/60 px-3 py-2.5">
      <div className="flex min-h-11 items-center justify-between gap-3 text-body">
        <span aria-hidden>{KEEP_BOARD_TITLE}</span>
        <Switch
          aria-label={KEEP_BOARD_TITLE}
          aria-describedby={noteId}
          aria-busy={state.kind === "loading"}
          disabled={state.kind === "loading"}
          checked={state.kind === "ready" && state.keep === true}
          onCheckedChange={(v) => void choose(v)}
        />
      </div>
      <p id={noteId} className="text-small text-muted-foreground">
        {KEEP_BOARD_NOTE}
      </p>
      {state.kind === "ready" && state.error !== null ? (
        <p
          role="alert"
          data-tone="error"
          className="text-body text-destructive"
        >
          {state.error}
        </p>
      ) : null}
    </div>
  );
}
