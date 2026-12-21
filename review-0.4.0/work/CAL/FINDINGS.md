# Date findings

### CAL-001 · A forecast before opening posts future-dated opening activity

- **Class** — Confirmed contract mismatch.
- **Category and impact** — Medium financial correctness risk. Historical balances or account eligibility inferred from this call can show funds before the account exists. An application can guard its date before calling.
- **Confidence** — High. Verified directly through public forecast and projection APIs.
- **Contract and location** — `src/runtime.rs:1021–1037`, `src/forecast.rs:149–184`, `GUIDE.md:235–248`. The pre-start rejection is gated on `resumed`. Fresh forecasts post their first day unconditionally even when `to < d`.
- **Expected and actual** — A product funds 100 on Feb 29. A forecast through Feb 28 reports successful balance 100 with a Feb 29 posting. A projection of the same product opened Feb 29 returns `InvalidParams`. A forecast through Feb 28 should contain no Feb 29 events.
- **Evidence** — [probe](evidence/review_calendar_order.rs), [output](evidence/probes.log).
- **Recommendation and alternatives** — Reject dates earlier than the first day for fresh accounts, matching projection and making misuse visible. Returning an explicitly empty forecast is viable if pre-creation history is a client requirement.
- **Delivery** — Small code and test effort. Behaviour changes for callers that currently rely on implicit clamping to opening. No persistence schema change expected.
- **Acceptance test** — A pre-opening forecast and with-external forecast reject atomically or return an explicitly empty result, according to the chosen contract. Forecast on opening still posts SOD and same-day external flows. Projection rejection remains.
