/**
 * Types `text` into `target` with the events a person's keyboard makes in
 * WebKit, key by key: keydown, then keypress, then the text and its `input`,
 * each only while the page left the step before it alone. A page that turns
 * a keydown into text itself, as xterm does, cancels it and gets no second
 * copy. Shifted keys are a US layout's.
 *
 * Self-contained, with no closure over this module: the WebDriver helper
 * sends its source into the page to run there.
 */
export function typeLikeAKeyboard(target: Element, text: string): void {
  const SHIFTED = '~!@#$%^&*()_+{}|:"<>?';
  const UNSHIFTED = "`1234567890-=[]\\;',./";
  const SIGN_CODES: Record<string, number> = {
    "`": 192,
    "-": 189,
    "=": 187,
    "[": 219,
    "]": 221,
    "\\": 220,
    ";": 186,
    "'": 222,
    ",": 188,
    ".": 190,
    "/": 191,
  };
  for (const ch of text) {
    const at = SHIFTED.indexOf(ch);
    const base = at >= 0 ? UNSHIFTED[at] : ch.toLowerCase();
    const shiftKey = at >= 0 || (ch !== base && ch.toUpperCase() === ch);
    let keyCode = 0;
    let code = "";
    if (/^[a-z]$/.test(base)) {
      keyCode = base.toUpperCase().charCodeAt(0);
      code = `Key${base.toUpperCase()}`;
    } else if (/^[0-9]$/.test(base)) {
      keyCode = base.charCodeAt(0);
      code = `Digit${base}`;
    } else if (ch === " ") {
      keyCode = 32;
      code = "Space";
    } else if (base in SIGN_CODES) {
      keyCode = SIGN_CODES[base];
    }
    const key = {
      key: ch,
      code,
      shiftKey,
      bubbles: true,
      cancelable: true,
      composed: true,
    };
    const typed = target.dispatchEvent(
      new KeyboardEvent("keydown", { ...key, keyCode, which: keyCode }),
    );
    const charCode = ch.charCodeAt(0);
    if (
      typed &&
      target.dispatchEvent(
        new KeyboardEvent("keypress", {
          ...key,
          keyCode: charCode,
          charCode,
          which: charCode,
        }),
      )
    ) {
      // The browser's own insertion where it has one, so the caret, undo and
      // a framework's change tracking all see a real edit.
      const inserted =
        typeof document.execCommand === "function" &&
        document.execCommand("insertText", false, ch);
      if (
        !inserted &&
        (target instanceof HTMLTextAreaElement ||
          target instanceof HTMLInputElement)
      ) {
        target.setRangeText(
          ch,
          target.selectionStart ?? target.value.length,
          target.selectionEnd ?? target.value.length,
          "end",
        );
        target.dispatchEvent(
          new InputEvent("input", {
            inputType: "insertText",
            data: ch,
            bubbles: true,
            composed: true,
          }),
        );
      }
    }
    target.dispatchEvent(
      new KeyboardEvent("keyup", { ...key, keyCode, which: keyCode }),
    );
  }
}

/**
 * A WebDriver script body typing its first argument into what has focus,
 * with `typeLikeAKeyboard`'s events.
 */
export const KEYSTROKE_SCRIPT = `(${typeLikeAKeyboard.toString()})(document.activeElement || document.body, arguments[0]); return true;`;
