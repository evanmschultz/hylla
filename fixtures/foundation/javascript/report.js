import { cubeVolume } from "./geometry.js";

export function volumeReport(side) {
  return `volume=${cubeVolume(side)}`;
}
