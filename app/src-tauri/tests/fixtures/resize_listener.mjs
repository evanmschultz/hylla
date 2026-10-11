// A full-screen program that redraws the way ink does (and so Claude Code):
// only when Node reports a resize, and Node reports one only when the size it
// reads differs from the size it last saw.
//
// Run with `flood` it first prints more than a test fanout's replay ring
// keeps, so a viewer's replay of it is cut.

const out = process.stdout;
out.write('\x1b[?1049h\x1b[?1002h\x1b[?1006h');
out.on('resize', () => out.write(`resized-${out.columns}x${out.rows}\n`));
if (process.argv.includes('flood')) {
  out.write('history line\n'.repeat(100000));
}
out.write(`ready-${6 * 7}\n`);
// Keeps the program running, as a full-screen program waits on its user.
setInterval(() => {}, 1 << 30);
