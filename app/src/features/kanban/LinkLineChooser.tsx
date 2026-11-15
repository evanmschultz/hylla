/**
 * The `[[` picker's line chooser (DL-644 item 4): the lines of one file are
 * picked before it is linked, as a comment is picked inside its card.
 */

import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import type {
  HyllaClient,
  LinkCandidate,
  LinkProbe,
  LinkRequestTarget,
} from "@/lib/hylla";
import {
  type KeyboardEvent,
  type ReactElement,
  useEffect,
  useId,
  useLayoutEffect,
  useRef,
  useState,
} from "react";

export function baseName(path: string): string {
  return path.split("/").pop() || path;
}

/** The words an error carries, or a plain line when it carries none. */
export function wordsOf(e: unknown): string {
  return e instanceof Error && e.message !== ""
    ? e.message
    : "That did not work, and the app could not say why.";
}

type Probed =
  | { kind: "reading" }
  | { kind: "read"; probe: LinkProbe }
  | { kind: "refused"; words: string };

/** Picks lines of one file before it is linked (DL-644 item 4). */
export function LineChooser({
  client,
  file,
  phone,
  onLink,
  onBack,
}: {
  client: HyllaClient;
  file: Extract<LinkCandidate, { kind: "file" }>;
  phone: boolean;
  onLink: (label: string, target: LinkRequestTarget) => void;
  onBack: () => void;
}): ReactElement {
  const id = useId();
  const name = baseName(file.relative);
  const [probed, setProbed] = useState<Probed>({ kind: "reading" });
  const [first, setFirst] = useState("");
  const [last, setLast] = useState("");
  const [wrong, setWrong] = useState<string | null>(null);
  const firstField = useRef<HTMLInputElement | null>(null);
  const back = useRef<HTMLButtonElement | null>(null);
  useEffect(() => {
    let live = true;
    client.linkProbe(file.path).then(
      (probe) => live && setProbed({ kind: "read", probe }),
      (e: unknown) => live && setProbed({ kind: "refused", words: wordsOf(e) }),
    );
    return () => {
      live = false;
    };
  }, [client, file.path]);
  // In the commit that draws the fields: until it moves, focus is in the
  // search box, hidden behind them, and a key pressed meanwhile goes there.
  useLayoutEffect(() => {
    if (probed.kind === "read") firstField.current?.focus();
    else if (probed.kind === "refused") back.current?.focus();
  }, [probed.kind]);

  const link = (): void => {
    if (probed.kind !== "read") return;
    const count = probed.probe.lines;
    const s = first.trim() === "" ? null : Number(first);
    const e = last.trim() === "" ? null : Number(last);
    if (s === null && e === null) {
      onLink(name, { kind: "file", path: file.path });
      return;
    }
    const start = s ?? e ?? 0;
    const end = e ?? s ?? 0;
    if (
      !Number.isInteger(start) ||
      !Number.isInteger(end) ||
      start < 1 ||
      end > count
    ) {
      setWrong(`This file has lines 1 to ${count}.`);
      return;
    }
    if (start > end) {
      setWrong("The first line must come before the last.");
      return;
    }
    onLink(start === end ? `${name} L${start}` : `${name} L${start}–${end}`, {
      kind: "file",
      path: file.path,
      lines: { start, end },
    });
  };
  // Return in a line field links; it never sends the item the box is in.
  const onFieldKey = (e: KeyboardEvent<HTMLInputElement>): void => {
    if (e.key === "Enter") {
      e.preventDefault();
      link();
    }
  };
  const field = phone ? "min-h-11" : "";
  const backButton = (
    <Button
      ref={back}
      type="button"
      variant="outline"
      size={phone ? "touch" : "default"}
      onClick={onBack}
    >
      Back
    </Button>
  );

  if (probed.kind === "reading") {
    return (
      <p role="status" className="px-3 py-2 text-body text-muted-foreground">
        Reading {name}…
      </p>
    );
  }
  if (probed.kind === "refused") {
    return (
      <div className="flex flex-col gap-2 p-2">
        <p
          role="alert"
          data-tone="error"
          className="text-body text-destructive"
        >
          {probed.words}
        </p>
        <div>{backButton}</div>
      </div>
    );
  }
  const { probe } = probed;
  return (
    <fieldset className="flex min-w-0 flex-col gap-2 p-2">
      <legend className="float-left mb-2 w-full text-label font-bold">
        Lines of {name}
      </legend>
      {probe.place === "untracked" && (
        <p className="text-body">
          Not committed. If this file changes, this link can't show these lines.
          Commit it to keep them.
        </p>
      )}
      {probe.place === "copied_in" && (
        <p className="text-body">Copied in: it is outside the project.</p>
      )}
      {probe.commit !== undefined && (
        <p className="text-body">
          {`Pinned to commit ${probe.commit.slice(0, 7)} on ${probe.branch}.`}
        </p>
      )}
      {probe.uncommitted_edits && (
        <p className="text-body">
          Your uncommitted edits are not in this link.
        </p>
      )}
      <p className="text-small text-muted-foreground">
        Adds to this card's files. It has {probe.lines}{" "}
        {probe.lines === 1 ? "line" : "lines"}; leave both empty for the whole
        file.
      </p>
      <div className="flex flex-wrap items-end gap-3">
        <div className="flex flex-col gap-1">
          <Label htmlFor={`${id}-first`}>First line</Label>
          <Input
            ref={firstField}
            id={`${id}-first`}
            type="number"
            inputMode="numeric"
            min={1}
            max={probe.lines}
            value={first}
            onChange={(e) => {
              setFirst(e.target.value);
              setWrong(null);
            }}
            onKeyDown={onFieldKey}
            className={`w-28 ${field}`}
          />
        </div>
        <div className="flex flex-col gap-1">
          <Label htmlFor={`${id}-last`}>Last line</Label>
          <Input
            id={`${id}-last`}
            type="number"
            inputMode="numeric"
            min={1}
            max={probe.lines}
            value={last}
            onChange={(e) => {
              setLast(e.target.value);
              setWrong(null);
            }}
            onKeyDown={onFieldKey}
            className={`w-28 ${field}`}
          />
        </div>
      </div>
      {wrong !== null && (
        <p
          role="alert"
          data-tone="error"
          className="text-body text-destructive"
        >
          {wrong}
        </p>
      )}
      <div className="flex flex-wrap gap-2">
        <Button type="button" size={phone ? "touch" : "default"} onClick={link}>
          Link these lines
        </Button>
        {backButton}
      </div>
    </fieldset>
  );
}
