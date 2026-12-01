import { describe, expect, it } from "vitest";
import {
  type FlowPick,
  type FlowPickEvent,
  flowPickStep,
  keepFlowPick,
  NO_PICK,
} from "./flowPick";

/** a and b are one chain; c is a chain of its own. */
const CHAINS: Record<string, readonly string[]> = {
  a: ["a", "b"],
  b: ["a", "b"],
  c: ["c"],
};

/** What a person does, in the surface's own calls; a double click is its first click, then the double click. */
type Act =
  | `click ${string}`
  | `double ${string}`
  | `enter ${string}`
  | `p ${string}`
  | "unpin"
  | "escape"
  | "background";

function run(acts: readonly Act[]) {
  let pick: FlowPick = NO_PICK;
  const opened: string[] = [];
  for (const act of acts) {
    const [verb, id = ""] = act.split(" ");
    const focus = pick.pinned ?? pick.selected;
    const lit = focus === null ? null : new Set(CHAINS[focus]);
    const event: FlowPickEvent =
      verb === "click"
        ? { kind: "click", id, lit }
        : verb === "double"
          ? { kind: "double", id }
          : verb === "enter"
            ? { kind: "enter", id }
            : verb === "p"
              ? { kind: "pin", id }
              : { kind: verb as "unpin" | "escape" | "background" };
    const step = flowPickStep(pick, event);
    pick = step.pick;
    if (step.open !== null) opened.push(step.open);
  }
  return { selected: pick.selected, pinned: pick.pinned, opened };
}

describe("flowPickStep", () => {
  it("answers each click and key as the ruling says", () => {
    const cases: {
      name: string;
      acts: Act[];
      selected: string | null;
      pinned: string | null;
      opened?: string[];
    }[] = [
      {
        name: "a first click selects",
        acts: ["click a"],
        selected: "a",
        pinned: null,
      },
      {
        name: "a second click pins",
        acts: ["click a", "click a"],
        selected: "a",
        pinned: "a",
      },
      {
        name: "a third click keeps the pin",
        acts: ["click a", "click a", "click a"],
        selected: "a",
        pinned: "a",
      },
      {
        name: "a click on another card selects it",
        acts: ["click a", "click c"],
        selected: "c",
        pinned: null,
      },
      {
        name: "pinned, a click on another card of the chain pins it",
        acts: ["click a", "click a", "click b"],
        selected: "b",
        pinned: "b",
      },
      {
        name: "pinned, a click outside the chain selects and keeps the pin",
        acts: ["click a", "click a", "click c"],
        selected: "c",
        pinned: "a",
      },
      {
        name: "pinned, a second click outside the chain pins that card",
        acts: ["click a", "click a", "click c", "click c"],
        selected: "c",
        pinned: "c",
      },
      {
        name: "Esc with no pin clears the selection",
        acts: ["click a", "escape"],
        selected: null,
        pinned: null,
      },
      {
        name: "a background click clears the selection",
        acts: ["click a", "background"],
        selected: null,
        pinned: null,
      },
      {
        name: "a background click keeps the pin and selects it again",
        acts: ["click a", "click a", "click c", "background"],
        selected: "a",
        pinned: "a",
      },
      {
        name: "Esc keeps the pin and selects it again",
        acts: ["click a", "click a", "click c", "escape"],
        selected: "a",
        pinned: "a",
      },
      {
        name: "the surface's unpin drops the pin and keeps the selection",
        acts: ["click a", "click a", "unpin"],
        selected: "a",
        pinned: null,
      },
      {
        name: "P pins the selected card",
        acts: ["click a", "p a"],
        selected: "a",
        pinned: "a",
      },
      {
        name: "P again unpins it",
        acts: ["click a", "p a", "p a"],
        selected: "a",
        pinned: null,
      },
      {
        name: "P on another card moves the pin there",
        acts: ["click a", "p a", "p c"],
        selected: "c",
        pinned: "c",
      },
      {
        name: "Enter goes in and changes nothing",
        acts: ["click a", "enter a"],
        selected: "a",
        pinned: null,
        opened: ["a"],
      },
      {
        name: "Enter on a pinned card keeps the pin",
        acts: ["click a", "click a", "enter a"],
        selected: "a",
        pinned: "a",
        opened: ["a"],
      },
      {
        name: "a double click on a card not selected goes in",
        acts: ["click c", "double c"],
        selected: "c",
        pinned: null,
        opened: ["c"],
      },
      {
        name: "a double click on the selected card goes in and takes back the pin its click made",
        acts: ["click a", "click a", "double a"],
        selected: "a",
        pinned: null,
        opened: ["a"],
      },
      {
        name: "a double click on the pinned card leaves that older pin",
        acts: ["click a", "click a", "click a", "double a"],
        selected: "a",
        pinned: "a",
        opened: ["a"],
      },
      {
        name: "a double click on another card of the pinned chain puts the older pin back",
        acts: ["click a", "click a", "click b", "double b"],
        selected: "b",
        pinned: "a",
        opened: ["b"],
      },
      {
        name: "a double click outside the pinned chain leaves the pin",
        acts: ["click a", "click a", "click c", "double c"],
        selected: "c",
        pinned: "a",
        opened: ["c"],
      },
      {
        name: "a pin made by P is no double click's to take back",
        acts: ["click a", "p a", "click a", "double a"],
        selected: "a",
        pinned: "a",
        opened: ["a"],
      },
    ];
    for (const c of cases) {
      expect(run(c.acts), c.name).toEqual({
        selected: c.selected,
        pinned: c.pinned,
        opened: c.opened ?? [],
      });
    }
  });
});

describe("keepFlowPick", () => {
  it("keeps what a new graph still holds, and lets go of the rest", () => {
    const pick = (
      selected: string | null,
      pinned: string | null,
    ): FlowPick => ({
      selected,
      pinned,
      undo: null,
    });
    const cases: {
      name: string;
      was: FlowPick;
      holds: string[];
      focus: string | null;
      now: FlowPick;
    }[] = [
      {
        name: "both still held",
        was: pick("b", "a"),
        holds: ["a", "b"],
        focus: null,
        now: pick("b", "a"),
      },
      {
        name: "the selected card gone, the pin selected",
        was: pick("b", "a"),
        holds: ["a"],
        focus: null,
        now: pick("a", "a"),
      },
      {
        name: "the pin gone, the selection kept",
        was: pick("b", "a"),
        holds: ["b"],
        focus: null,
        now: pick("b", null),
      },
      {
        name: "both gone, the focus selected",
        was: pick("b", "a"),
        holds: ["c"],
        focus: "c",
        now: pick("c", null),
      },
      {
        name: "nothing picked, the focus selected",
        was: NO_PICK,
        holds: ["c"],
        focus: "c",
        now: pick("c", null),
      },
      {
        name: "nothing picked and no focus",
        was: NO_PICK,
        holds: ["c"],
        focus: null,
        now: NO_PICK,
      },
    ];
    for (const c of cases) {
      expect(
        keepFlowPick(c.was, (id) => c.holds.includes(id), c.focus),
        c.name,
      ).toEqual(c.now);
    }
  });
});
