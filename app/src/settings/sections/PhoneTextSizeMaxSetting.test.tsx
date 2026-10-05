// @vitest-environment jsdom

import {
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";

const prefs = vi.hoisted(() => ({
  phoneTextSizeMax: "extra-extra-extra-large",
  phoneTextSizeMaxFault: null as string | null,
}));
const setPhoneTextSizeMax = vi.hoisted(() => vi.fn(async () => {}));

vi.mock("@/modules/settings/preferences", () => ({
  usePreferencesStore: (selector: (s: typeof prefs) => unknown) =>
    selector(prefs),
}));
vi.mock("@/modules/settings/store", () => ({ setPhoneTextSizeMax }));

import { PhoneTextSizeMaxSetting } from "./PhoneTextSizeMaxSetting";

beforeAll(() => {
  Element.prototype.scrollIntoView = () => {};
  Element.prototype.hasPointerCapture = () => false;
});

afterEach(() => {
  cleanup();
  prefs.phoneTextSizeMax = "extra-extra-extra-large";
  prefs.phoneTextSizeMaxFault = null;
  setPhoneTextSizeMax.mockClear();
});

const NAME = "Largest text size";

function open() {
  fireEvent.keyDown(screen.getByRole("combobox", { name: NAME }), {
    key: "ArrowDown",
  });
  return within(screen.getByRole("listbox")).getAllByRole("option");
}

describe("largest text size", () => {
  it("shows the shipped size", () => {
    render(<PhoneTextSizeMaxSetting />);
    expect(screen.getByRole("combobox", { name: NAME }).textContent).toBe(
      "XXXL",
    );
  });

  it("offers every iOS size in short words and stores the one picked", () => {
    render(<PhoneTextSizeMaxSetting />);
    const options = open();
    expect(options.map((o) => o.textContent)).toEqual([
      "Extra small",
      "Small",
      "Medium",
      "Large (iOS default)",
      "XL",
      "XXL",
      "XXXL",
      "Accessibility 1",
      "Accessibility 2",
      "Accessibility 3",
      "Accessibility 4",
      "Accessibility 5",
    ]);
    fireEvent.click(options[11]);
    expect(setPhoneTextSizeMax).toHaveBeenCalledWith(
      "accessibility-extra-extra-extra-large",
    );
  });

  it("a stored value that is no iOS size is shown as an alert", () => {
    prefs.phoneTextSizeMaxFault =
      'phone.text_size_max is "huge". Use an iOS text size, such as "extra-extra-extra-large".';
    render(<PhoneTextSizeMaxSetting />);
    const alert = screen.getByRole("alert");
    expect(alert.textContent).toContain('phone.text_size_max is "huge"');
    expect(alert.textContent).toContain("Using XXXL until you pick one.");
  });

  it("a refused save is said, never dropped", async () => {
    setPhoneTextSizeMax.mockRejectedValueOnce(new Error("refused."));
    render(<PhoneTextSizeMaxSetting />);
    fireEvent.click(open()[0]);
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toBe("Not saved. refused.");
  });
});
