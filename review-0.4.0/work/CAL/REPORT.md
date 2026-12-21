# Dates, business calendars and transaction order

Reviewed commit `31fad1824c6033aa7c62bbf10bf4cf89acdb03b7` and pinned business-calendar 0.2.0. The account engine has a coherent separation of nominal recurrence, effective due date and posting timing. The main gap found is a forecast before the opening date that returns the opening day's cash flows.

| Claim | Expected behaviour and basis | Observed behaviour | Source or evidence | Confidence | Finding |
|---|---|---|---|---|---|
| Anchored month-end preserves leap day and Modified Following | Feb 29 and Apr 30 stay; Mar 31 shifts back to Fri Mar 29 when next business day leaves the month | Due dates Feb 29, Mar 29, Apr 30 | [date cases](date-cases.csv), [probe output](evidence/probes.log) | High | |
| Rules and postings use the effective date | A 2% rate effective Feb 29 applies to that day's EOD balance after 10 start and 90 external. Immediate triggered audit sees 2.00 before the later scheduled EOD transaction | Posting order start 10, external 90, accrue 2, audit 2, close 2; opening balance 100 and through EOD 104 | `src/forecast.rs:61–128,158–183`, [probe](evidence/review_calendar_order.rs) | High | |
| Calendar selection follows schedule, then account, then runtime | US-only schedule remains due on Canada Day, jointly closed account schedule rolls | Both assertions hold, including caller-supplied recurrence bound to the product calendar | `src/calendars.rs:292–327`, `tests/business_day_adjustment.rs:735–837` | High for documented precedence | |
| Colliding dates consume nominal repeats and one value-date slot | Sat, Sun and Mon roll into a single Monday settlement with three nominal repeats used | One Monday value date, and all disappear if the effective Monday is excluded | `tests/business_day_adjustment.rs:610–645`, `src/account.rs:724–753` | High | |
| Maturity and horizon checks observe raw and adjusted boundaries | Weekend maturity can shift cutoff beyond maturity inside the permitted account horizon; a raw occurrence beyond horizon should not be pulled back | Tests passed for cutoff extension, expiry and opening crossings | `src/account.rs:515–558,857–871,1384–1440`, `tests/business_day_adjustment.rs:685,1018,1264,1660` | High for tested cases | |
| Forecast returns postings through the requested date | A query for Feb 28 on an account starting Feb 29 has no eligible postings, or rejects the request | Fresh account returns success and a +100 Feb 29 posting. Projection with the same open day rejects | `src/forecast.rs:149–184`, [probe](evidence/review_calendar_order.rs) | High | CAL-001 |

## Timing implications

In the calendar dependency, the nominal scheduled date is the recurrence input. Business-day adjustment produces the effective due date. A scheduled transaction then posts with that effective value date. The due flags coalesce collisions inside a schedule, so a product needing each nominal occurrence to generate distinct cash flow must avoid this assumption or model separate events. Treat `ScheduledTransaction` rule activation and dated rates as effective-date behaviour. `forecast` to a date includes start-of-day scheduling and external input for that date but not that day's EOD. The solve uses EOD on cutoff if the instalment itself posts at EOD.

The broader suite covers schedule suppression boundaries, calendar changes and a changed-calendar reopen. These checks exercise integration choices. They do not certify the completeness of customer-supplied holiday feeds or every day-count definition a product might encode. The FIN proof for a leap-day Actual/365 Fixed example is [available separately](../FIN/oracle/README.md).

## Recommendation

Fix or explicitly specify fresh forecast behaviour before account opening. Document the separate nominal and effective dates and the coalescing policy prominently around instalment calculations. Preserve the independent contractual maturity and effective solve cutoff in examples. Tests that assert posting sequence and dated rates together are more informative than checks against date queries alone.
