const interval = 50;

type Milestone =
  | "browser acquired"
  | "context opened"
  | "page opened"
  | "bridge prepared"
  | "document"
  | "entry response received"
  | "entry response finished"
  | "shell visible"
  | "caller ready"
  | "page closed"
  | "context closed"
  | "close promise settled";

/** One entry's monotonic clock. Never record request contents or the origin. */
export class WarmTiming {
  private readonly start: number;
  private last: number;
  private readonly tick: ReturnType<typeof setInterval>;
  private peak = 0;
  private operationPeak?: number;
  private closePeak?: number;
  private readonly pending = new Set<object>();
  private routes = 0;
  private failure = false;
  private readonly events: { elapsed: number; name: string; counts: string }[] =
    [];
  private output?: (line: string) => void;

  constructor(private readonly now = () => performance.now()) {
    this.start = now();
    this.last = this.start;
    this.tick = setInterval(() => this.sample(), interval);
  }

  private sample(): void {
    const at = this.now();
    this.peak = Math.max(this.peak, at - this.last - interval);
    this.last = at;
  }

  request(request: object): void {
    this.pending.add(request);
  }

  ended(request: object): void {
    this.pending.delete(request);
  }

  async route(run: () => Promise<void>): Promise<void> {
    this.routes++;
    try {
      await run();
    } finally {
      this.routes--;
    }
  }

  mark(name: Milestone | "close requested" | "failure", pages?: number): void {
    if (name === "close promise settled") {
      this.sample();
      this.closePeak = this.peak;
    }
    const counts =
      pages === undefined
        ? ""
        : ` pages=${pages} requests=${this.pending.size} routes=${this.routes}`;
    const elapsed = Math.round(this.now() - this.start);
    // The close can still settle after the deadline has been reported.
    if (this.output) this.output(`${name}=${elapsed}ms${counts}`);
    else this.events.push({ name, elapsed, counts });
  }

  closing(pages: number): void {
    this.sample();
    this.operationPeak = this.peak;
    this.peak = 0;
    this.mark("close requested", pages);
  }

  failed(pages: number): void {
    this.failure = true;
    this.mark("failure", pages);
  }

  failureReport(report: string): string {
    this.sample();
    const steps = this.events.map(({ name, elapsed, counts }, i) => {
      const previous = this.events[i - 1]?.elapsed ?? 0;
      return `${name}: +${elapsed - previous}ms${counts}`;
    });
    return [report, ...steps, this.delays()].join("\n");
  }

  finish(enabled: boolean, write: (line: string) => void): void {
    clearInterval(this.tick);
    this.sample();
    if (!enabled && !this.failure) return;
    this.output = write;
    const events = this.events.map(
      ({ name, elapsed, counts }) => `${name}=${elapsed}ms${counts}`,
    );
    write(`${events.join("; ")}; ${this.delays()}`);
  }

  private delays(): string {
    const operation = this.operationPeak ?? this.peak;
    const close =
      this.operationPeak === undefined ? 0 : (this.closePeak ?? this.peak);
    return `operationPeakDelay=${Math.round(operation)}ms closePeakDelay=${Math.round(close)}ms`;
  }
}
