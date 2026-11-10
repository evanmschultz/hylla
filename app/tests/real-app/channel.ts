import { type ChildProcess, spawn } from "node:child_process";

export interface ChannelEvent {
  content: string;
  meta: Record<string, string>;
}

export interface ChannelClosed {
  code: number | null;
  signal: NodeJS.Signals | null;
  error?: Error;
}

const object = (value: unknown): value is Record<string, unknown> =>
  value !== null && typeof value === "object" && !Array.isArray(value);

/** The native and simulator checks observe the same recipient protocol. */
export class Channel {
  readonly events: ChannelEvent[] = [];
  readonly closed: Promise<ChannelClosed>;
  private readonly replies = new Map<number, Record<string, unknown>>();
  private nextId = 1;
  private failure?: Error;
  private stopping = false;
  private didClose = false;
  private stopPromise?: Promise<void>;
  private readonly child: ChildProcess;

  // simulator-recipient.py runs this file through plain node, whose type
  // stripping refuses a parameter property.
  private constructor(child: ChildProcess) {
    this.child = child;
    this.closed = new Promise((resolve) => {
      child.on("error", (error) => this.fail(error));
      child.stdin?.on("error", (error) => this.fail(error));
      child.stdout?.on("error", (error) => this.fail(error));
      child.on("exit", (code, signal) => {
        if (!this.stopping || code !== 0 || signal !== null)
          this.fail(new Error(`recipient exited: ${code ?? signal}`));
      });
      child.on("close", (code, signal) => {
        this.didClose = true;
        if (!this.stopping || code !== 0 || signal !== null)
          this.fail(new Error(`recipient closed: ${code ?? signal}`));
        resolve({ code, signal, error: this.failure });
      });
    });
    let buffered = "";
    child.stdout?.setEncoding("utf8");
    child.stdout?.on("data", (chunk: string) => {
      buffered += chunk;
      for (
        let nl = buffered.indexOf("\n");
        nl >= 0;
        nl = buffered.indexOf("\n")
      ) {
        const line = buffered.slice(0, nl);
        buffered = buffered.slice(nl + 1);
        if (!line.startsWith("{")) continue;
        try {
          this.receive(JSON.parse(line));
        } catch (error) {
          this.fail(error instanceof Error ? error : new Error(String(error)));
        }
      }
    });
    child.stdout?.on("end", () => {
      if (buffered.trim().startsWith("{"))
        this.fail(new Error("recipient protocol: incomplete JSON line"));
      if (!this.stopping)
        this.fail(new Error("recipient stdout ended unexpectedly"));
    });
  }

  private fail(error: Error): void {
    this.failure ??= error;
    // EOF lets the real server finish its own cleanup without a signal.
    this.child.stdin?.end();
  }

  private receive(msg: unknown): void {
    if (!object(msg) || msg.jsonrpc !== "2.0")
      throw new Error("recipient protocol: invalid JSON-RPC message");
    if (msg.method === "notifications/claude/channel") {
      const event = msg.params;
      if (
        !object(event) ||
        typeof event.content !== "string" ||
        !object(event.meta) ||
        Object.values(event.meta).some((value) => typeof value !== "string")
      )
        throw new Error("recipient protocol: invalid channel event");
      this.events.push(event as unknown as ChannelEvent);
    } else if (typeof msg.id === "number" && msg.method === undefined) {
      this.replies.set(msg.id, msg);
    }
  }

  static async start(
    name: string,
    cli: string,
    env: NodeJS.ProcessEnv,
    cwd: string,
  ): Promise<Channel> {
    const channel = new Channel(
      spawn(cli, ["serve", "--board-channel", name], {
        env,
        cwd,
        stdio: ["pipe", "pipe", "inherit"],
      }),
    );
    try {
      const id = channel.nextId++;
      channel.send({
        jsonrpc: "2.0",
        id,
        method: "initialize",
        params: {
          protocolVersion: "2025-11-25",
          capabilities: {},
          clientInfo: { name: "realapp-atpicker", version: "0.1.0" },
        },
      });
      const deadline = Date.now() + 60_000;
      while (!channel.replies.has(id)) {
        channel.assertRunning();
        if (Date.now() >= deadline)
          throw new Error("initialize: no reply in 60s");
        await new Promise((resolve) => setTimeout(resolve, 20));
      }
      channel.assertRunning();
      const reply = channel.replies.get(id);
      if (reply && "error" in reply)
        throw new Error(`initialize: ${JSON.stringify(reply.error)}`);
      const result = reply?.result;
      if (
        !object(result) ||
        typeof result.protocolVersion !== "string" ||
        !object(result.capabilities) ||
        !object(result.serverInfo)
      )
        throw new Error("initialize: invalid result");
      channel.send({ jsonrpc: "2.0", method: "notifications/initialized" });
      return channel;
    } catch (error) {
      channel.fail(error instanceof Error ? error : new Error(String(error)));
      await channel.stop();
      throw error;
    }
  }

  assertRunning(): void {
    if (this.failure) throw this.failure;
    if (
      this.didClose ||
      this.child.exitCode !== null ||
      this.child.signalCode !== null
    )
      throw new Error(
        `recipient exited: ${this.child.exitCode ?? this.child.signalCode}`,
      );
    if (this.stopping) throw new Error("recipient is stopping");
  }

  private send(msg: unknown): void {
    this.assertRunning();
    if (
      !this.child.stdin ||
      this.child.stdin.destroyed ||
      this.child.stdin.writableEnded
    )
      throw new Error("recipient stdin is closed");
    this.child.stdin.write(`${JSON.stringify(msg)}\n`, (error) => {
      if (error) this.fail(error);
    });
  }

  about(cardKey: string): ChannelEvent[] {
    this.assertRunning();
    return this.events.filter((event) => event.meta.card_id === cardKey);
  }

  stop(): Promise<void> {
    if (this.stopPromise) return this.stopPromise;
    this.stopping = true;
    this.child.stdin?.end();
    this.stopPromise = (async () => {
      let timer: ReturnType<typeof setTimeout> | undefined;
      try {
        const outcome = await Promise.race([
          this.closed,
          new Promise<never>((_, reject) => {
            timer = setTimeout(
              () =>
                reject(
                  new Error(
                    `recipient exit-unconfirmed after 5s; PID ${this.child.pid ?? "unavailable"}`,
                    { cause: this.failure },
                  ),
                ),
              5_000,
            );
          }),
        ]);
        if (outcome.error) throw outcome.error;
      } finally {
        clearTimeout(timer);
      }
    })();
    return this.stopPromise;
  }
}
