export class BoardTransferError extends Error {}

export class BoardRequestPending extends BoardTransferError {
  constructor() {
    super("The previous board request is still at the computer.");
  }
}

type Progress = { received: number; total: number };
let current: Progress | null = null;
let owner: symbol | null = null;
const listeners = new Set<() => void>();
export const boardTransfer = {
  snapshot: () => current,
  subscribe(listener: () => void) {
    listeners.add(listener);
    return () => {
      listeners.delete(listener);
    };
  },
};

/** A late transfer cannot overwrite the next connection's progress. */
export function beginBoardTransfer(total: number) {
  const id = Symbol();
  owner = id;
  const update = (received: number | null) => {
    if (owner !== id) return;
    current = received === null ? null : { received, total };
    if (received === null) owner = null;
    for (const listener of listeners) listener();
  };
  update(0);
  return update;
}
