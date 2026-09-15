SRC = "/private/tmp/claude-501/-Users-evanschultz-Developer-hylla-hylla-main/8a4d2c23-3928-47a8-93ff-483092322b04/scratchpad/pf_r_parents.py"
src = open(SRC).read()
subs = [
    ('**(vd.get("optionalDependencies") or {})}', '**(vd.get("optionalDependencies") or {}), **{k: v for k, v in (vd.get("peerDependencies") or {}).items() if k not in (vd.get("dependencies") or {})}}'),
    ('direct = {name: spec for _, name, spec, _ in d["direct"]}', 'direct = {name: spec for _, name, spec, _ in d["direct"]}\ndirect_exact = {(name, ver.split("(")[0]) for _, name, spec, ver in d["direct"]}'),
    ('    if n in direct:\n        cons.append', '    if (n, cur) in direct_exact:\n        cons.append'),
    ('r["direct"] = n in direct', 'r["direct"] = (n, cur) in direct_exact'),
    ('"REFRESHABLE-UNDER-PARENTS" if n not in direct else', '"REFRESHABLE-UNDER-PARENTS" if (n, cur) not in direct_exact else'),
    ('"PARENT-BLOCKED" if n not in direct else "SPEC-BLOCKED"\n    elif best is None', '"PARENT-BLOCKED" if (n, cur) not in direct_exact else "SPEC-BLOCKED"\n    elif best is None'),
    ('    else:\n        r["disp2"] = "PARENT-BLOCKED" if n not in direct else "SPEC-BLOCKED"', '    else:\n        r["disp2"] = "PARENT-BLOCKED" if (n, cur) not in direct_exact else "SPEC-BLOCKED"'),
]
for a, b in subs:
    c = src.count(a)
    assert c == 1, (c, a)
    src = src.replace(a, b)
exec(compile(src, SRC, "exec"))
