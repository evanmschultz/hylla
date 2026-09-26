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
});
