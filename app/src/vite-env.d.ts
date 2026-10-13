/// <reference types="vite/client" />

interface ImportMetaEnv {
  /** `on` or `off`; `vite.config.ts` refuses anything else and defaults `off`. */
  readonly VITE_HYLLA_AI_CHAT: "on" | "off";
}
