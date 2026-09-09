# FROZEN TERMINAL-BLOCKER INVENTORY — cascade 40 (AP-T)

Measured at `5fe66758fbe90fee8fc062c49bf4a33992025d77`.

A terminal blocker is a record with status `failed` whose id appears in the `blocked_by` of
at least one record in the same directory whose status is neither `complete` nor `failed`.
Membership is a FUNCTION of live dependent status and moves as nodes transition, so this
artifact is only true at the SHA above. Re-derive before relying on it.

**121 blockers across 23 directories.**

## 01-2026-08-09-t0-eviction — 11

- `T0-D1-c` (build, verdict=BLOCKED) blocks `T0-D1-c-build-qa-falsification`, `T0-D1-c-build-qa-proof`
- `T0-D1-plan-qa-falsification-r2` (qa-falsification, verdict=refuted) blocks `T0-SEAL`
- `T0-D1-plan-qa-proof-r2` (qa-proof, verdict=refuted) blocks `T0-SEAL`
- `T0-D2-e1b-plan-qa-falsification-r2` (qa-falsification, verdict=refuted) blocks `T0-SEAL`
- `T0-D2-e1r-plan-qa-falsification-r2` (qa-falsification, verdict=refuted) blocks `T0-SEAL`
- `T0-D2-e2b-build-qa-falsification` (qa-falsification, verdict=refuted) blocks `T0-C4`
- `T0-D2-e3-build-qa-falsification` (qa-falsification, verdict=refuted) blocks `T0-C4`
- `T0-D2-plan-qa-falsification-r2` (qa-falsification, verdict=refuted) blocks `T0-SEAL`
- `T0-D2-plan-qa-proof-r2` (qa-proof, verdict=refuted) blocks `T0-SEAL`
- `T0-plan-qa-falsification-r2` (qa-falsification, verdict=refuted) blocks `T0-A0`, `T0-B0`, `T0-SEAL`
- `T0-plan-qa-proof-r2` (qa-proof, verdict=refuted) blocks `T0-A0`, `T0-B0`, `T0-SEAL`

## 03-2026-08-10-emb-batch — 13

- `EB-B1-plan-qa-falsification` (qa-falsification, verdict=refuted) blocks `EB-SEAL`
- `EB-B1-plan-qa-proof` (qa-proof, verdict=refuted) blocks `EB-SEAL`
- `EB-B10` (build, verdict=BLOCKED) blocks `EB-B10-build-qa-falsification`, `EB-B10-build-qa-proof`
- `EB-B1c` (build, verdict=FAILED) blocks `EB-B1`, `EB-R3d`, `EB-R4a`
- `EB-B1c-build-qa-falsification` (qa-falsification, verdict=REFUTED) blocks `EB-C1`
- `EB-B1h-build-qa-falsification-r2` (qa-falsification, verdict=refuted) blocks `EB-C1`
- `EB-B4c-build-qa-falsification` (qa-falsification, verdict=refuted) blocks `EB-C1`
- `EB-B4d-build-qa-falsification` (qa-falsification, verdict=refuted) blocks `EB-C1`
- `EB-B4f` (build, verdict=refuted) blocks `EB-B4f-build-qa-falsification`, `EB-B4f-build-qa-proof`
- `EB-B5-build-qa-falsification` (qa-falsification, verdict=refuted) blocks `EB-C1`
- `EB-B5b-build-qa-falsification` (qa-falsification, verdict=refuted) blocks `EB-C1`
- `EB-plan-qa-falsification` (qa-falsification, verdict=refuted) blocks `EB-SEAL`
- `EB-plan-qa-proof` (qa-proof, verdict=refuted) blocks `EB-SEAL`

## 05-2026-08-24-tooling — 2

- `TL-plan-qa-falsification` (qa-falsification, verdict=refuted) blocks `TL-SEAL`
- `TL-plan-qa-proof` (qa-proof, verdict=refuted) blocks `TL-SEAL`

## 07-2026-08-24-seal-enforce — 3

- `SE-B27` (build, verdict=BLOCKED) blocks `SE-B27-build-qa-falsification`, `SE-B27-build-qa-proof`
- `SE-B28-build-qa-falsification` (qa-falsification, verdict=refuted) blocks `SE-C1`
- `SE-B38-build-qa-falsification` (qa-falsification, verdict=refuted) blocks `SE-C1`

## 08-2026-08-24-seal-migrate — 2

- `SM-plan-qa-falsification` (qa-falsification, verdict=refuted) blocks `SM-SEAL`
- `SM-plan-qa-proof` (qa-proof, verdict=refuted) blocks `SM-SEAL`

## 09-2026-08-25-toolgate — 3

- `TG-F4-build-qa-falsification` (qa-falsification, verdict=refuted) blocks `TG-C2`
- `TG-F7` (build, verdict=FAILED) blocks `TG-F8`
- `TG-F7-build-qa-falsification` (qa-falsification, verdict=REFUTED) blocks `TG-C2`

## 12-2026-08-27-mvp-parallel — 2

- `MP-plan-qa-falsification-r2` (qa-falsification, verdict=refuted) blocks `MP-SEAL`
- `MP-plan-qa-proof-r2` (qa-proof, verdict=refuted) blocks `MP-SEAL`

## 14-2026-08-28-temporal-proof — 12

- `TP-2-A-11-S1-D2-1-plan-qa-proof-r4` (qa-proof, verdict=refuted) blocks `TP-SEAL`
- `TP-2-A-11-S1-D2-2-plan-qa-proof-r4` (qa-proof, verdict=refuted) blocks `TP-SEAL`
- `TP-2-A-11-S1-D2-3-plan-qa-proof-r4` (qa-proof, verdict=refuted) blocks `TP-SEAL`
- `TP-2-A-8e-1` (build, verdict=REFUTED by the falsification lens. the returning-seam test can pass while production run_ingest keeps its existing inline construction, so the test proves the extraction rather than the injection.) blocks `TP-2-A-8e-1-build-qa-falsification`, `TP-2-A-8e-1-build-qa-proof`
- `TP-2-A-8e-2` (build, verdict=REFUTED by the falsification lens. the LiveFeApi-to-pipeline handoff has no observable seam inside this droplet's declared scope.) blocks `TP-2-A-8e-2-build-qa-falsification`, `TP-2-A-8e-2-build-qa-proof`
- `TP-2-A-8e-3` (build, verdict=REFUTED by the falsification lens. the devserver cannot observe a private LiveFeApi field and is not ordered behind any behavioural assertion that would expose it.) blocks `TP-2-A-8e-3-build-qa-falsification`, `TP-2-A-8e-3-build-qa-proof`
- `TP-2-A-8e-4` (build, verdict=REFUTED by the falsification lens. the Tauri state erases LiveFeApi behind Arc<dyn FeApi>, so the frontier is unreachable from that host, and the record separately miscounts its injected-cascade tests.) blocks `TP-2-A-8e-4-build-qa-falsification`, `TP-2-A-8e-4-build-qa-proof`
- `TP-2-A-8f-2` (build, verdict=(none)) blocks `TP-2-A-8f-2-build-qa-falsification`, `TP-2-A-8f-2-build-qa-proof`
- `TP-2-A-8f-plan-qa-proof-r4` (qa-proof, verdict=refuted) blocks `TP-SEAL`
- `TP-2-A-plan-qa-proof-r7` (qa-proof, verdict=refuted) blocks `TP-SEAL`
- `TP-2-plan-qa-proof-r5` (qa-proof, verdict=refuted) blocks `TP-SEAL`
- `TP-plan-qa-proof-r5` (qa-proof, verdict=refuted) blocks `TP-SEAL`

## 17-2026-08-28-mv-defects — 3

- `MD-27c` (build, verdict=refuted) blocks `MD-27c-build-qa-falsification`, `MD-27c-build-qa-proof`
- `MD-27v` (build, verdict=FAILED) blocks `MD-27u`, `MD-27y`
- `MD-9c` (build, verdict=(none)) blocks `MD-9c-build-qa-falsification`

## 18-2026-08-29-d25 — 11

- `D25-ASM-plan-qa-falsification` (qa-falsification, verdict=refuted) blocks `D25-SEAL`
- `D25-ASM-plan-qa-falsification-r2` (qa-falsification, verdict=refuted) blocks `D25-SEAL`
- `D25-R2` (build, verdict=supported) blocks `D25-PIN2`, `D25-R3`
- `D25-R3P-plan-qa-falsification-r2` (qa-falsification, verdict=refuted) blocks `D25-SEAL`
- `D25-R3c` (build, verdict=refuted) blocks `D25-R3`, `D25-S3c`
- `D25-plan-qa-falsification-r7` (qa-falsification, verdict=refuted) blocks `D25-SEAL`
- `SRC-6-plan-qa-falsification` (qa-falsification, verdict=refuted) blocks `D25-SEAL`
- `SRC-6-plan-qa-falsification-r2` (qa-falsification, verdict=refuted) blocks `D25-SEAL`
- `SRC-7-plan-qa-falsification` (qa-falsification, verdict=refuted) blocks `D25-SEAL`
- `SRC-7-plan-qa-falsification-r2` (qa-falsification, verdict=refuted) blocks `D25-SEAL`
- `SRC-7-plan-qa-proof` (qa-proof, verdict=refuted) blocks `D25-SEAL`

## 20-2026-08-30-temporal-range — 13

- `TR-CLOSE-plan-qa-falsification-r2` (qa-falsification, verdict=refuted) blocks `TR-SEAL`
- `TR-CLOSE-plan-qa-proof-r2` (qa-proof, verdict=refuted) blocks `TR-SEAL`
- `TR-FILTER-plan-qa-falsification-r2` (qa-falsification, verdict=refuted) blocks `TR-SEAL`
- `TR-INDEX-plan-qa-falsification-r2` (qa-falsification, verdict=refuted) blocks `TR-SEAL`
- `TR-INDEX-plan-qa-proof-r2` (qa-proof, verdict=refuted) blocks `TR-SEAL`
- `TR-MONO-plan-qa-falsification-r2` (qa-falsification, verdict=refuted) blocks `TR-SEAL`
- `TR-RENAME-plan-qa-falsification-r2` (qa-falsification, verdict=refuted) blocks `TR-SEAL`
- `TR-RENAME-plan-qa-proof-r2` (qa-proof, verdict=refuted) blocks `TR-SEAL`
- `TR-SCOPE-plan-qa-falsification-r2` (qa-falsification, verdict=refuted) blocks `TR-SEAL`
- `TR-SEAL-plan-qa-falsification-r2` (qa-falsification, verdict=refuted) blocks `TR-SEAL`
- `TR-SEAL-plan-qa-proof-r2` (qa-proof, verdict=refuted) blocks `TR-SEAL`
- `TR-plan-qa-falsification-r2` (qa-falsification, verdict=refuted) blocks `TR-SEAL`
- `TR-plan-qa-proof-r2` (qa-proof, verdict=refuted) blocks `TR-SEAL`

## 23-2026-08-31-cascade-writes — 2

- `CW-N19-build-qa-proof` (qa-proof, verdict=refuted) blocks `CW-GATE-ARM`
- `CW-N29q` (build, verdict=FAILED) blocks `CW-N29s`

## 25-2026-08-31-doc-ingest-defects — 4

- `DD-DOC-FIX-build-qa-proof` (qa-proof, verdict=refuted) blocks `DD-DOC-FIX-build-qa-falsification-r2`
- `DD-DOC-FIX3-build-qa-proof` (qa-proof, verdict=refuted) blocks `DD-DOC-FIX3-build-qa-falsification-r2`
- `DD-DOC-FIX4-build-qa-proof` (qa-proof, verdict=refuted) blocks `DD-DOC-FIX4-build-qa-falsification-r2`
- `DD-DOC-FIX8-build-qa-falsification` (qa-falsification, verdict=refuted) blocks `DD-DOC-FIX9-build-qa-falsification`, `DD-DOC-FIX9-build-qa-proof`

## 26-2026-08-31-tool-doc-parity — 1

- `TDP-SEAL4` (seal, verdict=refuted) blocks `TDP-MARK`, `TDP-SKIP`

## 28-2026-08-31-prompt-templates — 2

- `PT-plan-qa-falsification-r3` (qa-falsification, verdict=refuted) blocks `PT-SEAL`
- `PT-plan-qa-falsification-r4` (qa-falsification, verdict=refuted) blocks `PT-SEAL`

## 29-2026-09-01-endpoint-validity — 3

- `EV-2b` (build, verdict=refuted) blocks `EV-INTEGRITY`
- `EV-CASDRIFT` (build, verdict=FAILED) blocks `EV-CASDRIFT-build-qa-falsification`, `EV-CASDRIFT-build-qa-proof`
- `EV-OVERLAP-VEC-e` (build, verdict=FAILED) blocks `EV-OVERLAP-VEC-f`

## 30-2026-09-02-spawn-marker-scope — 2

- `SMS-plan-qa-falsification-r2` (qa-falsification, verdict=refuted) blocks `SMS-SEAL2`
- `SMS-plan-qa-proof-r2` (qa-proof, verdict=refuted) blocks `SMS-SEAL2`

## 31-2026-09-02-e2e-corpus-race — 3

- `ECR-62` (build, verdict=refuted) blocks `ECR-36`
- `ECR-63` (build, verdict=refuted) blocks `ECR-36`
- `HS-6-build-qa-falsification` (qa-falsification, verdict=refuted) blocks `HS-7-build-qa-proof`

## 32-2026-09-06-remediation — 14

- `RM-A10-plan-qa-falsification-r2` (qa-falsification, verdict=refuted) blocks `RM-SEAL`
- `RM-A10-plan-qa-proof-r2` (qa-proof, verdict=refuted) blocks `RM-SEAL`
- `RM-AR-plan-qa-falsification-r2` (qa-falsification, verdict=refuted) blocks `RM-SEAL`
- `RM-AR-plan-qa-proof-r2` (qa-proof, verdict=refuted) blocks `RM-SEAL`
- `RM-B-plan-qa-falsification-r3` (qa-falsification, verdict=refuted) blocks `RM-SEAL`
- `RM-B-plan-qa-proof-r3` (qa-proof, verdict=refuted) blocks `RM-SEAL`
- `RM-C-plan-qa-falsification-r3` (qa-falsification, verdict=refuted) blocks `RM-SEAL`
- `RM-C-plan-qa-proof-r3` (qa-proof, verdict=refuted) blocks `RM-SEAL`
- `RM-D-plan-qa-falsification-r3` (qa-falsification, verdict=refuted) blocks `RM-SEAL`
- `RM-D-plan-qa-proof-r3` (qa-proof, verdict=refuted) blocks `RM-SEAL`
- `RM-E-plan-qa-falsification-r3` (qa-falsification, verdict=refuted) blocks `RM-SEAL`
- `RM-F-plan-qa-falsification-r3` (qa-falsification, verdict=refuted) blocks `RM-SEAL`
- `RM-plan-qa-falsification-r2` (qa-falsification, verdict=refuted) blocks `RM-SEAL`
- `RM-plan-qa-proof-r2` (qa-proof, verdict=refuted) blocks `RM-SEAL`

## 33-2026-09-06-writer-supersede — 1

- `WS-plan-qa-falsification` (qa-falsification, verdict=refuted) blocks `WS-SEAL`

## 34-2026-09-06-devserver-cors — 2

- `CORS-plan-qa-falsification-r2` (qa-falsification, verdict=refuted) blocks `CORS-SEAL`
- `CORS-plan-qa-proof-r2` (qa-proof, verdict=refuted) blocks `CORS-SEAL`

## 35-2026-09-06-dogfood-cockpit — 8

- `DC-A-plan-qa-falsification-r2` (qa-falsification, verdict=refuted) blocks `DC-SEAL`
- `DC-A-plan-qa-proof-r2` (qa-proof, verdict=refuted) blocks `DC-SEAL`
- `DC-B-plan-qa-falsification-r2` (qa-falsification, verdict=refuted) blocks `DC-SEAL`
- `DC-B-plan-qa-proof-r2` (qa-proof, verdict=refuted) blocks `DC-SEAL`
- `DC-C-plan-qa-falsification-r2` (qa-falsification, verdict=refuted) blocks `DC-SEAL`
- `DC-C-plan-qa-proof-r2` (qa-proof, verdict=refuted) blocks `DC-SEAL`
- `DC-plan-qa-falsification-r2` (qa-falsification, verdict=refuted) blocks `DC-SEAL`
- `DC-plan-qa-proof-r2` (qa-proof, verdict=refuted) blocks `DC-SEAL`

## 36-2026-09-06-space-corpus-binding — 4

- `SB-A-plan-qa-falsification-r2` (qa-falsification, verdict=refuted) blocks `SB-SEAL`
- `SB-A-plan-qa-proof-r2` (qa-proof, verdict=refuted) blocks `SB-SEAL`
- `SB-B-plan-qa-falsification-r2` (qa-falsification, verdict=refuted) blocks `SB-SEAL`
- `SB-B-plan-qa-proof-r2` (qa-proof, verdict=refuted) blocks `SB-SEAL`
