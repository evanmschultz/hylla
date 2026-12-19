import { describe, expect, it } from "vitest";
import {
  type BoardNames,
  boardNamesOf,
  cardRecipients,
  commentStartRecipients,
  currentName,
  DELIVERY_LINE,
  DELIVERY_WORDS,
  defaultRecipients,
  deliveryGroups,
  deliveryOf,
  keptOnCard,
  lastRecipientsChange,
  nextAfterSend,
  receiptAt,
  recipientChoices,
  replyRecipients,
  respondAllDiffers,
  respondAllTo,
  respondTo,
  unreceived,
} from "./recipients";

const ME = "developer";

/** A board whose only names are its declared defaults. */
const only = (defaults: string[]): BoardNames => ({
  defaults,
  participants: [],
  aliases: {},
});

/** A board where orch, planner and valv have each bound a name. */
const BOARD: BoardNames = {
  defaults: ["orchestrator"],
  participants: ["orch", "planner", "valv", ME],
  aliases: { orchestrator: "orch", "hylla-main": "orch" },
};

describe("who a reply on a card starts addressed to (card 98ade94c item 4)", () => {
  const card = (to: string[] | undefined) =>
    ({
      id: "card",
      author: "planner",
      body: "",
      ...(to === undefined ? {} : { to }),
      comments: [],
    }) as unknown as Parameters<typeof cardRecipients>[0];

  it("never picks system as a fallback recipient on a project card", () => {
    const project = { ...card([]), author: "system" };
    expect(cardRecipients(project, ME, BOARD.aliases)).toEqual([]);
  });

  it("is the card's own recipients, by their current names, never the board defaults or the reader", () => {
    expect(
      cardRecipients(
        card(["valv", ME, "orchestrator", "orch"]),
        ME,
        BOARD.aliases,
      ),
    ).toEqual(["valv", "orch"]);
  });

  it("is the card's author where the card names no one but the reader", () => {
    expect(cardRecipients(card([ME]), ME, BOARD.aliases)).toEqual(["planner"]);
    expect(cardRecipients(card([]), ME, BOARD.aliases)).toEqual(["planner"]);
    expect(cardRecipients(card(undefined), ME, BOARD.aliases)).toEqual([
      "planner",
    ]);
    // A card whose `to` the wire left empty names no one either.
    const unset = { ...card(undefined), to: undefined } as Parameters<
      typeof cardRecipients
    >[0];
    expect(cardRecipients(unset, ME, BOARD.aliases)).toEqual(["planner"]);
    // By the name the author goes by now.
    const older = { ...card([]), author: "orchestrator" } as Parameters<
      typeof cardRecipients
    >[0];
    expect(cardRecipients(older, ME, BOARD.aliases)).toEqual(["orch"]);
  });

  it("is no one on the reader's own card that names no one, so the reader picks", () => {
    const mine = { ...card([]), author: ME } as Parameters<
      typeof cardRecipients
    >[0];
    expect(cardRecipients(mine, ME, BOARD.aliases)).toEqual([]);
  });
});

describe("who a write goes to", () => {
  it("a new card or comment goes to the default recipients, never to the person", () => {
    expect(defaultRecipients(only(["lead", ME, "lead", "ops"]), ME)).toEqual([
      "lead",
      "ops",
    ]);
    expect(defaultRecipients(only([]), ME)).toEqual([]);
  });

  it("a default taken off a card is left off its later items, and only that card's", () => {
    const took = (to: string[], ...changes: Record<string, unknown>[]) =>
      ({
        id: "card",
        author: "lead",
        body: "",
        to,
        comments: [],
        history: changes.map((change, i) => ({
          id: `c${i}`,
          author: ME,
          body: "changed",
          change: { action: "recipients", ...change },
        })),
        questions: [],
        outcomes: [],
      }) as unknown as Parameters<typeof defaultRecipients>[2];
    const names = { ...BOARD, defaults: ["orchestrator", "planner"] };
    // Taken off by an older name: it is the same session.
    const off = took(["planner"], { removed: ["hylla-main"] });
    expect(defaultRecipients(names, ME, off)).toEqual(["planner"]);
    // A reply goes to whoever asked alone; the person's own question goes
    // to the defaults still on the card.
    expect(replyRecipients("valv", names, ME, off)).toEqual(["valv"]);
    expect(replyRecipients(ME, names, ME, off)).toEqual(["planner"]);
    // A reply to the one taken off still goes to them: they asked.
    expect(replyRecipients("orch", names, ME, off)).toEqual(["orch"]);
    // Added back: on the card's list again, so it starts there again.
    const back = took(
      ["planner", "orch"],
      { removed: ["orch"] },
      { added: ["orch"] },
    );
    expect(defaultRecipients(names, ME, back)).toEqual(["orch", "planner"]);
    // Never on the card's own list, never taken off: still a default.
    expect(defaultRecipients(names, ME, took(["valv"]))).toEqual([
      "orch",
      "planner",
    ]);
    // Any other card, or a new one, has every default.
    expect(defaultRecipients(names, ME)).toEqual(["orch", "planner"]);
  });

  it("a default unticked in Drafts stays off, though the line's words name no one", () => {
    const sent = (change: Record<string, unknown>) =>
      ({
        id: "card",
        author: ME,
        body: "",
        to: ["planner"],
        comments: [],
        history: [
          {
            id: "line",
            author: ME,
            body: "Changed who it goes to.",
            change: { action: "recipients", ...change },
          },
        ],
        questions: [],
        outcomes: [],
      }) as unknown as Parameters<typeof defaultRecipients>[2];
    const names = { ...BOARD, defaults: ["orchestrator", "planner"] };
    const kept = { names: ["orchestrator", "planner"], seen: null };
    const off = sent({ removed: ["orchestrator"] });
    // The three that read the removal: where a default fills the box, the reply
    // to the person's own question, and a pick kept from before the change. The
    // card's own comment box starts from `card.to`, which no longer holds the
    // name, so `cardRecipients` cannot tell these two cards apart.
    expect(defaultRecipients(names, ME, off)).toEqual(["planner"]);
    expect(replyRecipients(ME, names, ME, off)).toEqual(["planner"]);
    expect(keptOnCard(kept, names, off)).toEqual(["planner"]);
    // The control: the same words and the same `to` with no stored removal, so
    // only the change the person's route keeps can leave the default off.
    const none = sent({});
    expect(defaultRecipients(names, ME, none)).toEqual(["orch", "planner"]);
    expect(replyRecipients(ME, names, ME, none)).toEqual(["orch", "planner"]);
    expect(keptOnCard(kept, names, none)).toEqual(["orch", "planner"]);
  });

  it("a pick kept on a card loses a name only a change after it took off the card", () => {
    const card = (
      to: string[],
      ...changes: [string, Record<string, unknown>][]
    ) =>
      ({
        id: "card",
        author: "lead",
        body: "",
        to,
        comments: [{ id: "said", author: "lead", body: "words" }],
        history: [
          ...changes.map(([id, change]) => ({
            id,
            author: ME,
            body: "changed",
            change: { action: "recipients", ...change },
          })),
        ],
        questions: [],
        outcomes: [],
      }) as unknown as Parameters<typeof keptOnCard>[2];
    const names = { aliases: BOARD.aliases };
    const one = card(["planner"], ["c1", { removed: ["hylla-main"] }]);
    expect(lastRecipientsChange(one)).toBe("c1");
    expect(lastRecipientsChange(card(["planner"]))).toBeNull();
    expect(lastRecipientsChange(null)).toBeNull();
    expect(lastRecipientsChange(undefined)).toBeNull();
    // A card read from a desktop that sends no list of its own goes to no
    // one of its own: what a change removed is off.
    const { to: _none, ...noList } = one as unknown as Record<string, unknown>;
    expect(
      keptOnCard(
        { names: ["orch", "planner"], seen: null },
        names,
        noList as unknown as Parameters<typeof keptOnCard>[2],
      ),
    ).toEqual(["planner"]);
    // Kept before any change: the removal takes it off, by its older name.
    expect(
      keptOnCard(
        { names: ["orchestrator", "planner"], seen: null },
        names,
        one,
      ),
    ).toEqual(["planner"]);
    // Kept after the removal: the person ticked it back, so it stays.
    expect(
      keptOnCard({ names: ["orch", "planner"], seen: "c1" }, names, one),
    ).toEqual(["orch", "planner"]);
    // A later removal than the one seen takes it off again.
    const two = card(
      ["planner"],
      ["c1", { removed: ["orch"] }],
      ["c2", { added: ["orch"] }],
      ["c3", { removed: ["orch"] }],
    );
    expect(lastRecipientsChange(two)).toBe("c3");
    expect(
      keptOnCard({ names: ["orch", "planner"], seen: "c2" }, names, two),
    ).toEqual(["planner"]);
    expect(
      keptOnCard({ names: ["orch", "planner"], seen: "c3" }, names, two),
    ).toEqual(["orch", "planner"]);
    // A seen change the card no longer holds: every change counts.
    expect(
      keptOnCard({ names: ["orch", "planner"], seen: "gone" }, names, two),
    ).toEqual(["planner"]);
    // Removed, then on the card's list again: never taken off.
    const back = card(["planner", "orch"], ["c1", { removed: ["orch"] }]);
    expect(keptOnCard({ names: ["orch"], seen: null }, names, back)).toEqual([
      "orch",
    ]);
    // No card: the kept names, current and once each.
    expect(
      keptOnCard(
        { names: ["hylla-main", "orch", ""], seen: null },
        names,
        null,
      ),
    ).toEqual(["orch"]);
  });

  it("reads a recipients change from the card's history, which is where the board writes it", () => {
    const names = { ...BOARD, defaults: ["orchestrator", "planner"] };
    const card = {
      id: "card",
      author: "lead",
      body: "",
      to: ["planner"],
      thread_held: true,
      comments: [{ id: "said", author: "lead", body: "words" }],
      history: [
        {
          id: "line",
          kind: "board_change",
          author: ME,
          body: "Changed who it goes to.",
          change: { action: "recipients", removed: ["orchestrator"] },
        },
      ],
      questions: [],
      outcomes: [],
    } as unknown as Parameters<typeof defaultRecipients>[2];
    expect(lastRecipientsChange(card)).toBe("line");
    expect(defaultRecipients(names, ME, card)).toEqual(["planner"]);
    expect(replyRecipients("valv", names, ME, card)).toEqual(["valv"]);
    expect(replyRecipients(ME, names, ME, card)).toEqual(["planner"]);
    expect(
      keptOnCard({ names: ["orch", "planner"], seen: null }, names, card),
    ).toEqual(["planner"]);
    expect(
      keptOnCard({ names: ["orch", "planner"], seen: "line" }, names, card),
    ).toEqual(["orch", "planner"]);
  });

  it("works out nothing from a card listed without its thread: its history is not here, not empty", () => {
    const names = { ...BOARD, defaults: ["orchestrator", "planner"] };
    const listed = {
      id: "card",
      author: "lead",
      body: "",
      to: ["planner"],
      thread_held: false,
      comments: [],
      questions: [],
      outcomes: [],
    } as unknown as Parameters<typeof defaultRecipients>[2];
    expect(defaultRecipients(names, ME, listed)).toBeNull();
    // The person's own question needs the defaults, so it waits for them.
    expect(replyRecipients(ME, names, ME, listed)).toBeNull();
    // Whoever asked is known without the history: no default is read.
    expect(replyRecipients("valv", names, ME, listed)).toEqual(["valv"]);
    expect(
      keptOnCard({ names: ["orch", "planner"], seen: null }, names, listed),
    ).toBeNull();
    // The control: the same card with its thread held, and no change on it.
    const held = { ...listed, thread_held: true } as typeof listed;
    expect(defaultRecipients(names, ME, held)).toEqual(["orch", "planner"]);
    // No card at all is a new one: every default.
    expect(defaultRecipients(names, ME)).toEqual(["orch", "planner"]);
  });

  it("a reply goes to whoever asked and no default beside them", () => {
    expect(replyRecipients("builder", only(["lead", "builder"]), ME)).toEqual([
      "builder",
    ]);
    // By the name the asker goes by now.
    expect(replyRecipients("hylla-main", BOARD, ME)).toEqual(["orch"]);
    // A reply to the person's own question involves no one else: the
    // defaults, so it is never addressed to no one.
    expect(replyRecipients(ME, only(["lead"]), ME)).toEqual(["lead"]);
  });

  it("a reply whose asker the board no longer offers starts from the defaults, never with no one", () => {
    // builder wrote and asked, and its agent has ended: not a participant.
    expect(replyRecipients("builder", BOARD, ME)).toEqual(["orch"]);
    const names = { ...BOARD, defaults: ["orchestrator", "planner"] };
    expect(replyRecipients("builder", names, ME)).toEqual(["orch", "planner"]);
    // Less any default the card took off, as for the person's own question.
    const off = {
      id: "card",
      author: "lead",
      body: "",
      to: ["planner"],
      comments: [],
      history: [
        {
          id: "c0",
          author: ME,
          body: "changed",
          change: { action: "recipients", removed: ["orchestrator"] },
        },
      ],
      questions: [],
      outcomes: [],
    } as unknown as Parameters<typeof defaultRecipients>[2];
    expect(replyRecipients("builder", names, ME, off)).toEqual(["planner"]);
    // While the card's history is not here, the defaults wait for it.
    const listed = {
      ...(off as object),
      thread_held: false,
    } as unknown as Parameters<typeof defaultRecipients>[2];
    expect(replyRecipients("builder", names, ME, listed)).toBeNull();
  });

  it("a reply whose asker the board offers starts with the asker alone", () => {
    expect(replyRecipients("valv", BOARD, ME)).toEqual(["valv"]);
    // A declared default the participants hold is offered.
    expect(replyRecipients("orchestrator", BOARD, ME)).toEqual(["orch"]);
    // Where the read does not say who is offered, the asker still.
    expect(replyRecipients("builder", only(["lead"]), ME)).toEqual(["builder"]);
  });

  it("a comment on the person's own card that names no one still starts with no one, whoever the board offers", () => {
    const mine = {
      id: "card",
      title: "A card",
      author: ME,
      body: "",
      to: [],
      comments: [],
      history: [],
      questions: [],
      outcomes: [],
    } as unknown as Parameters<typeof commentStartRecipients>[0];
    expect(commentStartRecipients(mine, BOARD, ME)).toEqual([]);
    expect(commentStartRecipients(mine, only(["lead"]), ME)).toEqual([]);
  });

  describe("a comment on a card that names no one but the person, by whether its author is offered", () => {
    const names = { ...BOARD, defaults: ["orchestrator", "planner"] };
    const card = (
      author: string,
      to: string[],
      extra: Record<string, unknown> = {},
    ) =>
      ({
        id: "card",
        title: "A card",
        author,
        body: "",
        to,
        comments: [],
        history: [],
        questions: [],
        outcomes: [],
        ...extra,
      }) as unknown as Parameters<typeof commentStartRecipients>[0];

    it("starts with the author the board offers", () => {
      expect(commentStartRecipients(card("valv", [ME]), names, ME)).toEqual([
        "valv",
      ]);
      expect(commentStartRecipients(card("valv", []), names, ME)).toEqual([
        "valv",
      ]);
      // By the name the author goes by now, offered as a default.
      expect(commentStartRecipients(card("hylla-main", []), names, ME)).toEqual(
        ["orch"],
      );
      // Where the read does not say who is offered, the author still.
      expect(
        commentStartRecipients(card("builder", [ME]), only(["lead"]), ME),
      ).toEqual(["builder"]);
    });

    it("starts from the defaults where the board no longer offers the author", () => {
      // builder made the card, and its agent has ended: not a participant.
      const ended = card("builder", [ME]);
      expect(commentStartRecipients(ended, names, ME)).toEqual([
        "orch",
        "planner",
      ]);
      expect(commentStartRecipients(card("builder", []), names, ME)).toEqual([
        "orch",
        "planner",
      ]);
      // Less any default the card took off.
      const off = card("builder", [ME], {
        history: [
          {
            id: "line",
            author: ME,
            body: "Changed who it goes to.",
            change: { action: "recipients", removed: ["orchestrator"] },
          },
        ],
      });
      expect(commentStartRecipients(off, names, ME)).toEqual(["planner"]);
      // While the card's history is not here, the defaults wait for it.
      const listed = card("builder", [ME], { thread_held: false });
      expect(commentStartRecipients(listed, names, ME)).toBeNull();
      // No defaults at all: no one, and Send waits for a pick.
      const none = { ...names, defaults: [] };
      expect(commentStartRecipients(ended, none, ME)).toEqual([]);
    });

    it("leaves the card's own recipients as they are, held or not", () => {
      // gone is no participant, yet the card names it: the card's data.
      expect(
        commentStartRecipients(card("builder", ["gone", ME]), names, ME),
      ).toEqual(["gone"]);
      expect(
        commentStartRecipients(card("valv", ["gone", "planner"]), names, ME),
      ).toEqual(["gone", "planner"]);
    });
  });

  it("a comment starts with whoever is involved in a board card, no one on the person's own, and the defaults on a step card", () => {
    const names = { ...BOARD, defaults: ["orchestrator", "planner"] };
    const card = (author: string, to: string[], removed?: string[]) =>
      ({
        id: "card",
        title: "A card",
        author,
        body: "",
        to,
        comments: [],
        history:
          removed === undefined
            ? []
            : [
                {
                  id: "line",
                  author: ME,
                  body: "Changed who it goes to.",
                  change: { action: "recipients", removed },
                },
              ],
        questions: [],
        outcomes: [],
      }) as unknown as Parameters<typeof commentStartRecipients>[0];
    // A card a session wrote to the person: that session alone.
    expect(commentStartRecipients(card("valv", [ME]), names, ME)).toEqual([
      "valv",
    ]);
    // A card that names sessions: exactly them, no default added.
    expect(commentStartRecipients(card(ME, ["valv"]), names, ME)).toEqual([
      "valv",
    ]);
    // The person's own card that names no one: no one, and the person picks.
    expect(commentStartRecipients(card(ME, []), names, ME)).toEqual([]);
    expect(
      commentStartRecipients(card(ME, [], ["orchestrator"]), names, ME),
    ).toEqual([]);
    // A run's step card is sent to no one: the defaults.
    const step = {
      id: "step",
      step_key: "build",
      run_id: "run-1",
      author: "run",
      body: "",
      comments: [],
      questions: [],
      outcomes: [],
    } as unknown as Parameters<typeof commentStartRecipients>[0];
    expect(commentStartRecipients(step, names, ME)).toEqual([
      "orch",
      "planner",
    ]);
    // No card: the defaults.
    expect(commentStartRecipients(null, names, ME)).toEqual([
      "orch",
      "planner",
    ]);
    // A step card whose history is not here: who is off it is not known yet.
    const listed = { ...step, thread_held: false } as typeof step;
    expect(commentStartRecipients(listed, names, ME)).toBeNull();
    // A board card is known without the history, whoever is on it.
    const asked = { ...card("valv", [ME]), thread_held: false } as typeof step;
    expect(commentStartRecipients(asked, names, ME)).toEqual(["valv"]);
    const mine = { ...card(ME, []), thread_held: false } as typeof step;
    expect(commentStartRecipients(mine, names, ME)).toEqual([]);
  });

  it("once a comment is sent, the next goes to the defaults again, in the order the person put them", () => {
    const defaults = ["orch", "reviewer", "planner"];
    // Reordered by the person: kept so.
    expect(nextAfterSend(defaults, ["reviewer", "planner", "orch"])).toEqual([
      "reviewer",
      "planner",
      "orch",
    ]);
    // One left off comes back, after those they ordered.
    expect(nextAfterSend(defaults, ["planner", "orch"])).toEqual([
      "planner",
      "orch",
      "reviewer",
    ]);
    // Someone picked beyond the defaults is not carried on.
    expect(nextAfterSend(defaults, ["builder", "reviewer"])).toEqual([
      "reviewer",
      "orch",
      "planner",
    ]);
    // The defaults' own order, or none of them: start from the defaults.
    expect(nextAfterSend(defaults, defaults)).toBeNull();
    expect(nextAfterSend(defaults, ["builder"])).toBeNull();
    expect(nextAfterSend([], ["builder"])).toBeNull();
  });

  it("once a comment is sent, a name given twice keeps its first place and a blank one names no one", () => {
    // Sent to planner twice: planner leads once, the rest follow.
    expect(
      nextAfterSend(
        ["orch", "reviewer", "planner"],
        ["planner", "orch", "planner"],
      ),
    ).toEqual(["planner", "orch", "reviewer"]);
    // A default given twice is one default, so its own order still holds.
    expect(nextAfterSend(["orch", "orch", "reviewer"], ["orch"])).toBeNull();
    // A blank sent name takes no place ahead of the defaults.
    expect(nextAfterSend(["orch", "reviewer"], ["", "reviewer"])).toEqual([
      "reviewer",
      "orch",
    ]);
  });

  it("Respond is the entry's author and nobody else", () => {
    expect(respondTo("builder", only([]))).toEqual(["builder"]);
  });

  it("Respond all is every writer but the person, and adds no default", () => {
    expect(
      respondAllTo(["builder", ME, "planner"], ME, only(["lead"])),
    ).toEqual(["builder", "planner"]);
  });

  it("Respond all is offered only when it reaches someone Respond does not", () => {
    expect(respondAllDiffers(["builder", ME], "builder", ME, only([]))).toBe(
      false,
    );
    expect(
      respondAllDiffers(["builder", ME, "planner"], "builder", ME, only([])),
    ).toBe(true);
  });
});

describe("anyone known is addable anywhere", () => {
  it("offers the defaults and every session the board offers, once each, never the person", () => {
    expect(recipientChoices(BOARD, ME)).toEqual(["orch", "planner", "valv"]);
  });

  it("a new card offers every known session, with only the defaults picked", () => {
    expect(recipientChoices(BOARD, ME)).toEqual(["orch", "planner", "valv"]);
    expect(defaultRecipients(BOARD, ME)).toEqual(["orch"]);
  });

  it("an older name shows once, as its current name", () => {
    expect(currentName("hylla-main", BOARD)).toBe("orch");
    expect(currentName("planner", BOARD)).toBe("planner");
    // Only a declared alias leads anywhere, never a name every object has.
    expect(currentName("constructor", BOARD)).toBe("constructor");
    expect(replyRecipients("orchestrator", BOARD, ME)).toEqual(["orch"]);
    expect(respondTo("orchestrator", BOARD)).toEqual(["orch"]);
    expect(
      respondAllTo(["orchestrator", "orch", ME, "planner"], ME, BOARD),
    ).toEqual(["orch", "planner"]);
    expect(
      respondAllDiffers(["orchestrator", "orch", ME], "orch", ME, BOARD),
    ).toBe(false);
  });

  it("offers the defaults alone where the read does not say who is offered", () => {
    // The core's list always holds the person, so an empty one says nothing,
    // and the card's writers are not brought back on the screen's own say.
    expect(recipientChoices(only(["lead"]), ME)).toEqual(["lead"]);
  });

  it("a default the board's participants do not hold is neither offered nor started with", () => {
    // dead is declared, and its agent ran and ended: the core left it out.
    const names = { ...BOARD, defaults: ["orchestrator", "dead", "planner"] };
    expect(recipientChoices(names, ME)).toEqual(["orch", "planner", "valv"]);
    expect(defaultRecipients(names, ME)).toEqual(["orch", "planner"]);
    // isOffered says no: a reply to it starts from the defaults offered.
    expect(replyRecipients("dead", names, ME)).toEqual(["orch", "planner"]);
    // A comment on a card dead made for the person alone starts the same way.
    const card = {
      id: "card",
      title: "A card",
      author: "dead",
      body: "",
      to: [ME],
      comments: [],
      history: [],
      questions: [],
      outcomes: [],
    } as unknown as Parameters<typeof commentStartRecipients>[0];
    expect(commentStartRecipients(card, names, ME)).toEqual([
      "orch",
      "planner",
    ]);
    // Only dead declared: nothing starts, and the person picks.
    expect(defaultRecipients({ ...BOARD, defaults: ["dead"] }, ME)).toEqual([]);
  });

  it("a default the participants hold under an older name is offered and started with", () => {
    // The core lists the session as hylla-main, an older name of orch.
    const names = {
      ...BOARD,
      defaults: ["orchestrator"],
      participants: ["hylla-main", ME],
    };
    expect(recipientChoices(names, ME)).toEqual(["orch"]);
    expect(defaultRecipients(names, ME)).toEqual(["orch"]);
    expect(replyRecipients("orch", names, ME)).toEqual(["orch"]);
  });

  it("a default is offered and started with where the read does not say who is offered", () => {
    const names = only(["dead", "lead"]);
    expect(recipientChoices(names, ME)).toEqual(["dead", "lead"]);
    expect(defaultRecipients(names, ME)).toEqual(["dead", "lead"]);
    expect(replyRecipients("dead", names, ME)).toEqual(["dead"]);
  });

  it("reads the names off a board read, absent fields as none", () => {
    expect(
      boardNamesOf({
        recipients_default: ["orchestrator"],
        participants: ["orch"],
        aliases: { orchestrator: "orch" },
      }),
    ).toEqual({
      defaults: ["orchestrator"],
      participants: ["orch"],
      aliases: { orchestrator: "orch" },
    });
    expect(boardNamesOf(null)).toEqual(only([]));
    expect(boardNamesOf({})).toEqual(only([]));
  });
});

describe("how far an item has got", () => {
  const at = (s: number) => `2026-10-07T12:00:0${s}Z`;
  const item = {
    to: ["lead", "builder", "planner", "ops"],
    sent_at: at(0),
    receipts: [
      { to: "lead", stage: "delivered" as const, at: at(1) },
      { to: "builder", stage: "delivered" as const, at: at(2) },
      { to: "lead", stage: "received" as const, at: at(3) },
      // Received without a delivered receipt still reads as received.
      { to: "ops", stage: "received" as const, at: at(4) },
    ],
  };

  it("reads each recipient's own receipts and no one else's", () => {
    expect(item.to.map((n) => deliveryOf(item, n))).toEqual([
      "received",
      "delivered",
      "pending",
      "received",
    ]);
    expect(receiptAt(item, "lead", "received")).toBe(at(3));
    expect(receiptAt(item, "planner", "delivered")).toBeNull();
  });

  it("groups recipients by state, in the order they were picked", () => {
    expect(deliveryGroups(item)).toEqual([
      { state: "received", names: ["lead", "ops"] },
      { state: "delivered", names: ["builder"] },
      { state: "pending", names: ["planner"] },
    ]);
    expect(deliveryGroups({})).toEqual([]);
  });

  it("an item sent to an older name counts its session's receipts, shown once by its current name", () => {
    const old = {
      to: ["orchestrator", "hylla-main", "planner"],
      receipts: [
        { to: "orch", stage: "received" as const, at: at(5) },
        { to: "planner", stage: "delivered" as const, at: at(6) },
      ],
    };
    expect(deliveryOf(old, "orchestrator", BOARD.aliases)).toBe("received");
    expect(receiptAt(old, "hylla-main", "received", BOARD.aliases)).toBe(at(5));
    expect(deliveryGroups(old, BOARD.aliases)).toEqual([
      { state: "received", names: ["orch"] },
      { state: "delivered", names: ["planner"] },
    ]);
  });

  it("says each state in its own words", () => {
    expect(DELIVERY_WORDS).toEqual({
      pending: "Not delivered yet",
      delivered: "Delivered, not yet received",
      received: "Received",
    });
    // On an item's one line, ahead of the names, short enough for a narrow
    // pane.
    expect(DELIVERY_LINE).toEqual({
      pending: "Not delivered to",
      delivered: "Delivered to",
      received: "Received by",
    });
  });

  it("never says an item went to a blank name", () => {
    expect(deliveryGroups({ to: ["", "  "], receipts: [] })).toEqual([]);
    expect(deliveryGroups({ to: ["", "lead"], receipts: [] })).toEqual([
      { state: "pending", names: ["lead"] },
    ]);
    expect(unreceived({ to: [""], receipts: [] })).toBe(false);
  });
});
