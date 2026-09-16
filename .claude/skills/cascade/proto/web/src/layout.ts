/**
 * A force simulation needs a starting configuration and nothing else: the forces decide the
 * drawing. Seeding is therefore the whole of layout here.
 *
 * Two properties are load-bearing. The scatter is a DISC, because a square seed leaves corner
 * mass the repulsion has to unwind before anything reads, and the settled shape is round anyway.
 * The generator is SEEDED, because an unseeded scatter redraws differently on every reload and a
 * reader cannot tell a data change from a coin flip.
 */

/** Small, fast, fully determined by its seed. */
function mulberry32(seed: number): () => number {
  let a = seed >>> 0;
  return (): number => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = Math.imul(a ^ (a >>> 15), 1 | a);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

/**
 * `sqrt` on the radius is what keeps the scatter even: sampling radius linearly piles points at
 * the centre, and the simulation then spends its energy unpicking that instead of finding
 * structure.
 *
 * `radiusFraction` is the caller's estimate of the settled extent. Seeding far from it is not
 * wrong, only slow: the forces spend their first seconds travelling rather than resolving
 * structure, and whatever is on screen while they travel is what a reader judges the view by.
 */
export function seedDisc(
  count: number,
  spaceSize: number,
  radiusFraction = 0.42,
  seed = 1,
): Float32Array {
  const random = mulberry32(seed);
  const centre = spaceSize / 2;
  const radius = spaceSize * radiusFraction;
  const positions = new Float32Array(count * 2);
  for (let i = 0; i < count; i++) {
    const angle = random() * Math.PI * 2;
    const r = radius * Math.sqrt(random());
    positions[i * 2] = centre + r * Math.cos(angle);
    positions[i * 2 + 1] = centre + r * Math.sin(angle);
  }
  return positions;
}
