import { vi } from "vitest";

/**
 * jsdom runs no CSS animation, so Radix drops a closing dialog at once. A
 * browser keeps it drawn and pressable for its exit animation, so a test of
 * that moment needs this. Call the function it returns to end it.
 */
export function keepClosingDialogsDrawn(): () => void {
  const real = window.getComputedStyle.bind(window);
  const spy = vi
    .spyOn(window, "getComputedStyle")
    .mockImplementation((element, pseudo) => {
      const styles = real(element, pseudo);
      if (element.getAttribute("data-slot") === "dialog-content") {
        Object.defineProperty(styles, "animationName", {
          get: () =>
            element.getAttribute("data-state") === "closed" ? "exit" : "enter",
        });
      }
      return styles;
    });
  return () => spy.mockRestore();
}

/**
 * What `press` left unhandled. A save that throws after the dialog closed
 * changes nothing on screen, so only this can see it.
 */
export async function unhandledDuring(
  press: () => Promise<void>,
): Promise<unknown[]> {
  const seen: unknown[] = [];
  const note = (why: unknown) => {
    seen.push(why);
  };
  process.on("unhandledRejection", note);
  try {
    await press();
    await new Promise((settled) => setTimeout(settled));
    return seen;
  } finally {
    process.off("unhandledRejection", note);
  }
}
