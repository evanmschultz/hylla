/**
 * A screenshot pasted or picked beside a text box (the thought bar, a comment).
 * It is held here until the text is sent; then the server saves it beside the
 * md and the text carries a Markdown image link to it. Only the picture types
 * the server takes are accepted, and the size limit is said in full when a
 * picture is over it.
 */

import { useId, useRef } from "react";
import { Button } from "@/components/ui/button";

/** The types the server saves and serves; anything else is refused before it is sent. */
export const PICTURE_TYPES: Readonly<Record<string, string>> = {
  "image/png": "png",
  "image/jpeg": "jpg",
  "image/gif": "gif",
  "image/webp": "webp",
};
/** The server's limit (server.py MAX_UPLOAD), checked here first so a refusal names the size at once. */
export const PICTURE_MAX_BYTES = 10 * 1024 * 1024;

export interface HeldPicture {
  readonly name: string;
  readonly type: string;
  readonly size: number;
  /** The bytes, base64, as the server takes them. */
  readonly data: string;
  /** A local preview of it. */
  readonly url: string;
}

function mb(bytes: number): string {
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

/** Reads a file into a held picture, or says why it cannot be one. */
export async function holdPicture(file: File): Promise<HeldPicture> {
  if (!(file.type in PICTURE_TYPES)) {
    throw new Error(`“${file.name || "That file"}” is not a png, jpg, gif or webp picture. Nothing was added.`);
  }
  if (file.size > PICTURE_MAX_BYTES) {
    throw new Error(`The picture is ${mb(file.size)}. The limit is ${mb(PICTURE_MAX_BYTES)}. Nothing was added.`);
  }
  const buf = new Uint8Array(await file.arrayBuffer());
  let bin = "";
  for (let i = 0; i < buf.length; i += 0x8000) bin += String.fromCharCode(...buf.subarray(i, i + 0x8000));
  return { name: file.name || `pasted.${PICTURE_TYPES[file.type]}`, type: file.type, size: file.size, data: btoa(bin), url: URL.createObjectURL(file) };
}

/** The first file a paste carries, if any: a pasted screenshot arrives as one. */
export function pastedFile(e: React.ClipboardEvent): File | null {
  const files = e.clipboardData?.files;
  return files && files.length > 0 ? files[0] : null;
}

export function PictureAttach({
  held,
  busy,
  onHold,
  onRefuse,
  onDrop,
  where,
}: {
  held: HeldPicture | null;
  busy: boolean;
  onHold: (p: HeldPicture) => void;
  onRefuse: (why: string) => void;
  onDrop: () => void;
  /** "the thought" or "the comment": named on the button for a screen reader. */
  where: string;
}): React.ReactElement {
  const inputId = useId();
  const input = useRef<HTMLInputElement>(null);
  return (
    <div className="flex shrink-0 items-center gap-2">
      <input
        ref={input}
        id={inputId}
        type="file"
        accept={Object.keys(PICTURE_TYPES).join(",")}
        className="sr-only"
        tabIndex={-1}
        aria-hidden="true"
        onChange={(e) => {
          const f = e.target.files?.[0];
          e.target.value = "";
          if (f) holdPicture(f).then(onHold, (err: unknown) => onRefuse(err instanceof Error ? err.message : String(err)));
        }}
      />
      {held ? (
        <span className="flex items-center gap-1 rounded-xl border px-1.5 py-0.5 text-sm" data-testid="held-picture">
          <img src={held.url} alt="" className="size-8 rounded object-cover" />
          <span className="max-w-[8rem] truncate">{held.name}</span>
          <Button type="button" size="xs" variant="ghost" onClick={onDrop} aria-label={`Remove the picture from ${where}`}>
            Remove
          </Button>
        </span>
      ) : (
        <Button
          type="button"
          size="sm"
          variant="outline"
          className="h-10"
          inactive={busy}
          onClick={() => input.current?.click()}
          aria-label={`Picture: add a screenshot to ${where}`}
        >
          Picture
        </Button>
      )}
    </div>
  );
}
