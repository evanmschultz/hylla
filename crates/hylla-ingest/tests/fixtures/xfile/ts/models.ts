// xfile ts fixture: base module owning `make` (the canonical target).
export interface Widget {
  id: number;
}

export function make(): Widget {
  return { id: 1 };
}
