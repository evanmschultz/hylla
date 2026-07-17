// xfile ts fixture: import through a tsconfig `paths` alias (@app/* -> ./*),
// which resolves only when the tsconfig mapping is honored.
import { helper } from "@app/helpers";

export const aliased = helper();
