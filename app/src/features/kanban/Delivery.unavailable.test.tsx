// @vitest-environment jsdom
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, expect, it } from "vitest";
import { DeliveryLine } from "./Delivery";

afterEach(cleanup);

it("does not turn unavailable historical metadata into Not delivered", () => {
  render(
    <DeliveryLine
      item={{
        to: ["developer"],
        receipts: [],
        delivery_metadata: "unavailable",
      }}
    />,
  );
  expect(screen.getByTestId("delivery-unavailable").textContent).toContain(
    "unavailable",
  );
  expect(screen.queryByText(/Not delivered/)).toBeNull();
});
