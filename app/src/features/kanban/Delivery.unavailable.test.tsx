// @vitest-environment jsdom
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, expect, it } from "vitest";
import { DeliveryLine } from "./Delivery";

afterEach(cleanup);

it("shows pending delivery when current receipts are available but empty", () => {
  const { container } = render(
    <DeliveryLine
      item={{
        to: ["developer"],
        receipts: [],
        receipts_unavailable: false,
      }}
    />,
  );
  expect(screen.queryByTestId("delivery-unavailable")).toBeNull();
  const pending = container.querySelector('[data-delivery-state="pending"]');
  expect(pending?.getAttribute("data-delivery-names")).toBe('["developer"]');
  expect(pending?.textContent).toBe("Not delivered to developer");
  expect(
    container.querySelector('[data-delivery-state="received"]'),
  ).toBeNull();
});

it("does not turn unavailable historical metadata into Not delivered", () => {
  render(
    <DeliveryLine
      item={{
        to: ["developer"],
        receipts: [],
        receipts_unavailable: true,
      }}
    />,
  );
  expect(screen.getByTestId("delivery-unavailable").textContent).toContain(
    "unavailable",
  );
  expect(screen.queryByText(/Not delivered/)).toBeNull();
});
