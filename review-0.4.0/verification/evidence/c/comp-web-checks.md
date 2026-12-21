# COMP source checks (verifier C, 2026-12-21, WebFetch summaries)

| URL | Result |
|---|---|
| numpy.org/numpy-financial/latest/_api_stubs/numpy_financial.pmt.html | Params rate, nper, pv, fv=0, when='end'/'begin'. Notes give `fv + pv*(1+rate)**nper + pmt*(1+rate*when)/rate*((1+rate)**nper-1) == 0` and the rate==0 form `fv + pv + pmt*nper == 0`. Stub page shows no version number |
| numpy.org/numpy-financial/latest/ | Heading "numpy-financial 1.1.0"; package is the replacement for deprecated NumPy financial functions |
| strata.opengamma.io/schedules/ | PeriodicSchedule expands to regular and start/end stub periods; RollConvention; business-day adjustment applied after unadjusted schedule is built |
| strata.opengamma.io/apidocs/.../SchedulePeriod.html | getStartDate/getEndDate (adjusted), getUnadjustedStartDate/getUnadjustedEndDate |
| fineract.apache.org/docs/1.15.0/ (single page, ~777k chars, read in 8 chunks) | Version 1.15.0. Advanced payment allocation found: past-due oldest first, due, future (next/last/re-amortization), then penalty, fee, interest, principal; chronological reprocessing; per transaction-type rules with DEFAULT. Business date and loan COB job content found. TOC lists "Loan Re-Amortization" and "Loan Re-Aging" under Features, but their bodies were not located by the fetch summariser; the only re-amortization text found describes it as a future-instalment allocation option. Claims about re-amortization keeping due dates, undo, permissions, business events and transaction external ids: not located |
