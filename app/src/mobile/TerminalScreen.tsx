import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import * as React from "react";
import { describeEnd } from "./endMessage";
import type { BarKey } from "./keys";
import type { RemoteTerminal } from "./remoteTerminal";

type Props = {
  remote: RemoteTerminal;
  onBack: () => void;
};

const BAR: { key: BarKey; label: string; glyph: string }[] = [
  { key: "esc", label: "Esc", glyph: "Esc" },
  { key: "tab", label: "Tab", glyph: "Tab" },
  { key: "left", label: "Left", glyph: "←" },
  { key: "down", label: "Down", glyph: "↓" },
  { key: "up", label: "Up", glyph: "↑" },
  { key: "right", label: "Right", glyph: "→" },
];

export function TerminalScreen({ remote, onBack }: Props): React.ReactElement {
  const host = React.useRef<HTMLDivElement>(null);
  const state = React.useSyncExternalStore(remote.subscribe, remote.snapshot);

  React.useEffect(() => {
    if (host.current) remote.mount(host.current);
  }, [remote]);

  const end = state.end ? describeEnd(state.end.info, state.end.error) : null;

  return (
    <section className="flex min-h-0 flex-1 flex-col">
      <header className="flex items-center gap-2 px-2 py-1">
        <Button variant="ghost" size="sm" onClick={onBack}>
          Sessions
        </Button>
        <span className="text-sm font-medium">Session {remote.sessionId}</span>
      </header>
      {end ? (
        <Alert
          variant="destructive"
          data-tone="error"
          className="mx-2 mb-2 w-auto"
        >
          <AlertTitle>{end.title}</AlertTitle>
          <AlertDescription>{end.detail}</AlertDescription>
        </Alert>
      ) : null}
      <div ref={host} className="min-h-0 flex-1 overflow-auto bg-black" />
      <div
        role="toolbar"
        aria-label="Keys"
        className="flex gap-1 overflow-x-auto border-t p-1"
      >
        <Button
          variant={state.ctrl ? "default" : "outline"}
          size="sm"
          aria-pressed={state.ctrl}
          // Keeps the soft keyboard up: focus stays in xterm's textarea.
          onMouseDown={(e) => e.preventDefault()}
          onClick={() => remote.toggleCtrl()}
        >
          Ctrl
        </Button>
        {BAR.map((k) => (
          <Button
            key={k.key}
            variant="outline"
            size="sm"
            aria-label={k.label}
            onMouseDown={(e) => e.preventDefault()}
            onClick={() => remote.pressKey(k.key)}
          >
            {k.glyph}
          </Button>
        ))}
      </div>
    </section>
  );
}
