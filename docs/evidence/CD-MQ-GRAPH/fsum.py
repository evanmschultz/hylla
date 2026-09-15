a, b, c = 0.1, 0.2, 0.3
fwd = (a + b) + c
rev = (c + b) + a
print("fwd", repr(fwd), fwd.hex())
print("rev", repr(rev), rev.hex())
print("equal", fwd == rev)
print("two-entry commutative", (a + b) == (b + a))
m = 1.7976931348623157e308
print("max+max", m + m)
