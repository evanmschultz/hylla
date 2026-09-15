"""Falsifier controls for the 4320-minute strict gate: overrides that force a younger-than-72h zod."""
import sys
sys.path.insert(0, "/private/tmp/claude-501/-Users-evanschultz-Developer-hylla-hylla-main/8a4d2c23-3928-47a8-93ff-483092322b04/scratchpad/pfip")
import s4_matrix as m

m.VARIANTS["X1-young-exact"] = (m.POLICY + m.OVR_BUMP + "  zod: 4.6.2\n" + m.ALLOW, True)
m.VARIANTS["X2-young-disttag"] = (m.POLICY + m.OVR_BUMP + "  zod: latest\n" + m.ALLOW, True)
m.VARIANTS["X3-young-disttag-nostrict"] = ("minimumReleaseAge: 4320\nminimumReleaseAgeStrict: false\n" + m.OVR_BUMP + "  zod: latest\n" + m.ALLOW, True)
ver = sys.argv[1]
for n in sys.argv[2:]:
    m.show(m.run(ver, n))
