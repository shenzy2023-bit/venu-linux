# Task: Phase 6b – Update `docs/port/parity-ledger.md` with Verified Evidence

Working directory: `/home/efe/project/deneme`
Files to inspect:
- `docs/port/parity-ledger.md`
- `docs/port/phase1-report.md`, `phase2a-report.md`, `phase2b1-report.md`, `phase2b2-report.md`, `phase3a-icons-report.md`, `phase3b-window-report.md`, `phase4a-media-report.md`, `phase4b-report.md`, `phase4c-report.md`, `phase4-merge-report.md`, `phase5a-report.md`, `phase5b-report.md`, `phase5-merge-report.md`
- `docs/port/spikes/golden/*.png`

## Rules
- Only edit `docs/port/parity-ledger.md`.
- Be 100% honest: only mark `Verified` where there is real test, golden PNG, or command evidence in the reports/code. Mark items that require manual multi-monitor/HiDPI/interactive user check as `Implemented (Needs Live Check)` or `Partial` with the exact reason.

## Steps
1. Read `docs/port/parity-ledger.md` and all phase reports.
2. Update every single row's `Status` and `Evidence` column with exact file paths, test counts, or golden PNG filenames.
3. Add a brief summary table at the top of `docs/port/parity-ledger.md` counting how many features are `Verified`, `Implemented (Needs Live Check)`, `Intentional Substitution` (e.g. `.sh` instead of `.ps1`/`.bat`), or `Limited by Wayland`.
