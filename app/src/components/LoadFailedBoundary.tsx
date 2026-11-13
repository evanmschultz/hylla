import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { isPhoneBuild } from "@/modules/settings/settingsSheet";
import * as React from "react";

type Props = {
  /** The view's name, as in "<title> failed to load". */
  title: string;
  /** Lays out the box the alert sits in. */
  className: string;
  /** Gives the page a fresh load; `lazyWithRetry`'s `retry`. */
  onRetry: () => void;
  /** Reloads the window; a test passes its own. */
  reload?: () => void;
  /** Logged with the error, for devtools. */
  crashLog?: string;
  children: React.ReactNode;
};

type State = { error: Error | null; triedInPlace: boolean };

function reloadWindow(): void {
  window.location.reload();
}

/**
 * Shows a page that failed to load or crashed as an alert with a way forward.
 * Try again first loads the page anew in place. Some engines keep a module
 * that failed as failed, so if that try fails too, the next one reloads the
 * window, which always starts clean.
 */
export class LoadFailedBoundary extends React.Component<Props, State> {
  override state: State = { error: null, triedInPlace: false };

  static getDerivedStateFromError(error: Error): Partial<State> {
    return { error };
  }

  override componentDidCatch(error: Error): void {
    if (this.props.crashLog) console.error(this.props.crashLog, error);
  }

  private readonly tryAgain = (): void => {
    if (this.state.triedInPlace) {
      (this.props.reload ?? reloadWindow)();
      return;
    }
    this.props.onRetry();
    this.setState({ error: null, triedInPlace: true });
  };

  override render(): React.ReactNode {
    const { error } = this.state;
    if (!error) return this.props.children;
    return (
      <div className={this.props.className}>
        <LoadFailed
          title={this.props.title}
          message={error.message}
          onTryAgain={this.tryAgain}
        />
      </div>
    );
  }
}

function LoadFailed({
  title,
  message,
  onTryAgain,
}: {
  title: string;
  message: string;
  onTryAgain: () => void;
}) {
  const button = React.useRef<HTMLButtonElement>(null);
  React.useEffect(() => {
    const el = button.current;
    if (el === null) return;
    // The failed page took focus with it, so focus is nowhere or on the box
    // around it. Focus anywhere else is the person's, and stays.
    const active = document.activeElement;
    if (active === null || active === document.body || active.contains(el)) {
      el.focus();
    }
  }, []);
  return (
    <Alert variant="destructive" data-tone="error" className="max-w-md">
      <AlertTitle>{title} failed to load</AlertTitle>
      <AlertDescription>
        <p>{message}</p>
        <Button
          ref={button}
          size={isPhoneBuild() ? "touch" : "default"}
          variant="outline"
          // The alert's red on the button's own fill is under 4.5:1 in light.
          className="text-foreground"
          onClick={onTryAgain}
        >
          Try again
        </Button>
      </AlertDescription>
    </Alert>
  );
}
