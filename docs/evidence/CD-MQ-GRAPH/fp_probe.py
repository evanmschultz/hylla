import sys
a, b, c = 0.1, 0.2, 0.3
fwd = (a + b) + c
rev = (c + b) + a
print("fwd", repr(fwd), "rev", repr(rev), "bit_equal", fwd == rev)
print("two_operand_commutative", (a + b) == (b + a))
m = sys.float_info.max
print("max_plus_max", m + m)
s = m + m
print("strength_ratio", s / s)
print("neg_zero_ge_zero", -0.0 >= 0.0, "neg_zero_eq_zero", -0.0 == 0.0)
