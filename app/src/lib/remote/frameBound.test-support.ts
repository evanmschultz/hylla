/**
 * The frame bound the desktop ships (`tuning.max_frame_bytes` in
 * `crates/hylla-settings/seed/phone_link.json`), for specs that speak frames
 * without a real ADMIT. `rpc-vectors.json` carries it, and the desktop's
 * `frames.rs` vector test holds that value to the shipped seed.
 */

import { max_frame_bytes } from "./rpc-vectors.json";

export const SHIPPED_MAX_FRAME: number = max_frame_bytes;
