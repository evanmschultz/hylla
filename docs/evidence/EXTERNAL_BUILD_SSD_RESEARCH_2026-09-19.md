# External build-scratch SSD for cargo target dirs — research 2026-09-19

Research only. Nothing bought, nothing changed on the system, no git writes. Access date for every URL: **2026-09-19**.
Evidence tools: graphify 1 call (`query_graph` "cargo target dir build disk external SSD", locator only, not relevant to hardware); Context7 2 calls (`resolve-library-id cargo` → `/websites/doc_rust-lang_cargo`, `query-docs` "build.target-dir config and CARGO_TARGET_DIR…").

## 0. The host (executed probe, this machine)

`system_profiler SPHardwareDataType SPThunderboltDataType` (serials filtered out):
- "Model Name: MacBook Pro", "Model Identifier: Mac14,6", "Chip: Apple M2 Max", "Memory: 64 GB".
- Three buses, each "Speed: Up to 40 Gb/s" (Receptacles 1, 2, 3). **No Thunderbolt 5 host.**
- Apple spec page (PRIMARY, https://support.apple.com/en-us/111340, "MacBook Pro (14-inch, 2023) - Tech Specs"): "Three Thunderbolt 4 (USB-C) ports with support for: Charging, DisplayPort, Thunderbolt 4 (up to 40Gb/s), USB 4 (up to 40Gb/s)."
- Internal disk (`df -h /`): 926Gi container, 54Gi free. macOS 26.6.2 (`sw_vers`). cargo/rustc 1.98.1.

**FINDING (not asked, load-bearing):** `/Volumes/HyllaBuild` already exists and is mounted — `diskutil info`: "Device Node: /dev/disk3s7", "File System Personality: APFS", "Device Location: Internal", "Solid State: Yes". It is an APFS volume in the **internal** container, so it isolates *space accounting* but gives **zero** wear relief to the internal SSD. Anything already pointed at it is still writing to the internal NAND.

Consequence for every recommendation below: a TB5 device runs at 40 Gb/s on this Mac, so ~3–3.8 GB/s is the ceiling. TB5 hardware is only worth its premium as future-proofing.

## 1. Interface choice

| Claim | Verdict | Source · quote |
|---|---|---|
| USB 3.2 Gen 2×2 (20 Gb/s) runs at only 10 Gb/s on Apple silicon | VERIFIED (SECONDARY, measured-practitioner) | Eclectic Light, hoakley, 2024-12-25, https://eclecticlight.co/2024/12/25/how-your-intel-mac-can-use-usb-3-2-gen-2x2-drives-at-full-speed/ — "Try this to a Thunderbolt 4 / USB4 port on an Apple silicon Mac … and all you'll see for the USB 3.2 Gen 2×2 SSD is 10 Gb/s, or 1.0 GB/s" |
| NVMe-over-Thunderbolt/USB4 gets TRIM by default under APFS | VERIFIED (SECONDARY) | Eclectic Light, 2025-11-13, https://eclecticlight.co/2025/11/13/does-that-ssd-trim-and-why-is-it-important/ — "Those with faster NVMe interfaces, including those connected by Thunderbolt 3-5 or USB4, should Trim by default when they're formatted in APFS." |
| APFS/HFS+ only Trim NVMe-interface SSDs | VERIFIED (SECONDARY) | Eclectic Light, 2024-04-09, https://eclecticlight.co/2024/04/09/which-external-drives-have-trim-and-smart-support/ — "APFS and HFS+ will only Trim SSDs with an NVMe interface." |
| SMART only over Thunderbolt/USB4, not USB 3.x | VERIFIED (SECONDARY) | same URL — "macOS can only access SMART indicators over FireWire, Thunderbolt and USB4 connections, and not over USB 3.x or earlier." |
| An ASM2464PD USB4 enclosure gets Trim + SMART on Apple silicon | VERIFIED (SECONDARY) | same URL, on OWC Express 1M2 — "runs in USB4 40 Gbps mode, with full support for both Trim and SMART indicators" |
| ASM2464PD supports UNMAP, PCIe Gen4 x4 | VERIFIED (PRIMARY) | ASMedia product page, https://www.asmedia.com.tw/product/802zX91Yw3tsFgm4/C64ZX59yu4sY1GW5.html — "USB4/Thunderbolt to PCIe/NVMe Accessory controller"; "PCI Express Gen4 x4"; "UNMAP Command Set" |
| `trimforce` does not help USB/TB NVMe | VERIFIED (PRIMARY, local man page `man trimforce`) | "trimforce enables sending TRIM commands to third-party drives attached to an AHCI controller." — AHCI = SATA only. |
| Whether macOS sends UNMAP to a USB 3.x (UAS) NVMe enclosure | UNVERIFIED — sources disagree | Eclectic Light 2023 search snippet: "There's doubt over whether Macs can send a TRIM command to any SSD … connected via USB rather than Thunderbolt." Not fetched verbatim. Treat USB 3.x as *no reliable TRIM*. |
| Random 4K / QD1 latency: TB/USB4 vs USB 3.2 | UNVERIFIED | Only forum numbers found (MacRumors threads via search); no primary measured source retrieved. INFERENCE: TB/USB4 tunnels PCIe so the drive is native NVMe to macOS; USB 3.x adds a UAS/SCSI translation layer. Not quantified here. |

**Ruling for this workload:** Thunderbolt 4 / USB4 40 Gb/s NVMe only. USB 3.2 Gen 2 / Gen 2×2 is out: capped at ~1 GB/s on this Mac, no SMART, TRIM not reliable. For a drive written 100–400 GB/day with heavy create/delete churn, TRIM is what keeps write amplification and long-term speed in check — INFERENCE, standard SSD behaviour, not re-measured here.

## 2. Why TLC with DRAM, not QLC

- QLC after the SLC cache fills: PC Gamer review of Crucial P3 Plus 2TB (QLC), https://www.pcgamer.com/crucial-p3-plus-2tb-review-benchmark-performance/ — search snippet: "Once you get through the SLC cache, performance drops to just 90MB/s write speed". **PARTIAL:** WebFetch returned truncated content, so the verbatim sentence was not confirmed.
- TLC reference drives stay at 1.4–3 GB/s after cache (below). INFERENCE: cargo writes in bursts (link steps, `.rlib`/`.rmeta`, incremental dirs) and rarely fills a 190–240 GB cache in one burst. The bigger QLC risks for this job are endurance (QLC TBW ratings are typically much lower — not re-verified here) and a collapse to double-digit MB/s during a full-workspace rebuild or a coverage run.
- DRAM: both recommended drives ship with 2 GB of DRAM (below). Whether HMB works through a TB/USB4 PCIe tunnel on macOS: UNVERIFIED. Buying a DRAM drive makes the question moot.

## 3. Components (DIY path)

### Enclosures
| Model | Controller | On this Mac (40 Gb/s) | Price | Evidence |
|---|---|---|---|---|
| **OWC Express 1M2 80G** | Intel **JHL9480 "Barlow Ridge"** (TB5) | OWC: "Thunderbolt 4: Up to 3800MB/s"; reviewer on M1 Pro: "almost 3,500 MB/s up and down" | **$219** enclosure-only | PRIMARY https://www.owc.com/solutions/express-1m2-80g ("USB4 80Gb/s", "patented heat-dissipating design with aircraft-grade aluminum heatsink", fanless, "2-year OWC Limited Warranty" enclosure-only). SECONDARY https://techaeris.com/2026/02/08/owc-express-1m2-80g-review/ ("Barlow Ridge (JHL9480)", "$219 USD"). AppleInsider 2025-08-20 https://appleinsider.com/articles/25/08/20/owcs-express-1m2-80g-is-a-blisteringly-fast-portable-ssd ("$219", configured "from $349 for 1TB") |
| **OWC Express 1M2** (40 Gb/s) | ASMedia **ASM2464PD** | OWC: "approximately 3189MB/s" on Apple silicon USB4 | **$80–120** enclosure-only (list $119.99; Amazon $79.99 deal, March 2026, search snippet only) | PRIMARY https://www.owc.com/solutions/express-1m2 ("USB4, Thunderbolt 5, Thunderbolt 4, Thunderbolt 3, and USB-C" compatible; "without thermal throttling" is an OWC claim; "2-year OWC Limited Warranty for enclosure only"). Prices: search-only, UNVERIFIED as current. |

INFERENCE: the 80G's Intel TB5 controller makes a real Thunderbolt link to a TB4 host rather than ASMedia's USB4 tunnel, which is why OWC quotes ~3.8 GB/s for it against ~3.2 GB/s for the ASM2464PD model on Apple silicon. Both are passive aluminium designs. Neither was thermally measured here under a sustained 30-minute write: UNVERIFIED.

### NVMe drives (TLC + DRAM, 5-year warranty)
| Drive | TBW 1TB / 2TB | DRAM | NAND | Post-SLC write | Price (retail snapshot) |
|---|---|---|---|---|---|
| **WD_BLACK SN850X** | **600 / 1,200** | 2 GB DDR4 (SECONDARY, search only) | "SANDISK® TLC 3D NAND" | ~1.5 GB/s (search snippet, UNVERIFIED) | 1TB **$248.50**, 2TB **$389.99** |
| **Samsung 990 PRO** | **600 / 1,200** | "1GB LPDDR4" / "2GB LPDDR4" | "Samsung V-NAND TLC" | 1.4–3.0 GB/s depending on source (see below) | 1TB **$319**, 2TB **$389.99** |

- SN850X datasheet (PRIMARY, Sandisk, dated "July 2025"), https://documents.sandisk.com/content/dam/asset-library/en_us/assets/public/sandisk/product/internal-drives/wd-black-ssd/data-sheet-wd-black-sn850x-nvme-ssd.pdf — row "ENDURANCE⁵ (TBW)": 4,800 / 2,400 / 1,200 / 600 for 8/4/2/1 TB; "LIMITED WARRANTY⁶ 5 Years"; footnote "5 years or Max Endurance (TBW) limit, whichever occurs first." StorageReview (SECONDARY) https://www.storagereview.com/review/wd-black-sn850x-ssd-review agrees: "600 TBW … for the 1TB, 1,200 TBW (2TB) and 2,400 TBW (4TB)".
- 990 PRO datasheet Rev 1.0 (PRIMARY), https://download.semiconductor.samsung.com/resources/data-sheet/Samsung_NVMe_SSD_990_PRO_Datasheet_Rev.1.0.pdf — "TBW 600TB | 1,200TB", "Period 5 years limited", "DRAM Cache Memory 1GB LPDDR4 | 2GB LPDDR4", "Supporting Features TRIM (Required OS support), Garbage Collection, S.M.A.R.T".
- 990 PRO post-cache, sources disagree: ssd-tester.com (fetched) https://ssd-tester.com/samsung_990_pro_2tb.html — "230 GB approx." cache, then "an average write speed of 2,968 MB/s"; TechPowerUp (search snippet only — 403 on fetch) https://www.techpowerup.com/review/samsung-990-pro-2-tb/6.html — 187 GB cache, then "1.7 GB/s"; Tom's Hardware (search snippet only) https://www.tomshardware.com/reviews/samsung-990-pro-ssd-review/2 — "around 1.4 GBps". Every figure is ≥ ~45% of the TB4 ceiling.
- **990 PRO known issue:** launch firmware 0B2QJXD7 caused accelerated health decline, and 1B2QJXD7 stops it without undoing damage already done. Puget Systems (SECONDARY) 2023-03-14, https://www.pugetsystems.com/blog/2023/03/14/samsung-990-pro-critical-firmware-update/ — quoting a Samsung moderator: "the new firmware only stops the problem from continuing" / "it cannot undo any damage that has already been done." A 2026 Samsung community thread titled "Performance Degradation After 7B2QJXD7 Firmware Upgrade" exists (search hit), but the fetch returned 403: **UNVERIFIED**. Updating 990 PRO firmware needs Samsung Magician; whether that works on macOS through an enclosure is UNVERIFIED. INFERENCE: this tips the DIY pick toward the SN850X.
- Prices: cheapestssd.com (SECONDARY), "Updated September 19, 2026", https://cheapestssd.com/wd-black-sn850x/. Context: NAND prices roughly doubled in 2025–26 (search summary citing TrendForce/IDC, not fetched: UNVERIFIED detail), so prices move week to week.

## 4. Prebuilt drives

| Drive | Interface | On this Mac | Sustained | TBW / warranty | Price | Notes |
|---|---|---|---|---|---|---|
| **OWC Envoy Ultra** 2TB | TB5 | "consistent read/write speeds right around 3,000MB/s" (M1 Max, TB4) | OWC: "write speeds will drop to around 1,350MB/s for the 2TB model and 1,700MB/s for the 4TB model" | TBW not published — UNVERIFIED | **$330** 2TB, $549 4TB | MacRumors review 2025-07-31, https://www.macrumors.com/review/owc-envoy-ultra/ |
| **LaCie Rugged SSD Pro5** 2TB | TB5 | Tom's: on a USB4/TB4 port (Windows) "slower than recent native USB4 drives" | not retrieved | not retrieved | **$329** 2TB, $529 4TB | Tom's Hardware best-external list (search snippet), https://www.tomshardware.com/reviews/best-external-hard-drive-ssd,5987.html |
| **SanDisk Professional PRO-G40** | TB3 + USB 3.2 Gen 2 | TB3: 2,700/1,900 MB/s rated | StorageReview: "2,510MB/s write" (4-thread seq) | "Limited 5-year warranty"; TBW not published | launch MSRP "$299.99 (1TB) and $449.99 (2TB)"; current price UNVERIFIED | Internal "WD Black SN750E" (PCIe 3). StorageReview https://www.storagereview.com/review/sandisk-professional-pro-g40-review. **Not** on the 2023 affected-model list below |
| Samsung T9 | "USB 3.2 Gen 2x2 (20Gbps)" | **10 Gb/s ≈ 1 GB/s** (§1) | — | "Five (5) Year Limited Warranty", where typical use means "four (4) hours of operation per day" | — | PRIMARY datasheet https://download.semiconductor.samsung.com/resources/data-sheet/samsung_portable_ssd_t9_datasheet_rev1_0.pdf. **AVOID for this job**: USB path and the 4 h/day warranty basis |
| Crucial X10 Pro | USB 3.2 Gen 2×2 | 10 Gb/s on Mac | ~800 MB/s after ~315 GB (search snippet, not fetched) | — | — | **AVOID**, same reason |

### SanDisk Extreme / Extreme Pro 2023 data loss — status
- **VERIFIED (PRIMARY)**, Sandisk support article (published "June 22, 2023; last updated August 13, 2026"), https://support-en.sandisk.com/app/answers/detailweb/a_id/50818 — "We have identified a firmware issue that can cause some drives to unexpectedly disconnect from a computer." Affected: Extreme Portable **4TB (SDSSDE61-4T00)**; Extreme PRO Portable **1TB (SDSSDE81-1T00), 2TB (SDSSDE81-2T00), 4TB (SDSSDE81-4T00)**; WD My Passport SSD 4TB (WDBAGF0040BGY).
- **Was it fixed? REFUTED as "fixed", on the evidence retrieved.** The Register, 2023-08-17, https://www.theregister.com/2023/08/17/western_digital_sandisk_ssd_lawsuit/ — the complaint: "While Western Digital appears to have attempted to fix the issue with a firmware update, it does not appear to have fixed the issue." NAS Compares 2023-07-13 (https://nascompares.com/2023/07/13/wd-sandisk-extreme-pro-and-wd-my-passport-ssd-failures-what-happened/): "the firmware update doesn't seem to have fully addressed the problem", and it cites a hardware root cause, a "flawed soldering process" (the Attingo analysis). Plaintiffs' firm page (SECONDARY) https://www.sgtlaw.com/cases/sandisk-extreme-solid-state-drive-defect-litigation shows **no settlement**. Litigation status as of 2026: UNVERIFIED.
- Note: the request said "Extreme 4TB". The affected list also covers **Extreme PRO 1/2/4TB**. **AVOID the whole Extreme / Extreme PRO Portable V2 line for this job.**

## 5. Capacity and endurance arithmetic (INFERENCE from the TBW figures above)

100–400 GB/day ≈ 36–146 TB/year of host writes.
- 1 TB (600 TBW): ~4.1 years at 400 GB/day, ~16 years at 100 GB/day.
- 2 TB (1,200 TBW): ~8.2 years at 400 GB/day, ~33 years at 100 GB/day.
- TBW scales linearly with capacity on both drives (datasheets). A 2 TB drive holding a 150–250 GB scratch cap also keeps ~85–90% free space for wear-levelling and SLC cache, which lowers write amplification. General SSD behaviour, not measured here.
- The 5-year warranty ends at "5 years or Max Endurance (TBW) limit, whichever occurs first". At 400 GB/day a 1 TB drive passes 600 TBW in about 4.1 years, before the 5 years are up. A 2 TB drive does not.
- **Verdict: buy 2 TB.** 1 TB is enough space, but 2 TB doubles endurance and warranty headroom for about $140 more on the SN850X (today's snapshot).

## 6. Setup notes (commands are NOT executed; the operator runs them)

- Format APFS (a plain APFS container on a GUID scheme). Disk Utility, or `diskutil eraseDisk APFS HyllaScratch GPT diskN` after confirming N with `diskutil list external`. Double-check N: an erase is destructive.
- Spotlight off: `sudo mdutil -i off /Volumes/HyllaScratch`. Local man page: "-i on | off  Sets the indexing status for the provided volumes to on or off."
- Time Machine: `sudo tmutil addexclusion -p /Volumes/HyllaScratch` (man: "Configure an exclusion that tells Time Machine not to back up a file, directory, or volume"). Whether TM already skips external volumes by default: UNVERIFIED, so exclude explicitly.
- Sleep: `pmset disksleep` is documented as "disk spindown timer" (local man page), so it targets spinning disks. Effect on an NVMe enclosure: UNVERIFIED. The enclosure's own link power management (ASMedia lists "link power management") could cause first-access stalls: UNVERIFIED, measure before tuning. Don't change pmset without a measured stall.
- Verify TRIM after the first mount: System Information → Thunderbolt/USB4 or NVMExpress should show "TRIM Support: Yes". Or, per Eclectic Light (2025-11-13): `log show --debug --last boot --predicate "processID == 0" | grep trim`.
- Cable: use a certified Thunderbolt 4 (or TB5) cable, ~1 m, not the drive's bundled cable. Eclectic Light https://eclecticlight.co/2024/02/24/how-to-evaluate-an-external-ssd/ — "a certified (marked) Thunderbolt 4 cable that you trust, with a length of around 1 metre (3 feet)". Passive TB4 up to 2 m keeps 40 Gb/s (search summary; Apple store page fetch returned no content: UNVERIFIED primary).
- Cargo (Context7 `/websites/doc_rust-lang_cargo`, build-cache + config pages): "To change the location of the target-dir, you can set the `CARGO_TARGET_DIR` environment variable, the `build.target-dir` config value, or the `--target-dir` command-line flag. To change the location of the build-dir, you can set the `CARGO_BUILD_BUILD_DIR` environment variable or the `build.build-dir` config value."
- Fail-loud property: `/Volumes` is `root drwxr-xr-x` (probe). If the drive is not mounted, a non-root cargo cannot create `/Volumes/HyllaScratch/...`, so the build fails loudly instead of silently landing on the internal disk. INFERENCE from the permissions; not executed.
- **FORK FOR THE ORCHESTRATOR:** HYLLA.md §2.1/§11 fix `GATE_TARGET=/private/tmp/hylla-gate` and `/private/tmp/hylla-gate-tauri` as the standing gate dirs (DL-167). Moving them to an external volume is a policy/doc change: either re-point the variable, or symlink the standing path to the external drive. The developer or the orchestrator rules which; this report does not.

## 7. Ranked recommendation

1. **BEST: OWC Express 1M2 80G ($219) + WD_BLACK SN850X 2TB ($390) ≈ $610.** True Thunderbolt link (JHL9480) at ~3.5–3.8 GB/s on this TB4 Mac, TRIM and SMART over TB, TLC + DRAM, 1,200 TBW, 5-year warranty, and it runs at 6 GB/s on a future TB5 Mac. The SN850X is preferred over the 990 PRO because of the 990 PRO's firmware history and the unverified macOS firmware-update route.
2. **GOOD VALUE: OWC Express 1M2 40G (ASM2464PD, $80–120) + SN850X 2TB ($390) ≈ $470–510.** ~3.2 GB/s on Apple silicon, TRIM and SMART confirmed over USB4 by Eclectic Light. Same drive, same endurance. Drop to the SN850X 1TB ($249, 600 TBW) only if the budget forces it.
3. **PREBUILT, if no DIY: OWC Envoy Ultra 2TB ($330).** ~3.0 GB/s on TB4, ~1.35 GB/s after cache. **TBW unpublished**, so its endurance cannot be verified the way the DIY build's can. The PRO-G40 (TB3, PCIe 3, 5-year warranty) is an older but proven alternative; its current price is unverified.
4. **AVOID:** SanDisk Extreme / Extreme PRO Portable V2 (the 2023 disconnect/data-loss line, no verified hardware fix); any USB 3.2 Gen 2×2 drive (T9, X10 Pro: 10 Gb/s on this Mac, no SMART, TRIM unreliable, and T9's warranty assumes 4 h/day use); any QLC drive; any SATA-in-USB drive (no Trim by default).
5. **Already on the machine:** `/Volumes/HyllaBuild` is on the **internal** SSD (`disk3s7`, "Device Location: Internal"). It provides no wear relief.

## 8. SELF-AUDIT

| # | Claim | Backing call | Label |
|---|---|---|---|
| 1 | M2 Max, 3× 40 Gb/s TB4/USB4, no TB5 | Bash system_profiler; WebFetch support.apple.com/111340 | VERIFIED |
| 2 | HyllaBuild is an internal APFS volume | Bash `diskutil info` | VERIFIED |
| 3 | Gen 2×2 → 10 Gb/s on Apple silicon | WebFetch eclecticlight 2024-12-25 | VERIFIED (SECONDARY) |
| 4 | NVMe over TB/USB4 Trims by default under APFS | WebFetch eclecticlight 2025-11-13 | VERIFIED (SECONDARY) |
| 5 | SMART only over TB/USB4 | WebFetch eclecticlight 2024-04-09 | VERIFIED (SECONDARY) |
| 6 | ASM2464PD: PCIe Gen4 x4, UNMAP | WebFetch asmedia.com.tw | VERIFIED (PRIMARY) |
| 7 | trimforce = AHCI only | Bash `man trimforce` | VERIFIED (PRIMARY, local) |
| 8 | macOS sends UNMAP over USB 3.x | search snippet only | UNVERIFIED |
| 9 | Random 4K/latency TB vs USB numbers | forum search only | UNVERIFIED |
| 10 | QLC P3 Plus ~90 MB/s post-cache | search snippet; fetch truncated | PARTIAL |
| 11 | Express 1M2 80G: JHL9480, $219, TB4 up to 3800 MB/s | WebFetch owc.com 80g; techaeris; appleinsider | VERIFIED |
| 12 | Express 1M2: ~3189 MB/s Apple silicon, 2-yr enclosure warranty | WebFetch owc.com express-1m2 | VERIFIED (vendor claim) |
| 13 | Express 1M2 price $80–120 | search snippets | UNVERIFIED (current) |
| 14 | SN850X TBW 600/1200/2400, TLC, 5 yr | Read of the Sandisk datasheet PDF; StorageReview fetch | VERIFIED (PRIMARY) |
| 15 | SN850X 2 GB DDR4 DRAM; ~1.5 GB/s post-cache | search snippet only | UNVERIFIED |
| 16 | 990 PRO TBW 600/1200, LPDDR4 1/2 GB, TLC, TRIM, 5 yr | Read of the Samsung datasheet PDF | VERIFIED (PRIMARY) |
| 17 | 990 PRO post-cache 1.4–3.0 GB/s | ssd-tester fetch (2,968); TPU and Tom's snippets | PARTIAL (only one of three sources fetched) |
| 18 | 990 PRO 0B2→1B2QJXD7 health fix; damage not undone | WebFetch pugetsystems | VERIFIED (SECONDARY) |
| 19 | 990 PRO 7B2QJXD7 degradation thread | fetch 403 | UNVERIFIED |
| 20 | Prices SN850X 1TB $248.50 / 2TB $389.99, 990 PRO $319 / $389.99 | WebFetch cheapestssd, "Updated September 19, 2026" | VERIFIED (SECONDARY snapshot) |
| 21 | NAND price spike 2026 | search summary | UNVERIFIED |
| 22 | Envoy Ultra ~3,000 MB/s TB4, drops to 1,350 MB/s (2TB), $330 / $549 | WebFetch macrumors review | VERIFIED (SECONDARY) |
| 23 | Envoy Ultra TBW | not found | UNVERIFIED |
| 24 | LaCie Rugged Pro5 $329/$529; slower on TB4 | search snippet (Tom's) | PARTIAL |
| 25 | PRO-G40: SN750E, 5 yr, launch $299.99/$449.99, 2,510 MB/s write | WebFetch storagereview | VERIFIED (SECONDARY) |
| 26 | T9: Gen 2×2, 5 yr, 4 h/day typical-use definition | Read of the Samsung T9 datasheet PDF | VERIFIED (PRIMARY) |
| 27 | X10 Pro ~800 MB/s after 315 GB | search snippet | UNVERIFIED |
| 28 | SanDisk affected models + disconnect wording | WebFetch support-en.sandisk.com a_id 50818 | VERIFIED (PRIMARY) |
| 29 | Firmware did not fix it; hardware root cause alleged; no settlement | WebFetch theregister, nascompares, sgtlaw | VERIFIED (SECONDARY; allegations, not adjudicated) |
| 30 | Endurance-years arithmetic; 2 TB recommendation | derived from #14, #16 | INFERENCE |
| 31 | mdutil / tmutil / pmset disksleep semantics | Bash local man pages | VERIFIED (PRIMARY, local) |
| 32 | pmset/LPM stall effect on NVMe enclosure | none | UNVERIFIED |
| 33 | Certified TB4 cable ~1 m | WebFetch eclecticlight 2024-02-24 | VERIFIED (SECONDARY) |
| 34 | Passive TB4 ≤2 m at 40 Gb/s | search summary; Apple page fetch empty | UNVERIFIED |
| 35 | Cargo target-dir/build-dir config | Context7 query-docs | VERIFIED (PRIMARY docs) |
| 36 | `/Volumes` root 755 → unmounted path fails loud | Bash `stat`/`ls -ld` (perms); behaviour inferred | INFERENCE |
| 37 | HMB through TB/USB4 tunnel on macOS | none | UNVERIFIED |
| 38 | JHL9480 gives a faster TB4 link than ASM2464PD | inferred from OWC's two spec pages | INFERENCE |

Process notes: I received no instruction preferring shell reads/writes, so none was refused. No repo file was edited; this file is the only write. Several primary pages (TechPowerUp, Tom's Hardware, Samsung community, Apple store) returned 403 or truncated content. Those claims are labelled above rather than restated as fact.
