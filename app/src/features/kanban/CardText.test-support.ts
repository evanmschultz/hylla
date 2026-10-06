/**
 * What an element says, leaving out each rendered/raw switch in it: tests
 * that read a thread's words are about the words, not the switch's own.
 */
export function wordsOf(el: Element): string {
  const copy = el.cloneNode(true) as Element;
  for (const sw of copy.querySelectorAll("[data-markdown-view]")) sw.remove();
  return copy.textContent ?? "";
}
