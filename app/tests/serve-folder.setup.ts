import { afterAll } from "vitest";
import { releaseServeFolder } from "./serve-folder";

// A vitest worker ends without the process `exit` event, so the serve folder
// a test file took is removed here, when that file is done.
afterAll(releaseServeFolder);
