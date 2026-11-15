// @vitest-environment jsdom

import { failureWords, NO_ANSWER, TOO_SLOW } from "@/lib/boardReadWords";
import { HyllaClientError } from "@/lib/hylla";
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import {
  endSentence,
  LoadError,
  THREAD_OLD,
  THREAD_WAITING,
  THREAD_WAITING_WHY,
} from "./LoadError";

const ID = "kanban-card-thread-error";
const retry = () => {};

describe("LoadError", () => {
  afterEach(cleanup);

  it("says a failure and offers Try again when nothing waits", () => {
    render(
      <LoadError
        testId={ID}
        title={THREAD_OLD}
        error="no link"
        onRetry={retry}
      />,
    );
    const alert = screen.getByRole("alert");
    expect(alert.textContent).toContain(THREAD_OLD);
    expect(alert.textContent).toContain("no link — retrying…");
    expect(screen.getByRole("button", { name: "Try again" })).toBeTruthy();
  });

  it("says a wait as a status, not an error, with no button", () => {
    render(
      <LoadError
        testId={ID}
        title={THREAD_OLD}
        error={null}
        waiting
        onRetry={retry}
      />,
    );
    const status = screen.getByRole("status");
    expect(status.textContent).toBe(`${THREAD_WAITING}${THREAD_WAITING_WHY}`);
    expect(screen.getByTestId(ID).dataset.tone).toBe("status");
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.queryByRole("button")).toBeNull();
  });

  it("says a failure that still waits with no Try again and no retrying", () => {
    render(
      <LoadError
        testId={ID}
        title={THREAD_OLD}
        error="no link"
        waiting
        onRetry={retry}
      />,
    );
    const alert = screen.getByRole("alert");
    expect(alert.textContent).toBe(
      `${THREAD_OLD}no link. Still waiting for an answer.`,
    );
    expect(screen.queryByRole("button")).toBeNull();
  });

  it("ends a reason that already ends in a full stop with one stop", () => {
    render(
      <LoadError
        testId={ID}
        title={THREAD_OLD}
        error="The work graph is busy. "
        waiting
      />,
    );
    expect(screen.getByRole("alert").textContent).toBe(
      `${THREAD_OLD}The work graph is busy. Still waiting for an answer.`,
    );
  });

  // What the board reader hands this notice for each way a read fails: the
  // board's own sentence, or one of two plain ones, never the request line.
  const failures: [string, HyllaClientError, string][] = [
    [
      "a refusal in the board's words",
      new HyllaClientError(
        "http",
        "503 /kanban_card: The work graph is busy.",
        { status: 503, detail: "The work graph is busy." },
      ),
      "The work graph is busy.",
    ],
    [
      "no answer at all",
      new HyllaClientError("network", "request to /kanban_card failed", {
        cause: new TypeError("Failed to fetch"),
      }),
      NO_ANSWER,
    ],
    [
      "a wait that ran out",
      new HyllaClientError(
        "network",
        "request to /kanban_card timed out after 10000ms",
        { timeoutMs: 10_000 },
      ),
      TOO_SLOW,
    ],
  ];

  for (const [name, err, words] of failures) {
    it(`says ${name} in a person's words, retrying and waiting`, () => {
      const { unmount } = render(
        <LoadError testId={ID} title={THREAD_OLD} error={failureWords(err)} />,
      );
      expect(screen.getByRole("alert").textContent).toBe(
        `${THREAD_OLD}${words} — retrying…`,
      );
      unmount();
      render(
        <LoadError
          testId={ID}
          title={THREAD_OLD}
          error={failureWords(err)}
          waiting
        />,
      );
      const said = screen.getByRole("alert").textContent ?? "";
      expect(said).toBe(`${THREAD_OLD}${words} Still waiting for an answer.`);
      expect(said).not.toMatch(/\d{3} |\/kanban_card|request to|timed out/);
    });
  }

  it("says a failure of no known shape in its own words", () => {
    render(
      <LoadError
        testId={ID}
        title={THREAD_OLD}
        error={failureWords(new Error("The board read whole does not match"))}
        waiting
      />,
    );
    expect(screen.getByRole("alert").textContent).toBe(
      `${THREAD_OLD}The board read whole does not match. Still waiting for an answer.`,
    );
  });

  it("says nothing when nothing failed and nothing waits", () => {
    render(<LoadError testId={ID} title={THREAD_OLD} error={null} />);
    expect(screen.queryByTestId(ID)).toBeNull();
  });
});

describe("endSentence", () => {
  it("adds a full stop where the reason has none", () => {
    expect(endSentence("no link")).toBe("no link.");
  });

  it("keeps the one full stop a reason already ends in", () => {
    expect(endSentence("The work graph is busy.")).toBe(
      "The work graph is busy.",
    );
  });

  it("keeps an ending ! or ? and adds no stop", () => {
    expect(endSentence("Gone!")).toBe("Gone!");
    expect(endSentence("Gone?")).toBe("Gone?");
  });

  it("drops trailing white space before it ends the sentence", () => {
    expect(endSentence("no link  \n")).toBe("no link.");
    expect(endSentence("busy. ")).toBe("busy.");
  });
});
