SRC = "/private/tmp/claude-501/-Users-evanschultz-Developer-hylla-hylla-main/8a4d2c23-3928-47a8-93ff-483092322b04/scratchpad/pf_r_render.py"
src = open(SRC).read()
for a, b in [('"%s=%s" % b for b in r["blocked_by"]', '"%s=%s" % tuple(b) for b in r["blocked_by"]'),
             ('"%s=%s" % (p, rg) for p, rg in r["parents"]', '"%s=%s" % (p, rg) for p, rg in r["parents"]')]:
    assert src.count(a) == 1, a
    src = src.replace(a, b)
exec(compile(src, SRC, "exec"))
