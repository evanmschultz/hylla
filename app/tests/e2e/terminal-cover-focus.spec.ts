import { answerCommands } from "./a11y-ipc";
import { pressTab } from "./focus-tab";
import { expect, test } from "./strict-page";
import {
  GRAPH_ROUTES,
  installTauriShellBridge,
  KANBAN_ROUTES,
} from "./tauri-shell-bridge";

/**
 * A terminal whose shell could not be read is covered, and its one way on,
 * Try again, is reached from the keyboard and SEEN there: a focused page, Tab
 * by Tab, until the cover's button has focus, then `:focus-visible` and a
 * drawn indicator. The real-app tier cannot see the ring: its app runs parked
 * and its page never has focus.
 *
 * WHAT THIS MAY CLAIM: how the cover renders and takes focus. The words a
 * failed reattach chooses, and that no second shell starts, are proven by the
 * vitest suite and the real-app spec `tests/real-app/terminal-stall.test.ts`.
 */

const BACKEND = process.env.HYLLA_FE_API_ADDR ?? "127.0.0.1:4952";
const FIRST_SCREEN = "/?artifact_id=hylla-fixture/e2e-seed&branch=main";
const SHOT = process.env.HYLLA_E2E_SHOT_DIR;
/** `PTY_LOST_EVENT` in `src/modules/terminal/lib/useTerminalSession.ts`. */
const PTY_LOST = "hylla:pty-lost";

test.skip(
  ({ browserName, viewport }) =>
    browserName !== "webkit" ||
    (viewport?.width !== 1280 && viewport?.width !== 375),
  "WebKit, at desktop and phone width",
);

/** Each cover a lost shell brings: what the desktop says, and the way on. */
const COVERS = [
  {
    kind: "unread",
    // Whether the shell runs could not be read: it may still run.
    lost: { message: "the terminal service did not answer", unchecked: true },
    action: "Try again",
  },
  {
    kind: "ended",
    // The terminal service stopped, so the shell went with it.
    lost: { message: "the terminal service stopped", stopped: true },
    action: "Start a new shell",
  },
] as const;

for (const { kind, lost, action } of COVERS)
  test(`a covered terminal's ${action} is reached by Tab and shows its focus (${kind})`, async ({
    page,
  }, info) => {
    test.setTimeout(120_000);
    await installTauriShellBridge(page, BACKEND, {
      ...KANBAN_ROUTES,
      ...GRAPH_ROUTES,
    });
    // The first terminal's shell is pty 41, so the desktop's word about it
    // reaches a pane. Read again, the computer says it still runs, and it
    // is taken back.
    await answerCommands(page, {
      pty_open: 41,
      pty_shells_read: { live: [41], closed: [], ended: "restart" },
      pty_reattach: {
        cols: 80,
        rows: 24,
        replayed: "full",
        replayBytes: 0,
        exited: null,
        lost: null,
        sizes: [],
      },
    });
    // Which callback each event's listen handed the desktop, so the test can
    // speak as the desktop does.
    await page.addInitScript(() => {
      const w = window as unknown as {
        __TAURI_INTERNALS__: {
          invoke: (cmd: string, args?: Record<string, unknown>) => unknown;
        };
        __e2eHeard: Record<string, number[]>;
      };
      w.__e2eHeard = {};
      const inner = w.__TAURI_INTERNALS__.invoke;
      w.__TAURI_INTERNALS__.invoke = (cmd, args) => {
        if (cmd === "plugin:event|listen") {
          const event = String(args?.event);
          w.__e2eHeard[event] = [
            ...(w.__e2eHeard[event] ?? []),
            Number(args?.handler),
          ];
        }
        return inner(cmd, args);
      };
    });
    await page.goto(FIRST_SCREEN);
    await expect
      .poll(() =>
        page.evaluate(
          (event) =>
            (window as unknown as { __e2eHeard: Record<string, number[]> })
              .__e2eHeard[event]?.length ?? 0,
          PTY_LOST,
        ),
      )
      .toBeGreaterThan(0);

    // The desktop's word about pty 41's shell.
    await page.evaluate(
      ([event, said]) => {
        const w = window as unknown as {
          __e2eHeard: Record<string, number[]>;
          __TAURI_INTERNALS__: {
            runCallback: (id: number, data: unknown) => void;
          };
        };
        for (const id of w.__e2eHeard[event])
          w.__TAURI_INTERNALS__.runCallback(id, {
            event,
            id,
            payload: { id: 41, ...said },
          });
      },
      [PTY_LOST, lost] as const,
    );
    // The first screen opens on Welcome; the person goes to the terminal's tab.
    await page
      .getByRole("group", { name: "Open tabs" })
      .getByRole("button", { name: "shell", exact: true })
      .click();
    const cover = page.getByTestId("shell-ended");
    await expect(cover).toBeVisible();
    await expect(cover).toHaveAttribute("data-ended", kind);
    const tryAgain = cover.getByRole("button", { name: action });
    await expect(tryAgain).toBeVisible();

    // What the button paints with no focus: the ring must differ from it.
    const unfocused = await tryAgain.evaluate(
      (b) => getComputedStyle(b).boxShadow,
    );
    // From the top of the page, Tab by Tab, as a person without a pointer.
    await page.evaluate(() => (document.activeElement as HTMLElement)?.blur());
    let reached = false;
    const stops: string[] = [];
    for (let i = 0; i < 80 && !reached; i += 1) {
      await pressTab(page);
      reached = await tryAgain.evaluate((b) => document.activeElement === b);
      stops.push(
        await page.evaluate(() => {
          const a = document.activeElement as HTMLElement | null;
          if (!a) return "none";
          const name = a.getAttribute("aria-label") ?? a.textContent ?? "";
          return `${a.tagName.toLowerCase()}.${String(a.className).split(" ")[0]} "${name.trim().slice(0, 30)}"`;
        }),
      );
    }
    expect(
      reached,
      `Tab never reached ${action}; stops: ${JSON.stringify(stops.slice(0, 40))}`,
    ).toBe(true);
    const ring = await tryAgain.evaluate((b) => ({
      pageFocused: document.hasFocus(),
      visible: b.matches(":focus-visible"),
      shadow: getComputedStyle(b).boxShadow,
    }));
    const seen = JSON.stringify({ ...ring, unfocused });
    expect(ring.pageFocused, seen).toBe(true);
    expect(ring.visible, seen).toBe(true);
    expect(ring.shadow, seen).not.toBe("none");
    expect(ring.shadow, seen).not.toBe(unfocused);
    if (SHOT)
      await page.screenshot({
        path: `${SHOT}/terminal-cover-focus-${kind}-${info.project.name}.png`,
      });

    // Pressed from the keyboard: the button may go disabled, then the cover
    // goes as the shell comes back, and typing goes on in the terminal.
    await page.keyboard.press("Enter");
    await expect(cover).toBeHidden();
    await expect
      .poll(() =>
        page.evaluate(() => {
          const a = document.activeElement;
          return a?.closest(".xterm")
            ? "terminal"
            : String(a?.outerHTML).slice(0, 80);
        }),
      )
      .toBe("terminal");
  });
