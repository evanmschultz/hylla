// @vitest-environment jsdom

import { createHyllaClient } from "@/lib/hylla";
import { ThemeProvider } from "@/modules/theme";
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import {
  cleanup,
  render as renderInto,
  screen,
  waitFor,
} from "@testing-library/react";
import type { ReactElement } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { EditorPane } from "./EditorPane";
import { forgetLinkedFiles, linkFile } from "./lib/linkedFiles";
import { MediaView } from "./MediaView";

// The editor, its document reader, the theme and Hylla's own client run for
// real. Only the desktop answers, through Tauri's own IPC mock, at the true
// boundary. Installed before any module loads: some listen as they import.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC(() => null, { shouldMockEvents: true });
});

const render = (ui: ReactElement) =>
  renderInto(<ThemeProvider>{ui}</ThemeProvider>);

/** A PNG's first bytes: enough to be a picture's, and no text. */
const PNG = new Uint8Array([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);
const PATH = "/Users/someone/project/shots/choice-01.png";

let reads: string[];
/** What the desktop's file read says the file is. */
let readAs: "binary" | "text";
beforeEach(() => {
  reads = [];
  readAs = "binary";
  mockWindows("main");
  mockIPC(
    (cmd, args) => {
      switch (cmd) {
        case "fs_read_file":
          return readAs === "binary"
            ? { kind: "binary", size: PNG.byteLength }
            : {
                kind: "text",
                content: "%PDF-1.4\n1 0 obj\n<< /Type /Catalog >>\nendobj\n",
                size: 44,
                mtime: 0,
                version: "v1",
              };
        case "hylla_attachment_read": {
          const { attachmentId, offset } = args as {
            attachmentId: string;
            offset: number;
          };
          reads.push(attachmentId);
          return PNG.slice(offset).buffer;
        }
        default:
          return null;
      }
    },
    { shouldMockEvents: true },
  );
  URL.createObjectURL = vi.fn(() => "blob:hylla/choice-01");
  URL.revokeObjectURL = vi.fn();
});
afterEach(async () => {
  cleanup();
  // Unmounting unlistens asynchronously; the mocks it calls must still exist.
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
  forgetLinkedFiles();
  vi.unstubAllEnvs();
});

/** A card's file, linked as the card opens it: read by its attachment id. */
function linkFromCard(): void {
  const client = createHyllaClient({ transport: { kind: "tauri" } });
  linkFile(PATH, {
    mediaType: "image/png",
    read: () => client.attachmentRead("attachment-1", PNG.byteLength),
  });
}

describe("a picture opened from a card, in the editor (DL-456)", () => {
  it("on the phone, shows the bytes read over the link, never a phone path", async () => {
    vi.stubEnv("MODE", "mobile");
    linkFromCard();
    render(<EditorPane path={PATH} />);
    const img = await screen.findByRole("img", { name: "choice-01.png" });
    expect(img.getAttribute("src")).toBe("blob:hylla/choice-01");
    expect(reads).toEqual(["attachment-1"]);
  });

  it("on the desktop, reads it the same way: one viewer on both devices", async () => {
    linkFromCard();
    render(<EditorPane path={PATH} />);
    const img = await screen.findByRole("img", { name: "choice-01.png" });
    expect(img.getAttribute("src")).toBe("blob:hylla/choice-01");
    expect(reads).toEqual(["attachment-1"]);
  });

  it("on the phone, hands a card's PDF bytes from the link to Hylla's PDF view", async () => {
    vi.stubEnv("MODE", "mobile");
    const pdfPath = "/Users/someone/project/papers/twelve-pages.pdf";
    const client = createHyllaClient({ transport: { kind: "tauri" } });
    linkFile(pdfPath, {
      mediaType: "application/pdf",
      read: () => client.attachmentRead("attachment-2", PNG.byteLength),
    });
    // pdf.js is the one thing outside Hylla here; it is stood in for at
    // its own seam, and is handed exactly the bytes the link returned.
    const opened: number[][] = [];
    render(
      <MediaView
        path={pdfPath}
        kind="pdf"
        engine={async (data) => {
          opened.push([...new Uint8Array(data)]);
          return {
            pageCount: 0,
            page: () => new Promise(() => {}),
            text: async () => [],
            close() {},
          };
        }}
      />,
    );
    await screen.findByTestId("editor-pdf");
    await waitFor(() => expect(opened).toEqual([[...PNG]]));
    expect(reads).toEqual(["attachment-2"]);
  });

  // A PDF written in plain ASCII reads back as text, and was shown as its
  // source in the code editor; a PDF is always shown as pages.
  it("shows a PDF whose bytes are all text as a PDF, never as its source", async () => {
    readAs = "text";
    const pdfPath = "/Users/someone/project/papers/twelve-pages.pdf";
    const client = createHyllaClient({ transport: { kind: "tauri" } });
    linkFile(pdfPath, {
      mediaType: "application/pdf",
      read: () => client.attachmentRead("attachment-3", PNG.byteLength),
    });
    const { container } = render(<EditorPane path={pdfPath} />);
    await screen.findByTestId("editor-pdf");
    expect(container.querySelector(".cm-content")).toBeNull();
    expect(reads).toEqual(["attachment-3"]);
  });

  // The phone's own camera writes HEIC. The card's thumbnail drew it while
  // the viewer said "Binary file": the viewer only knew the PNG family.
  it.each([
    ["/Users/someone/project/shots/6-photo.heic", "image/heic"],
    ["/Users/someone/project/shots/6-photo.HEIF", "image/heif"],
  ])("on the phone, shows a card's %s as a picture", async (path, type) => {
    vi.stubEnv("MODE", "mobile");
    const client = createHyllaClient({ transport: { kind: "tauri" } });
    linkFile(path, {
      mediaType: type,
      read: () => client.attachmentRead("attachment-4", PNG.byteLength),
    });
    render(<EditorPane path={path} />);
    const name = path.split("/").pop() ?? path;
    const img = await screen.findByRole("img", { name });
    expect(img.getAttribute("src")).toBe("blob:hylla/choice-01");
    expect(screen.queryByText("Binary file")).toBeNull();
    expect(reads).toEqual(["attachment-4"]);
  });

  // The type read off the bytes is the truth; a name may carry no extension.
  it("shows a card's file as a picture by its sniffed type, whatever its name", async () => {
    vi.stubEnv("MODE", "mobile");
    const path = "/Users/someone/project/shots/IMG_0042";
    const client = createHyllaClient({ transport: { kind: "tauri" } });
    linkFile(path, {
      mediaType: "image/heic",
      read: () => client.attachmentRead("attachment-5", PNG.byteLength),
    });
    render(<EditorPane path={path} />);
    await screen.findByRole("img", { name: "IMG_0042" });
    expect(screen.queryByText("Binary file")).toBeNull();
  });

  it("on the phone, says it cannot show a picture no card links", async () => {
    vi.stubEnv("MODE", "mobile");
    render(<EditorPane path={PATH} />);
    const alert = await screen.findByRole("alert");
    expect(alert.getAttribute("data-tone")).toBe("error");
    expect(screen.queryByRole("img")).toBeNull();
    await waitFor(() => expect(reads).toEqual([]));
  });
});
