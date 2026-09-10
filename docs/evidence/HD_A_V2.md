# Pointer

The round-2 falsification verdict for `HD-A-v2` is in
`docs/evidence/HD_A_V2_PLAN_QA_FALSIFICATION_R2.md`, and its full text is also a comment on the
`HD-A-v2-plan-qa-falsification-r2` record.

This file exists because `node.py outcome` accepted an evidence path that did not resolve, and an
outcome is write-once — so the broken reference cannot be corrected in place. It is a pointer, not
a second copy: there is one verdict and it lives at the path above.
