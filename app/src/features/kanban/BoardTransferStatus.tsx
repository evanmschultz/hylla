import { boardTransfer } from "@/lib/remote/boardTransfer";
import { useSyncExternalStore } from "react";

export function BoardTransferStatus() {
  const value = useSyncExternalStore(
    boardTransfer.subscribe,
    boardTransfer.snapshot,
  );
  if (!value) return null;
  const mb = (bytes: number) => (bytes / 1_000_000).toFixed(1);
  return (
    <p role="status">
      Loading board: {mb(value.received)} of {mb(value.total)} MB
    </p>
  );
}
