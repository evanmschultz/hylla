/**
 * What a failed e2e test leaves behind, so its failure can still be read after
 * the run: its trace, and the browser protocol messages just before it ended.
 * Shared by every config whose tests must leave them, so a control run proves
 * the same settings the suite runs with.
 */

/**
 * Recorded on a test's FIRST run, kept only where that run FAILED. The
 * evidence needs no retry to exist, so obtaining it never turns an
 * intermittent red green — a retry-gated mode captures nothing at all
 * wherever `retries` is 0, which is every local run.
 *
 * Screenshots off: recording is paid by every test, passing ones included,
 * and the filmstrip is the expensive half. This suite already saturates
 * the CPU and its live flakes are timeouts, so overhead here buys more of
 * the failures it is meant to explain. DOM snapshots, network and sources
 * stay on — they are what a timeout is read from.
 */
export const E2E_TRACE = {
  mode: "retain-on-first-failure",
  screenshots: false,
  snapshots: true,
  sources: true,
} as const;

/** Playwright's debug namespace for every message on the browser pipe. */
export const PROTOCOL_NAMESPACE = "pw:protocol";

/**
 * The declared setting: `1` keeps a failed test's protocol capture, `0` or
 * unset keeps none. Off by default because recording every message costs a
 * few percent of wall time on every run, passing ones included; the runs that
 * exist to explain a failure (the flake re-runs of the gate and of the hosted
 * nightly) declare it on.
 *
 * Outside the `HYLLA_` prefix: the product reads every `HYLLA_` variable as its
 * own configuration, and the gate's tooling sets this one for a run it starts.
 */
export const DECLARE_VAR = "E2E_PROTOCOL_CAPTURE";

/**
 * Set when a config armed the capture. Inherited with `DEBUG` by the workers
 * and by every process they start, so a config re-loaded in a worker arms
 * nothing twice and says nothing twice.
 */
export const ARMED_VAR = "E2E_PROTOCOL_CAPTURE_ARMED";

/** The line an armed run prints first, so a run's log says what it paid for. */
export const ARMED_LINE = `[hylla-e2e] PROTOCOL CAPTURE ARMED (${DECLARE_VAR}=1): every worker records Playwright's protocol log, and a failed test keeps it as pw-protocol.log beside its trace.`;

/** Whether `env` declares the capture on. Any value but `1`, `0`, empty or unset is refused. */
export function captureDeclared(env: NodeJS.ProcessEnv): boolean {
  const value = env[DECLARE_VAR];
  if (value === undefined || value === "" || value === "0") return false;
  if (value === "1") return true;
  throw new Error(
    `${DECLARE_VAR}=${JSON.stringify(value)}: declare 1 to keep a failed test's protocol capture, or 0 for none`,
  );
}

/** The file a failed test's capture is written to, and its attachment's name. */
export const CAPTURE_FILE = "pw-protocol.log";
export const CAPTURE_ATTACHMENT = "pw-protocol";

/**
 * The bound on one test's capture. The newest lines win: a failure is read
 * from what came just before it. One line keeps its head and tail, which hold
 * the method, the ids and where the message stops.
 */
export type CaptureBound = {
  readonly totalChars: number;
  readonly lineChars: number;
  readonly parseFailures: number;
  readonly edgeChars: number;
};

export const CAPTURE_BOUND: CaptureBound = {
  totalChars: 4 * 1024 * 1024,
  lineChars: 16 * 1024,
  parseFailures: 8,
  edgeChars: 1024,
};

function namespaces(debug: string | undefined): string[] {
  return (debug ?? "").split(/[\s,]+/).filter((n) => n !== "");
}

/**
 * Turns Playwright's protocol log on for the workers this config starts, which
 * read `DEBUG` once when they load. The runner has already loaded, so it logs
 * nothing. The person's own namespaces stay.
 */
export function armProtocolCapture(env: NodeJS.ProcessEnv): void {
  if (!namespaces(env.DEBUG).includes(PROTOCOL_NAMESPACE))
    env.DEBUG = [...namespaces(env.DEBUG), PROTOCOL_NAMESPACE].join(",");
  env[ARMED_VAR] = "1";
}

/**
 * What every config whose specs keep a capture calls: arms the capture when
 * `env` declares it, and says so once, in the process that armed it.
 */
export function armDeclaredCapture(
  env: NodeJS.ProcessEnv,
  say: (line: string) => void = console.log,
): boolean {
  if (!captureDeclared(env)) return false;
  if (env[ARMED_VAR] === "1") return true;
  armProtocolCapture(env);
  say(ARMED_LINE);
  return true;
}

/**
 * Why a worker's capture does not match its declaration, or undefined when it
 * does. A config that drops its arming call would otherwise run green with the
 * capture declared and nothing captured.
 */
export function armingProblem(env: NodeJS.ProcessEnv): string | undefined {
  const declared = captureDeclared(env);
  const armed = env[ARMED_VAR] === "1";
  if (declared && !armed)
    return `${DECLARE_VAR}=1 is declared, but this run's config never armed the capture: it must call armDeclaredCapture (tests/e2e-failure-evidence.ts)`;
  if (armed && !declared)
    return `${ARMED_VAR}=1 is set, but ${DECLARE_VAR} does not declare the capture: unset ${ARMED_VAR}, or declare ${DECLARE_VAR}=1`;
  if (armed && !namespaces(env.DEBUG).includes(PROTOCOL_NAMESPACE))
    return `the capture is armed, but DEBUG=${JSON.stringify(env.DEBUG ?? "")} does not name ${PROTOCOL_NAMESPACE}, so no line would reach it`;
  return undefined;
}

/** `text` whole when it fits in `max`, else its head and tail around a marker. */
export function clip(text: string, max: number): string {
  if (text.length <= max) return text;
  const half = Math.floor(max / 2);
  return `${text.slice(0, half)} <<< ${text.length - 2 * half} chars left out of the capture >>> ${text.slice(text.length - half)}`;
}

/** A debug line of the protocol namespace, with or without its colour codes. */
export function isProtocolLine(text: string): boolean {
  return text.slice(0, 80).includes(`${PROTOCOL_NAMESPACE} `);
}

/** What a capture shows of a parse failure no code caught. */
export function describeParseFailure(
  input: string,
  error: Error,
  edge: number = CAPTURE_BOUND.edgeChars,
): string {
  const bytes = Buffer.byteLength(input);
  return [
    `uncaught JSON.parse failure: ${error.name}: ${error.message}`,
    `length ${input.length} characters, ${bytes} bytes as UTF-8, ASCII only: ${bytes === input.length ? "yes" : "no"}`,
    `first ${edge}: ${input.slice(0, edge)}`,
    `last ${edge}: ${input.slice(-edge)}`,
    `stack: ${error.stack ?? "(none)"}`,
  ].join("\n");
}

/** One worker's capture: the protocol lines and parse failures of its current test. */
export class ProtocolCapture {
  private lines: string[] = [];
  private chars = 0;
  private dropped = 0;
  private failures: string[] = [];

  constructor(readonly bound: CaptureBound = CAPTURE_BOUND) {}

  /** Starts a new test's capture. */
  clear(): void {
    this.lines = [];
    this.chars = 0;
    this.dropped = 0;
    this.failures = [];
  }

  line(text: string): void {
    const kept = clip(text, this.bound.lineChars);
    this.lines.push(kept);
    this.chars += kept.length;
    while (this.chars > this.bound.totalChars && this.lines.length > 1) {
      this.chars -= this.lines.shift()?.length ?? 0;
      this.dropped += 1;
    }
  }

  parseFailure(input: string, error: Error): void {
    this.failures.push(
      describeParseFailure(input, error, this.bound.edgeChars),
    );
    if (this.failures.length > this.bound.parseFailures) this.failures.shift();
  }

  text(): string {
    const b = this.bound;
    return [
      `protocol capture: newest ${this.lines.length} lines; ${this.dropped} older lines dropped; ` +
        `bound ${b.totalChars} chars, ${b.lineChars} per line, ${b.parseFailures} parse failures`,
      ...this.failures.map((f) => `\n${f}\n`),
      ...this.lines,
      "",
    ].join("\n");
  }
}

/** The parts of a process a capture hooks, so a test can hand it its own. */
export type CaptureHost = {
  env: NodeJS.ProcessEnv;
  stderr: { write: (chunk: never, ...rest: never[]) => boolean };
  on(
    event: "uncaughtExceptionMonitor",
    listener: (error: Error) => void,
  ): unknown;
};

/**
 * In a worker the config armed: takes Playwright's protocol lines off stderr
 * into the capture, so a passing test prints and keeps none of them, and
 * records the input of a `JSON.parse` that failed and went uncaught — the cut
 * message itself, which the protocol log never shows because it is logged only
 * once it parses.
 *
 * `DEBUG` stays set: Playwright's logger reads it when it first loads, which in
 * a worker comes after the specs load.
 *
 * Throws when the worker's arming does not match its declaration
 * (`armingProblem`), so the specs that import it fail to load.
 */
export function installProtocolCapture(
  host: CaptureHost,
  json: { parse: typeof JSON.parse },
  capture: ProtocolCapture = new ProtocolCapture(),
): ProtocolCapture | undefined {
  const problem = armingProblem(host.env);
  if (problem !== undefined)
    throw new Error(`[hylla-e2e] protocol capture: ${problem}`);
  if (host.env[ARMED_VAR] !== "1") return undefined;

  const write = host.stderr.write.bind(host.stderr) as (
    chunk: unknown,
    ...rest: unknown[]
  ) => boolean;
  host.stderr.write = ((chunk: unknown, ...rest: unknown[]) => {
    if (typeof chunk === "string" && isProtocolLine(chunk)) {
      capture.line(chunk.trimEnd());
      const done = rest.find((r) => typeof r === "function");
      if (typeof done === "function") process.nextTick(done as () => void);
      return true;
    }
    return write(chunk, ...rest);
  }) as CaptureHost["stderr"]["write"];

  // Held only until the error is collected: an error some code catches is
  // never read here.
  const inputs = new WeakMap<Error, string>();
  const parse = json.parse;
  json.parse = function parseRecordingFailures(text, reviver) {
    try {
      return parse.call(JSON, text, reviver);
    } catch (error) {
      if (error instanceof SyntaxError && typeof text === "string")
        inputs.set(error, text);
      throw error;
    }
  } as typeof JSON.parse;
  host.on("uncaughtExceptionMonitor", (error) => {
    const input = inputs.get(error);
    if (input !== undefined) capture.parseFailure(input, error);
  });
  return capture;
}
