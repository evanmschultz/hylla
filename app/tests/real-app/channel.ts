import { type ChildProcess, spawn } from "node:child_process";

export interface ChannelEvent {
  content: string;
  meta: Record<string, string>;
}

/** The native and simulator checks observe the same recipient protocol. */
export class Channel {
  readonly events: ChannelEvent[] = [];
  private readonly replies = new Map<number, Record<string, unknown>>();
  private nextId = 1;
  private readonly child: ChildProcess;

  private constructor(child: ChildProcess) {
    this.child = child;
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
        const msg = JSON.parse(line) as {
          id?: number;
          method?: string;
          params?: ChannelEvent;
        };
        if (msg.method === "notifications/claude/channel" && msg.params)
          this.events.push(msg.params);
        else if (typeof msg.id === "number") this.replies.set(msg.id, msg);
      }
    });
  }

  static async start(
    name: string,
    cli: string,
    env: NodeJS.ProcessEnv,
    cwd: string,
  ): Promise<Channel> {
    const child = spawn(cli, ["serve", "--board-channel", name], {
      env,
      cwd,
      stdio: ["pipe", "pipe", "inherit"],
    });
    let failure: Error | undefined;
    child.on("error", (error) => {
      failure = error;
    });
    const channel = new Channel(child);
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
        if (failure) throw failure;
        if (child.exitCode !== null || child.signalCode !== null)
          throw new Error(
            `recipient exited before initialize: ${child.exitCode ?? child.signalCode}`,
          );
        if (Date.now() > deadline)
          throw new Error("initialize: no reply in 60s");
        await new Promise((resolve) => setTimeout(resolve, 50));
      }
      const reply = channel.replies.get(id);
      if (reply?.error)
        throw new Error(`initialize: ${JSON.stringify(reply.error)}`);
      channel.send({ jsonrpc: "2.0", method: "notifications/initialized" });
      return channel;
    } catch (error) {
      channel.stop();
      throw error;
    }
  }

  private send(msg: unknown): void {
    this.child.stdin?.write(`${JSON.stringify(msg)}\n`);
  }

  about(cardKey: string): ChannelEvent[] {
    return this.events.filter((event) => event.meta.card_id === cardKey);
  }

  stop(): void {
    this.child.stdin?.end();
    this.child.kill();
  }
}
