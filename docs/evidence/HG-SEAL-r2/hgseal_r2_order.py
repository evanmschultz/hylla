import json, glob, os
D = "/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/46-2026-09-09-harness-generation"
recs = {json.load(open(f))["id"]: json.load(open(f)) for f in glob.glob(os.path.join(D, "*.json"))}
def closure(n):
    seen = set(); st = [n]
    while st:
        x = st.pop()
        for b in recs[x].get("blocked_by", []):
            if b in recs and b not in seen:
                seen.add(b); st.append(b)
    return seen
c = closure("HG-X2")
print("HG-X2 closure leaves", sorted(i for i in c if recs[i]["kind"] == "build"))
for x in ("HG-J2", "HG-R2", "HG-W2", "HG-A2", "HG-SEAL", "HG3-ADMIN"):
    print("X2 behind", x, x in c)
print("HG-SEAL status", recs["HG-SEAL"]["status"], "risky", recs["HG-SEAL"].get("risky"))
