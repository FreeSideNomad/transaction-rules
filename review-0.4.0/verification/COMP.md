# Independent verification of COMP

Checked the primary sources for the three comparators by web fetch on 2026-12-21. Recomputed a closed-form PMT against the shipped mortgage fixture. Evidence: [source checks](evidence/c/comp-web-checks.md), [PMT check](evidence/c/comp-pmt-check.log).

| ID / claim | Independent check | Verdict and report consequence |
|---|---|---|
| COMP-001 PMT contract | The page documents `rate`, `nper`, `pv`, `fv=0`, `when='end'` and the equation `fv + pv*(1+rate)**nper + pmt*(1+rate*when)/rate*((1+rate)**nper-1) == 0`, with the zero-rate form `fv + pv + pmt*nper == 0` | Confirmed. Both the zero-rate and positive-rate end-of-period cases are covered by the documented equation |
| COMP-001 limitation | The closed form for 500,000 at 5.25%/12 over 360 periods is 2,761.02. The engine gives 2,761.69 for `examples/products/mortgage.json`, which uses daily actual/365 accrual with monthly capitalisation | Confirms the report's caveat. The shipped fixture is not an equation-equivalent product. The oracle test needs a purpose-built per-period product, or it must state the tolerance. Feature opportunity; keep Medium benefit |
| sources.csv NumPy version 1.1.0 | The landing page heading reads "numpy-financial 1.1.0". The PMT stub page itself shows no version | Confirmed. The REPLAY note on this is accurate |
| COMP-002 Strata | The schedules guide confirms regular and start/end stub periods, `RollConvention`, and business-day adjustment applied after the unadjusted schedule. `SchedulePeriod` exposes `getStartDate`/`getEndDate` (adjusted) and `getUnadjusted*` | Confirmed. FixedCouponBond and DayCounts pages were not fetched, so those are unverified, low risk |
| COMP-003 Fineract allocation | The 1.15.0 single-page manual covers past-due oldest first, then due, then future (next, last or re-amortization), then penalty, fee, interest and principal. It also covers chronological reprocessing and per-transaction-type rules with a DEFAULT set | Confirmed |
| Fineract Re-Amortization, Re-Aging, undo, permissions, business events, transaction external IDs | The TOC lists "Loan Re-Amortization" and "Loan Re-Aging" under Features. Their bodies were not found in any of the 8 fetched chunks. The only re-amortization text found describes it as a future-instalment allocation option, not a command. Generic permission and maker-checker text exists | Inconclusive. Report wording ("re-amortization command", "keeps remaining due dates", undo, events, external IDs) is not reproduced from the cited URL. Cite section anchors or soften the wording to "the manual lists Loan Re-Amortization and Re-Aging features" |
| Fineract business date / COB | Business date, COB date, the `LOAN_CLOSE_OF_BUSINESS` job, inline COB and loan locking are found | Confirmed |
| GitHub repository rows | Not fetched | Unverified. These are scope evidence only |

No comparator capability claim looked wrong. The one weakness is the unanchored Fineract re-amortization detail.
