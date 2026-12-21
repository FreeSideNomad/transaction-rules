# Public API and developer experience

**Coordinator note.** [Verification](verification/API.md) compiled and ran all eight consumer scenarios and probes A–C against public exports. API-001 is confirmed but display-only: principal and all 1,877 postings are unchanged. It is downgraded to Low as [TR-007](FINDINGS.md#tr-007). API-002 is confirmed at Medium and folded into [TR-005](FINDINGS.md#tr-005). The reverse case halves accrual, and producing it requires misuse that `group_by_date` cannot produce. API-003 → [TR-104](FINDINGS.md#tr-104) and API-004 → [TR-103](FINDINGS.md#tr-103). Compile errors carry the formula text and position, but no product, transaction or field path.

Migration evidence from [persistence](PRODUCTION_READINESS.md) applies here. The documented route for a product shape change, declaring the old version compatible, can relabel balances ([TR-003](FINDINGS.md#tr-003)).

[API evidence](work/API/REPORT.md) · [Canonical findings](FINDINGS.md)

Reviewed transaction-rules 0.4.0 at `31fad1824c6033aa7c62bbf10bf4cf89acdb03b7`. The [external-style example](work/API/consumer/review_api_consumer.rs) uses crate exports and the shipped mortgage JSON. It ran eight end-to-end tasks and three boundary checks. See the [raw output](work/API/evidence/consumer.log).

| Task | Current API exercised | Result and friction | Proposed example |
|---|---|---|---|
| Open savings | Build `AccountType`, build runtime, `open_live(OpenParams::new(day))` | Opening itself is one call. Defining rates, positions, validations and the accrual formula takes product authoring knowledge | Keep opening. Publish a runnable savings starter and a field-aware configuration loader |
| Calculate mortgage payment | Deserialize `AccountType`, `open`, `calculate_payment(&mut account, true)`, then `forecast` | Payment 2,761.69 and zero principal at cutoff. The Boolean obscures last-payment policy at call sites | Replace magic Boolean with additive named options |
| Post live transaction | Create `ExternalTransaction`, call `post`, check `PostOutcome`, call `take_postings` | Receipt contained 1,000 deposit. Rejected overdraft left balance unchanged. `?` alone can conceal a rejection | Keep a distinct rejection value and document a host commit loop that checks it |
| Make early repayment and recalculate | Advance, drain, post `redemption`, drain, call `calculate_payment` | Regular payment fell to 2,485.01 and both settled slots remained unchanged. It is a sequence of operations with separately handled outcomes | Keep distinct operations and show order explicitly. Consider combined account-level operation only after a use case establishes atomicity requirements |
| Change rate | Construct an effective-dated `AccountRule` with `RuleAction::Replace(RuleBody::Rate)`, wrap in `AccountChange::Attach` | Worked as specified. Rate tiers and dates are repeated in common use | Consider validated convenience constructors while retaining generic rule authoring |
| Add specific rule | `RuleAction::Add(RuleBody::ScheduledTransaction)` inside an `AccountRule` | Created a bonus accrual. Interest and bonus produced 0.35 across two days. `apply_changes` documentation is necessary to understand when history is used | Use explicit change history policy and preserve rule recording metadata |
| Project live | Call `projection` then `forecast` | Reached zero without changing the live account. A projection could edit a displayed past instalment | Give all slot mutators a documented projection guard |
| Save and restore | Drain postings, `save_state`, encode `AccountState`, decode, `load_state` | Retained open day, positions and rules. Loading raw `ForecastAccount` has a separate mandatory runtime-reopen step | Prefer snapshot DTOs at the boundary for both modes and add migration recipes |

## What works well

The 0.4 shared `ChangeableAccount` calls remove duplicate operations and preserve separate live and forecast entry points. The source live positions remain intact during solve and projection. Crate-owned `Error` records pending staleness and date bounds without requiring message parsing, and `PostOutcome` makes user-facing rejection distinct from unexpected failure. JSON examples preserve decimal text and tests compile documentation. The best documentation improvement is to lead with complete task recipes and then link to individual methods. See `src/runtime.rs:74–84,1038–1090,1235–1238`, `src/error.rs:24–65`, and `GUIDE.md:555–581,791–860,1267–1288`.

| Claim | Expected basis | Observed | Evidence | Confidence | ID |
|---|---|---|---|---|---|
| Live and projection payment operations preserve visible settled slots | A projection retains past slots and continues from present positions | Fixing a historical slot on a projection succeeded and changed its reported history. Source live correctly rejected the same call | [Probe A](work/API/consumer/review_api_consumer.rs), `src/runtime.rs:199–207`, `src/account.rs:912–925` | High | API-001 |
| Forecast input has one value date | `ExternalTransaction` includes a documented value date | Caller-created map used the bucket date even when the transaction field named a later date | [Probe B](work/API/consumer/review_api_consumer.rs), `src/forecast.rs:132–144` | High | API-002 |
| Deserialised account is a usable domain type | Rust types normally express executable state | `ForecastAccount` deserialises and runtime lookup rejects it until reopen, as documented | [Probe C](work/API/consumer/review_api_consumer.rs), `src/account.rs:192–218` | High | API-003 |
| Product compiler diagnostics lead to an editable field | JSON examples and programmatic validation are documented | Formula compiler wraps the expression text and error. Errors from common configuration categories are strings, with little stable field context | `src/expressions.rs:35–41`, `src/error.rs:27–42` | High on source, medium on user impact | API-004 |

The current examples use real public types, with local `external` and `assert_posted` helpers. The examples for the proposed API are speculative and have not been compiled. See [proposed signatures and eight examples](work/API/consumer/PROPOSED.md).

## Migration from 0.3

- Replace the instalment method suffixes with the 0.4 shared names. For `forecast_live`, first create a projection and then run forecast on it.
- Move calendar selection to the schedule type, account or runtime defaults. Replace `BusinessDayAdjustment` variant names and switch direct schedule queries to `Option<&CalendarIndex>`.
- Pass the account calendar list to `check_rules`, including an empty list where applicable.
- Migrate product JSON and persisted accounts as distinct artefacts. The changelog says accounts saved with calendars under 0.3 may fail calendar-hash checks and directs callers to reopen from original parameters. A deployment guide should show how a live integration reconstructs or reconciles history before considering the account usable. Validate on a copy of representative snapshots and postings before rollout. No 0.3 store was loaded in this lane.
- Migrate ad-hoc expression callers to `AccountTypeRuntime::evaluate` and preserve explicit examples for the precompiled evaluation path.

Sources are `CHANGELOG.md:3–58` and `src/runtime.rs:649–675,1144–1153`. Add separate before/after JSON and live state fixtures. Keep the upgraded output readable in source control.

| Dimension | Score / 10 | Why | Confidence |
|---|---|---|---|
| Public API design | 7 | Coherent major workflows, useful separation of account modes, real input and historical-slot boundary gaps | High |
| Developer experience | 7 | All eight scenarios worked. A home-grown product and effective change remain verbose, and JSON diagnostics require cross-reference | High |
| Documentation | 8 | Substantial runnable guide and migration notes. Admission semantics, projection mutability and stored-data operational migration need precise examples | Medium-high |
