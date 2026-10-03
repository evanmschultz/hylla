function isDirectChild(path: string, folder: string): boolean {
  const prefix = folder.endsWith("/") ? folder : `${folder}/`;
  return (
    path.length > prefix.length &&
    path.startsWith(prefix) &&
    !path.slice(prefix.length).includes("/")
  );
}

/**
 * The folder the phone's file list shows: from the root, follow open folders
 * one child at a time and stop at the last. The open set is the single record
 * of where the reader is, so whatever restores, prunes or adds to it (a
 * reopened drawer, a deleted folder, a new file made inside a folder) moves
 * the list with it and nothing has to be kept in step.
 */
export function drillFolder(root: string, open: ReadonlySet<string>): string {
  let folder = root;
  for (;;) {
    let next: string | null = null;
    for (const path of open) {
      if (isDirectChild(path, folder)) {
        next = path;
        break;
      }
    }
    if (next === null) return folder;
    folder = next;
  }
}
