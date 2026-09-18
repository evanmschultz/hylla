// Slice-one screen: proves the bundled page loaded. HM-B2 replaces this with
// the board-URL declaration view and the hosted board iframe.
const statusLine = document.querySelector<HTMLParagraphElement>("#status");
if (statusLine === null) {
  throw new Error("index.html is missing #status");
}
statusLine.textContent = "No board declared yet.";
