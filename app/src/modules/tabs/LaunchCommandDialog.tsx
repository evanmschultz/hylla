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
import {
  checkLaunchCommand,
  LaunchCommandRefused,
  launchCommandFault,
} from "@/modules/terminal/lib/launchCommand";
import { useEffect, useId, useState } from "react";

type Props = {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  current: string | undefined;
  /** The tab holds more than one terminal, so the command binds the focused one. */
  split: boolean;
  onSave: (command: string | undefined) => void;
};

export function LaunchCommandDialog({
  open,
  onOpenChange,
  current,
  split,
  onSave,
}: Props) {
  const [value, setValue] = useState(current ?? "");
  const [error, setError] = useState<string | null>(null);
  const inputId = useId();

  // A single-line field drops a stored newline, so it would show, and then
  // save, a command other than the stored one without saying so.
  useEffect(() => {
    if (!open) return;
    setValue(current ?? "");
    const fault = current === undefined ? null : launchCommandFault(current);
    setError(fault ? `The saved command will not run: ${fault}.` : null);
  }, [open, current]);

  const save = () => {
    try {
      onSave(checkLaunchCommand(value));
      onOpenChange(false);
    } catch (e) {
      if (!(e instanceof LaunchCommandRefused)) throw e;
      setError(e.message);
    }
  };

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="sm:max-w-md">
        <DialogHeader>
          <DialogTitle>Run on restart</DialogTitle>
          <DialogDescription>
            {split
              ? "Hylla types this in the focused pane after a restart."
              : "Hylla types this in this tab after a restart."}
          </DialogDescription>
        </DialogHeader>
        <label htmlFor={inputId} className="text-xs font-medium">
          Command
        </label>
        <Input
          id={inputId}
          autoFocus
          value={value}
          aria-invalid={error !== null}
          onChange={(e) => {
            setValue(e.target.value);
            setError(null);
          }}
          onKeyDown={(e) => {
            if (e.key === "Enter") {
              e.preventDefault();
              save();
            }
          }}
          placeholder="tmux new -A -s main"
          spellCheck={false}
          autoCapitalize="off"
          autoCorrect="off"
        />
        {error ? (
          <p role="alert" className="text-xs text-destructive">
            {error}
          </p>
        ) : (
          <p className="text-xs text-muted-foreground">
            Leave empty to run nothing.
          </p>
        )}
        <DialogFooter>
          {current !== undefined && (
            <Button
              variant="ghost"
              onClick={() => {
                onSave(undefined);
                onOpenChange(false);
              }}
            >
              Remove
            </Button>
          )}
          <Button variant="ghost" onClick={() => onOpenChange(false)}>
            Cancel
          </Button>
          <Button onClick={save}>Save</Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
