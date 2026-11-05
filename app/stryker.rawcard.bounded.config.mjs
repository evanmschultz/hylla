import rawcard from "./stryker.rawcard.config.mjs";

export default {
  ...rawcard,
  vitest: {
    ...rawcard.vitest,
    configFile: "vitest.rawcard.config.ts",
  },
};
