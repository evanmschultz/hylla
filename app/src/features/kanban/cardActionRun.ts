/**
 * Runs card change `act`, `what` it is: said as working, in the words
 * `busy`, while it is on its way, and why it was refused told up; an archive
 * or delete is told as taking the card off meanwhile. Apart from the card's
 * actions, so the React Compiler takes them: it compiles no `finally`.
 */
export async function runCardAction<What extends string>(
  {
    setWorking,
    onWorking,
    onFailed,
    onTakingOff,
  }: {
    setWorking: (what: What | null) => void;
    onWorking: (words: string | null) => void;
    onFailed: (failure: { what: What; message: string } | null) => void;
    onTakingOff: (underway: boolean) => void;
  },
  busy: string,
  what: What,
  act: () => Promise<void>,
): Promise<void> {
  setWorking(what);
  onWorking(busy);
  onFailed(null);
  const takesOff = what === "archive" || what === "delete";
  if (takesOff) onTakingOff(true);
  try {
    await act();
  } catch (err) {
    if (takesOff) onTakingOff(false);
    onFailed({
      what,
      message: err instanceof Error ? err.message : String(err),
    });
  } finally {
    setWorking(null);
    onWorking(null);
  }
}
