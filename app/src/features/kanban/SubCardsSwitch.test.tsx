// @vitest-environment jsdom

import { clearMocks } from "@tauri-apps/api/mocks";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { desktop } from "./desktop.test-support";
import { SubCardsSwitch } from "./SubCardsSwitch";

afterEach(() => {
  cleanup();
  clearMocks();
});
it("reads the actual preference on mount and changes it with one click", async () => {
  const desk = desktop({ hylla_board_sub_cards: () => ({ separate: false }) });
  const onChanged = vi.fn();
  render(
    <SubCardsSwitch
      client={desk.client}
      separate
      writesOff={null}
      onChanged={onChanged}
    />,
  );
  const box = screen.getByRole("checkbox", {
    name: "Also show sub-cards in their own columns",
  });
  expect(box.getAttribute("aria-checked")).toBe("true");
  fireEvent.click(box);
  await waitFor(() => expect(onChanged).toHaveBeenCalledOnce());
  expect(desk.calls("hylla_board_sub_cards")).toEqual([
    { request: { separate: false } },
  ]);
});
it("disables writes with a reason and never calls the backend", () => {
  const desk = desktop({ hylla_board_sub_cards: () => ({ separate: true }) });
  render(
    <SubCardsSwitch
      client={desk.client}
      separate={false}
      writesOff="Board is read-only"
      onChanged={vi.fn()}
    />,
  );
  expect(screen.getByRole("checkbox").hasAttribute("disabled")).toBe(true);
  expect(screen.getByText("Board is read-only")).toBeTruthy();
  fireEvent.click(screen.getByRole("checkbox"));
  expect(desk.calls("hylla_board_sub_cards")).toEqual([]);
});
it("enables the additive view and blocks another write until it finishes", async () => {
  let finish!: (value: unknown) => void;
  const desk = desktop({
    hylla_board_sub_cards: () =>
      new Promise((resolve) => {
        finish = resolve;
      }),
  });
  const onChanged = vi.fn();
  render(
    <SubCardsSwitch
      client={desk.client}
      separate={false}
      writesOff={null}
      onChanged={onChanged}
    />,
  );
  const box = screen.getByRole("checkbox");
  expect(box.hasAttribute("disabled")).toBe(false);
  fireEvent.click(box);
  await waitFor(() => expect(box.hasAttribute("disabled")).toBe(true));
  expect(desk.calls("hylla_board_sub_cards")).toEqual([
    { request: { separate: true } },
  ]);
  finish({ separate: true });
  await waitFor(() => expect(onChanged).toHaveBeenCalledOnce());
  await waitFor(() => expect(box.hasAttribute("disabled")).toBe(false));
  expect(screen.queryByRole("alert")).toBeNull();
});
it("blocks a second toggle until the board refresh finishes", async () => {
  const desk = desktop({ hylla_board_sub_cards: () => ({ separate: false }) });
  let refreshed!: () => void;
  const onChanged = vi.fn(
    () =>
      new Promise<void>((resolve) => {
        refreshed = resolve;
      }),
  );
  render(
    <SubCardsSwitch
      client={desk.client}
      separate
      writesOff={null}
      onChanged={onChanged}
    />,
  );
  const box = screen.getByRole("checkbox");
  fireEvent.click(box);
  await waitFor(() => expect(onChanged).toHaveBeenCalledOnce());
  expect(box.hasAttribute("disabled")).toBe(true);
  fireEvent.click(box);
  expect(desk.calls("hylla_board_sub_cards")).toHaveLength(1);
  await act(async () => refreshed());
  await waitFor(() => expect(box.hasAttribute("disabled")).toBe(false));
});

it("shows a refresh refusal and releases the switch without claiming the board changed", async () => {
  const desk = desktop({ hylla_board_sub_cards: () => ({ separate: false }) });
  render(
    <SubCardsSwitch
      client={desk.client}
      separate
      writesOff={null}
      onChanged={async () => {
        throw new Error("Board refresh failed");
      }}
    />,
  );
  fireEvent.click(screen.getByRole("checkbox"));
  await waitFor(() =>
    expect(screen.getByRole("alert").textContent).toContain(
      "Board refresh failed",
    ),
  );
  expect(screen.getByRole("checkbox").hasAttribute("disabled")).toBe(false);
  expect(screen.getByRole("checkbox").getAttribute("aria-checked")).toBe(
    "true",
  );
});

it("keeps the actual preference and shows a refused write", async () => {
  const desk = desktop({
    hylla_board_sub_cards: () => {
      throw "stopped";
    },
  });
  const onChanged = vi.fn();
  render(
    <SubCardsSwitch
      client={desk.client}
      separate
      writesOff={null}
      onChanged={onChanged}
    />,
  );
  fireEvent.click(screen.getByRole("checkbox"));
  await waitFor(() =>
    expect(screen.getByRole("alert").textContent).toContain("stopped"),
  );
  expect(screen.getByRole("checkbox").getAttribute("aria-checked")).toBe(
    "true",
  );
  expect(onChanged).not.toHaveBeenCalled();
});
