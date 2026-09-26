// @vitest-environment jsdom

import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { act } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { PhoneWaiting, type PhoneWaitingClient } from "./PhoneWaiting";

afterEach(cleanup);

function fake(start: number) {
  let push: (count: number) => void = () => {};
  const client: PhoneWaitingClient = {
    waiting: vi.fn(async () => start),
    onChange: vi.fn(async (next: (count: number) => void) => {
      push = next;
      return () => {};
    }),
  };
  return { client, push: (count: number) => push(count) };
}

describe("PhoneWaiting", () => {
  it("is absent until a phone waits, names it, opens Pairing, and leaves when it is answered", async () => {
    const { client, push } = fake(0);
    const onOpen = vi.fn();
    await act(async () => {
      render(<PhoneWaiting client={client} onOpen={onOpen} />);
    });
    const before = screen.queryByTestId("phone-waiting");

    await act(async () => push(1));
    const one = screen.getByTestId("phone-waiting").textContent;
    await act(async () => push(2));
    const two = screen.getByRole("status").textContent;
    fireEvent.click(screen.getByTestId("phone-waiting"));
    await act(async () => push(0));

    expect({
      before,
      one,
      two,
      opened: onOpen.mock.calls.length,
      after: screen.queryByTestId("phone-waiting"),
    }).toEqual({
      before: null,
      one: "Phone waiting — open Pairing",
      two: "2 phones waiting — open Pairing",
      opened: 1,
      after: null,
    });
  });

  it("reads a phone already waiting when it mounts", async () => {
    await act(async () => {
      render(<PhoneWaiting client={fake(1).client} onOpen={() => {}} />);
    });

    expect(screen.getByRole("status").textContent).toBe(
      "Phone waiting — open Pairing",
    );
  });

  it("a first read that lands after a newer event never overwrites it", async () => {
    let answer: (n: number) => void = () => {};
    let push: (n: number) => void = () => {};
    const client: PhoneWaitingClient = {
      waiting: () =>
        new Promise((resolve) => {
          answer = resolve;
        }),
      onChange: async (next) => {
        push = next;
        return () => {};
      },
    };
    await act(async () => {
      render(<PhoneWaiting client={client} onOpen={() => {}} />);
    });

    await act(async () => push(2));
    await act(async () => answer(0));

    expect(screen.queryByRole("status")?.textContent).toBe(
      "2 phones waiting — open Pairing",
    );
  });

  it("says it cannot check when the read is refused, and clears on the next event", async () => {
    let push: (n: number) => void = () => {};
    const onOpen = vi.fn();
    const client: PhoneWaitingClient = {
      waiting: async () => {
        throw "remote_pair_requests: not allowed";
      },
      onChange: async (next) => {
        push = next;
        return () => {};
      },
    };
    await act(async () => {
      render(<PhoneWaiting client={client} onOpen={onOpen} />);
    });
    const shown = screen.getByTestId("phone-waiting-error");
    const refused = {
      alert: screen.getByRole("alert").textContent,
      why: shown.getAttribute("title"),
      tone: shown.getAttribute("data-tone"),
    };
    fireEvent.click(shown);
    await act(async () => push(1));

    expect({
      refused,
      opened: onOpen.mock.calls.length,
      after: screen.queryByRole("status")?.textContent,
      gone: screen.queryByTestId("phone-waiting-error"),
    }).toEqual({
      refused: {
        alert: "Can't check for waiting phones",
        why: "remote_pair_requests: not allowed",
        tone: "error",
      },
      opened: 1,
      after: "Phone waiting — open Pairing",
      gone: null,
    });
  });

  it("says it cannot check when it cannot listen for changes", async () => {
    const client: PhoneWaitingClient = {
      waiting: async () => 0,
      onChange: async () => {
        throw new Error("event.listen not allowed");
      },
    };
    await act(async () => {
      render(<PhoneWaiting client={client} onOpen={() => {}} />);
    });

    expect(
      screen.getByTestId("phone-waiting-error").getAttribute("title"),
    ).toBe("event.listen not allowed");
  });
});
