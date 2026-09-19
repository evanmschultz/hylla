import { useState } from "react";

export interface PanelProps {
  title: string;
  onClose(): void;
}

export function Panel({ title, onClose }: PanelProps) {
  const [open, setOpen] = useState(true);
  if (!open) {
    return null;
  }
  return (
    <section aria-label={title}>
      <svg:rect width={10} />
      <button
        type="button"
        onClick={() => {
          setOpen(false);
          onClose();
        }}
      >
        Close
      </button>
    </section>
  );
}

export class Counter {
  count = 0;

  increment(): number {
    this.count += 1;
    return this.count;
  }
}
