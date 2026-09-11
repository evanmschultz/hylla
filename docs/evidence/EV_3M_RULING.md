# DEV RULING 2026-09-10 — no reader sees another session's unfinished work at MVP

**The question escalated:** should Hylla's editable default let an ordinary reader explicitly request
another editing session's unfinished changes, or require committed changes?

**RULED: MVP DOES NOT ALLOW READS MID-WRITE.** A reader waits for the session to be finished and
closed. Two parts to the developer's reasoning, both load-bearing:

**(1) If the user is working correctly, the situation should be rare by construction.** Parallel work
belongs on separate branches — git branches AND Hylla branches — so two efforts touching the same
material at once is already the wrong shape. The read-isolation rule is not the primary defence; the
branch is.

**(2) A "reader" here is QA-shaped, and QA grades finished work.** The branch is finished and closed
before review; ingest cannot happen against an open write session. Reviewing work in flight invites a
verdict formed without the context the author had not yet supplied — and a wrong verdict stops work
for a reason that was never real.

**ROADMAP, NOT MVP, and wanted rather than merely tolerated:** a "look in" capability while a session
is in flight has real value, and users may want it. It is deferred because the failure mode is easy
and expensive — a reader acting on half-written state, lacking context, blocking something that was
fine. If it ships later it ships as a DECLARED capability like everything else, never as compiled
behaviour.

**WHAT THIS DOES NOT DECIDE.** Nothing here makes the isolation a compiled constant. HYLLA §1 still
governs: the behaviour is the shipped DEFAULT DECLARATION, and a user who declares otherwise gets what
they declared, with Hylla enforcing it. An unconditional compiled isolation preference would satisfy
this ruling's outcome and violate the first rule, which is exactly the trade DL-196/DL-197 forbid.

**LIKELY CONSEQUENCE FOR `MD-27y`, flagged rather than assumed:** if a reader may not see mid-write
state, then "blocked because another session holds an unfinished edit" is a REFUSAL, and a refusal a
caller must act on differently from a genuine changed-underneath-me conflict. That pushes toward
distinguishability. It does not by itself choose between a structured reason field and a separate
variant, and DL-71(b) still explicitly chose the shared variant — so `MD-27y` remains open.

*Falsifiable: a production read path returning another session's uncommitted working rows at MVP; an
isolation preference compiled in such that a user declaration cannot override it.*
