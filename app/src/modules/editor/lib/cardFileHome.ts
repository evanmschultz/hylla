import { createContext } from "react";

/**
 * Where back goes from a card's file whose card is not open, once nothing is
 * before it, as after a relaunch: the board, where its card is. Its own small
 * module, so the app shell gives it without loading the file viewer.
 */
export const CardFileHome = createContext<(() => void) | null>(null);
