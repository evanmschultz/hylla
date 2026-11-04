// This runs in the webview as well as the setup oracle tests.
export function terminalTypingSurface(terminalId: number): HTMLElement | null {
  const visible = (el: Element): el is HTMLElement => {
    const style = getComputedStyle(el);
    return (
      el.isConnected &&
      el.getClientRects().length > 0 &&
      style.visibility === "visible" &&
      style.display !== "none" &&
      !el.closest('[inert], [aria-hidden="true"]')
    );
  };
  const active = document.querySelector(
    '[data-tab-activation][aria-pressed="true"]',
  );
  if (!active?.getAttribute("title")?.endsWith(` ${terminalId}`)) return null;
  const panes = [...document.querySelectorAll("[data-pane-leaf]")].filter(
    visible,
  );
  if (panes.length !== 1) return null;
  const pane = panes[0];
  let workspace: Element | null = pane.parentElement;
  while (workspace && !workspace.querySelector("[data-ai-input-bar]")) {
    workspace = workspace.parentElement;
  }
  if (!workspace) return null;
  const prompts = [
    ...workspace.querySelectorAll(
      '[data-ai-input-bar] .cm-content[contenteditable="true"]',
    ),
  ].filter(visible);
  if (prompts.length === 1) return prompts[0];
  if (prompts.length > 1) return null;
  const grids = [
    ...pane.querySelectorAll<HTMLTextAreaElement>(".xterm-helper-textarea"),
  ].filter((el) => visible(el) && !el.disabled);
  return grids.length === 1 ? grids[0] : null;
}
