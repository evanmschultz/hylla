import { writeSync } from "node:fs";

/**
 * Stands in for the wrapper dying in the middle of a report: it writes part of
 * one report line on the stop pipe and exits 9, starting nothing.
 */
writeSync(3, '{"ended":{"co');
process.exit(9);
