let recorders = 0;

/**
 * While a new binding is being recorded, every key belongs to the recorder:
 * a global shortcut that fired first would swallow the very keys being set.
 * Returns the release.
 */
export function beginShortcutRecording(): () => void {
  recorders += 1;
  let released = false;
  return () => {
    if (released) return;
    released = true;
    recorders -= 1;
  };
}

export function isRecordingShortcut(): boolean {
  return recorders > 0;
}
