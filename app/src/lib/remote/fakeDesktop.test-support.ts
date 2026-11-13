/**
 * The desktop's `/rpc` as the phone sees it through its native sealed link:
 * every frame the webview hands `link_send` is decoded and answered by id.
 * The link's native commands are the boundary (`FakeNativeLink`); what answers
 * behind it is the desktop. Its frames are pinned to the desktop's codec by
 * `rpc-vectors.json`, which both sides test against, and its answers are held to
 * the real desktop's by `desktopContract.test.ts`, whose gated twin runs the same
 * calls against the real `/rpc` (`app/src-tauri/src/modules/remote/link_contract.rs`).
 */

import { DraftBoard } from "@/features/kanban/boardDraft.test-support";
import { FakeNativeLink } from "./nativeLinkFake.test-support";
import {
  type DesktopFrame,
  decodePhoneFrame,
  encodeDesktopFrame,
  type PhoneFrame,
} from "./rpcFrames";

export type FakeSession = {
  id: number;
  cols: number;
  rows: number;
  shell_pid: number;
};

export class FakeDesktop {
  readonly link = new FakeNativeLink();
  /** Every frame the phone put on the link, answered or not, oldest first. */
  readonly calls: PhoneFrame[] = [];
  /** A link that looks up and answers nothing, as a suspended one does. */
  silent = false;
  /**
   * What `remote_sessions` reports. Empty by default, so only a spec that is
   * about mirroring pays for a desktop terminal to mirror.
   */
  sessions: FakeSession[] = [];
  /**
   * The id `pty_open` gives the terminal the phone starts, which is then
   * listed as every terminal is; null refuses it, so only a spec about
   * starting a terminal pays for one.
   */
  ownShell: number | null = null;
  /** The shell `pty_open` answers it runs. */
  ownShellPid = 7_000;
  /** Terminals this connection attached: the only ones it types into. */
  private readonly attached = new Set<number>();
  /** Terminals this desktop no longer has, as a restart leaves them. */
  readonly goneShells = new Set<number>();
  /** The phone's listeners this desktop holds, by the id it handed out. */
  readonly listeners = new Map<number, string>();
  /** The phone's callback each listener calls, by the same id. */
  private readonly handlers = new Map<number, number>();
  private nextListener = 1;
  /**
   * The number the desktop gives this phone's connection, which an attach
   * answers so the phone can tell its own hold from the other end's.
   */
  connection = 1;
  /**
   * The bell's kept notices, as `hylla_bell_list` answers them. Read and clear
   * pass over an id already read or gone, as `notices_read` and
   * `notices_clear` in `crates/hylla-work/src/notice.rs` do; the real
   * commands over `/rpc` are proven in `src-tauri/src/modules/remote/rpc.rs`.
   */
  bell: Record<string, unknown>[] = [];
  /** The person's comment and answer drafts, empty at first. */
  readonly drafts = new DraftBoard();
  /**
   * When set, `hylla_bell_list` refuses with these words, as `list` in
   * `src-tauri/src/bell.rs` does when `work.db` cannot be read.
   */
  bellListRefusal: string | null = null;
  /**
   * Calls that belong to the link itself (`rpc_split_accept`), kept apart
   * from `calls` so a spec about commands sees only commands.
   */
  readonly linkCalls: PhoneFrame[] = [];
  /** The part size `rpc_split_accept` answers, as `phone_link.json` ships it. */
  partBytes = 262_144;
  /** What `rpc_routes` lists for this phone; empty keeps its pin as it is. */
  routes: string[] = [];
  /** What `pty_sessions` reports (`TerminalSession` rows); null refuses it. */
  ptySessions: Record<string, unknown>[] | null = null;
  /** The computer's own name, as `desktop_name` answers it. */
  name: string | null = null;
  /**
   * When set, `desktop_name` is not answered until {@link sayName}: a computer
   * slow to say its name, as one busy at launch is.
   */
  holdName = false;
  private heldName: (() => void) | null = null;
  /**
   * The board's reads, when a spec is about them: the answer to a command,
   * or `undefined` for one this does not answer. Null refuses them all.
   */
  board: ((cmd: string, args: Record<string, unknown>) => unknown) | null =
    null;

  /** Answers the `desktop_name` held by {@link holdName}. */
  sayName(): void {
    const answer = this.heldName;
    this.heldName = null;
    this.holdName = false;
    answer?.();
  }

  /**
   * Commands not answered until {@link release}: a reply that comes after
   * the screen has drawn, so a spec can see what the screen drew without it.
   */
  readonly holds = new Set<string>();
  private readonly heldReplies = new Map<string, (() => void)[]>();

  /**
   * Says `event` to every listener the phone holds for it, as the desktop's
   * `emit` reaches a listening phone (`events.rs`).
   */
  emit(event: string, payload: unknown): void {
    for (const [id, heard] of this.listeners) {
      const handler = this.handlers.get(id);
      if (heard !== event || handler === undefined) continue;
      const frame = encodeDesktopFrame(
        { kind: "EVENT", handler, event, id, payload },
        this.link.maxFrame,
      );
      if (this.link.live) this.link.deliver(frame);
    }
  }

  /** Stops holding `cmd` and answers every call to it held so far. */
  release(cmd: string): void {
    this.holds.delete(cmd);
    const replies = this.heldReplies.get(cmd) ?? [];
    this.heldReplies.delete(cmd);
    for (const reply of replies) reply();
  }

  constructor() {
    this.link.onSend = (frame) => {
      const call = decodePhoneFrame(frame, this.link.maxFrame);
      const own = call.cmd === "rpc_split_accept" || call.cmd === "rpc_routes";
      (own ? this.linkCalls : this.calls).push(call);
      if (this.silent) return;
      if (this.holds.has(call.cmd)) {
        const reply = encodeDesktopFrame(this.answer(call), this.link.maxFrame);
        const replies = this.heldReplies.get(call.cmd) ?? [];
        replies.push(() => {
          if (this.link.live) this.link.deliver(reply);
        });
        this.heldReplies.set(call.cmd, replies);
        return;
      }
      if (call.cmd === "desktop_name" && this.holdName) {
        const reply = encodeDesktopFrame(this.answer(call), this.link.maxFrame);
        this.heldName = () => {
          if (this.link.live) this.link.deliver(reply);
        };
        return;
      }
      // `register_parts` and `register_routes` in
      // `src-tauri/src/modules/remote/rpc.rs`. This fake's answers are all
      // small, so none is ever split.
      const answer: DesktopFrame =
        call.cmd === "rpc_split_accept"
          ? {
              kind: "OK_JSON",
              id: call.id,
              value: {
                part_bytes: this.partBytes,
                max_frame: this.link.maxFrame,
              },
            }
          : call.cmd === "rpc_routes"
            ? { kind: "OK_JSON", id: call.id, value: { addrs: this.routes } }
            : this.answer(call);
      const reply = encodeDesktopFrame(answer, this.link.maxFrame);
      queueMicrotask(() => {
        if (this.link.live) this.link.deliver(reply);
      });
    };
  }

  /** Every command the phone put on the link, oldest first. */
  get asked(): string[] {
    return this.calls.map((c) => c.cmd);
  }

  /** Every JSON call's arguments, in the order sent. */
  get args(): [string, unknown][] {
    return this.calls.flatMap((c): [string, unknown][] =>
      c.kind === "CALL" ? [[c.cmd, c.args]] : [],
    );
  }

  /** Every `link_open`, answered or refused. */
  get dials(): number {
    return this.link.calls.filter((c) => c === "link_open").length;
  }

  private answer(call: PhoneFrame): DesktopFrame {
    const { id } = call;
    switch (call.cmd) {
      // `desktop_name` in `src-tauri/src/lib.rs`; unset, refused as an older
      // computer's command list refuses it.
      case "desktop_name":
        if (this.name === null) break;
        return { kind: "OK_JSON", id, value: this.name };
      case "get_launch_dir":
        return { kind: "OK_JSON", id, value: "/work" };
      // `listen` and `unlisten` in `src-tauri/src/modules/remote/rpc/events.rs`.
      case "plugin:event|listen": {
        if (call.kind !== "CALL") break;
        const listener = this.nextListener++;
        this.listeners.set(listener, String(call.args.event));
        this.handlers.set(listener, Number(call.args.handler));
        return { kind: "OK_JSON", id, value: listener };
      }
      case "plugin:event|unlisten": {
        if (call.kind !== "CALL") break;
        const listener = Number(call.args.eventId);
        const event = this.listeners.get(listener);
        if (event === undefined) {
          return {
            kind: "ERR",
            id,
            message: `event id ${listener} is not a listener this connection holds`,
          };
        }
        if (event !== call.args.event) {
          return {
            kind: "ERR",
            id,
            message: `event id ${listener} listens to ${JSON.stringify(event)}, not ${JSON.stringify(call.args.event)}`,
          };
        }
        this.listeners.delete(listener);
        this.handlers.delete(listener);
        return { kind: "OK_JSON", id, value: null };
      }
      case "remote_sessions":
        return { kind: "OK_JSON", id, value: this.sessions };
      // `pty_sessions` in `src-tauri/src/modules/pty/mod.rs`: the terminal
      // service's names. Unset, refused, so only a spec about names pays.
      case "pty_sessions":
        if (this.ptySessions === null) break;
        return { kind: "OK_JSON", id, value: this.ptySessions };
      // `src-tauri/src/bell.rs`.
      case "hylla_bell_list":
        if (this.bellListRefusal !== null) {
          return { kind: "ERR", id, message: this.bellListRefusal };
        }
        return {
          kind: "OK_JSON",
          id,
          value: this.bell.map((n) => ({ ...n })),
        };
      case "hylla_bell_read":
      case "hylla_bell_clear": {
        if (call.kind !== "CALL") break;
        const ids = new Set(call.args.ids as string[]);
        const hit = this.bell.filter(
          (n) =>
            ids.has(String(n.id)) &&
            (call.cmd === "hylla_bell_clear" || n.read !== true),
        );
        if (call.cmd === "hylla_bell_read") {
          for (const n of hit) n.read = true;
        } else {
          this.bell = this.bell.filter((n) => !hit.includes(n));
        }
        return { kind: "OK_JSON", id, value: hit.length };
      }
      // `cmd_push.rs`: the desktop keeps the token and answers nothing more.
      case "phone_push_register":
        return { kind: "OK_JSON", id, value: null };
      // The person's drafts, kept as `hylla_work` keeps them (`DraftBoard`).
      case "hylla_draft_get":
      case "hylla_draft_save":
      case "hylla_draft_clear": {
        if (call.kind !== "CALL") break;
        const answer = this.drafts.answers()[call.cmd];
        return {
          kind: "OK_JSON",
          id,
          value: answer?.(call.args as Record<string, unknown>) ?? null,
        };
      }
      case "remote_pty_attach": {
        if (call.kind !== "CALL") break;
        const pty = Number(call.args.id);
        const session = this.sessions.find((s) => s.id === pty);
        // The session's size, the declared resend bound and the connection's
        // number, as `attach` in `src-tauri/src/modules/remote/rpc/pty.rs`
        // answers; a terminal it does not list is refused in its words.
        if (session !== undefined) this.attached.add(pty);
        return session === undefined
          ? {
              kind: "ERR",
              id,
              message: `remote_pty_attach: pty ${pty} is not a shared live desktop session`,
            }
          : {
              kind: "OK_JSON",
              id,
              value: {
                cols: session.cols,
                rows: session.rows,
                typingWaitLimitMs: 10_000,
                connection: this.connection,
              },
            };
      }
      // `open` in `src-tauri/src/modules/remote/rpc/pty.rs`: a desktop
      // terminal, listed from then on as every terminal is.
      case "pty_open": {
        if (this.ownShell === null || call.kind !== "CALL") break;
        const started = {
          id: this.ownShell,
          cols: Number(call.args.cols),
          rows: Number(call.args.rows),
          shell_pid: this.ownShellPid,
        };
        this.sessions = [
          ...this.sessions.filter((s) => s.id !== started.id),
          started,
        ];
        return {
          kind: "OK_JSON",
          id,
          value: { id: started.id, shellPid: started.shell_pid },
        };
      }
      case "pty_resize": {
        if (this.ownShell === null || call.kind !== "CALL") break;
        const refused = this.unattached("pty_resize", Number(call.args.id));
        return refused === null
          ? { kind: "OK_JSON", id, value: null }
          : { kind: "ERR", id, message: refused };
      }
      // A close of a terminal already gone answers Ok, as `remote_close` does.
      case "pty_close":
        if (this.ownShell === null) break;
        return { kind: "OK_JSON", id, value: null };
      case "pty_write": {
        if (this.ownShell === null || call.kind !== "CALL_RAW") break;
        const pty = Number(call.headers.find(([k]) => k === "x-pty-id")?.[1]);
        const refused = this.unattached("pty_write", pty);
        return refused === null
          ? { kind: "OK_JSON", id, value: null }
          : { kind: "ERR", id, message: refused };
      }
    }
    if (this.board !== null && call.kind === "CALL") {
      const value = this.board(call.cmd, call.args);
      if (value !== undefined) return { kind: "OK_JSON", id, value };
    }
    // The refusal of a command the phone may not start, as the desktop words it.
    return {
      kind: "ERR",
      id,
      message: `"${call.cmd}" is not declared in Settings > Pairing > What the phone may start`,
    };
  }

  /**
   * Why `cmd` on `pty` is refused, as `unattached` and `gone` in
   * `src-tauri/src/modules/pty/mod.rs` word it; null when this connection
   * attached it.
   */
  private unattached(cmd: string, pty: number): string | null {
    if (this.goneShells.has(pty) || !this.sessions.some((s) => s.id === pty)) {
      return `pty-gone: ${cmd}: terminal ${pty} is gone; the desktop no longer has it`;
    }
    if (this.attached.has(pty)) return null;
    return `${cmd}: terminal ${pty} is not attached on this link; a phone reaches a terminal by attaching it`;
  }
}
