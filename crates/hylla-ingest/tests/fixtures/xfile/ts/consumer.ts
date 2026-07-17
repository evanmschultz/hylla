// xfile ts fixture: plain, aliased, namespace(glob), and default imports plus a
// local shadow of the imported `make`.
import { make } from "./index";
import { make as build } from "./models";
import * as models from "./models";
import root from "./defaultexp";

export function run(): number {
  const make = 5; // shadows the imported `make` at this site
  return make + build().id + models.make().id + root();
}
