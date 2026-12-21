# Independent verification of ARCH

Replayed the supplied probe on a clean `git archive` of `31fad1824c6033aa7c62bbf10bf4cf89acdb03b7` (Rust 1.100.1, macOS arm64). Both tests passed, exit 0. [Raw results](evidence/c/arch-probe.log)

```sh
cp work/ARCH/evidence/review_arch_behavior.rs <copy>/tests/
CARGO_TARGET_DIR=<scratch>/target-C cargo test --locked -j 3 --test review_arch_behavior
```

| ID | Independent check | Verdict and report consequence |
|---|---|---|
| ARCH-001 | Replay: live rejects withdrawal of 1 from zero, forecast ends at −1. Contract read: `GUIDE.md:654–655` says advance "is the same as a forecast to `to` with the same external transactions" — in context of `post`, a rejected transaction is never posted, so this sentence reads naturally as accepted inputs only and is weak support. The stronger basis is the unqualified product field docs: `validations` "Checked before an external posting of this type; a false rule rejects it" (`src/model.rs:197`) and `constraints` "Checked after every external posting and its triggers" (`src/model.rs:420`). `src/forecast.rs` has no reference to validations or constraints; `forecast_with_external` rustdoc (`src/runtime.rs:1032–1037`) is silent. `tests/live_equivalence.rs:59–63` feeds only `Posted` transactions to the forecast | Confirmed behaviour; contract gap confirmed, but cite `model.rs:197,420` as primary and `GUIDE.md:654–655` as secondary. Keep Medium as a potential risk (silent overstatement of available funds in what-if forecasts), not a violated guarantee |
| ARCH-002 | Replay: forecast `transactions()` holds the internal `set_flag` posting, live `take_postings` is empty, balances agree. Contract: `src/model.rs:194` "Moves positions only to drive formulas: never returned, stored or adjusted". `GUIDE.md:664` scopes the "never returned" statement to `take_postings`. Additional observation: `AccountCore.transactions` is not `#[serde(skip)]` (`src/account.rs:177–178`), so internal postings are also stored in a serialised `ForecastAccount` | Confirmed literal mismatch with the field doc (both "returned" and "stored"); consistent with the guide's narrower `take_postings` wording. Keep Low |
| ARCH-003 | Cited sites exist and match: `frame: Cell<Frame>` and `transactions_read: Cell<bool>` (`src/account.rs:180–183`), `transactions()` sets the read flag (`375–378`), `value_date`/`transaction_amount`/`set_frame` (`430–447`), expression eval against `&AccountCore` (`src/expressions.rs:53–80`), `standard_environment`/`per_account` (`src/namespaces.rs:48–69`), caller-managed pending recompute (`GUIDE.md:692–697`) | Confirmed as an accurate structural description. Design preference; no severity |
| ARCH-004 | `TransactionType` has independent `frozen` and `internal` bools (`src/model.rs:191–195`); `check_kinds` rejects both-set at runtime build (`src/model.rs:715–725`); `Plan` uses parallel `usize`-indexed vectors (`src/plan.rs:130–153`); `build_product_plan` at `src/plan.rs:832+`; `Transaction.transaction_type: u16` (`src/model.rs:597`) | Confirmed as accurate. Design preference; no severity |

No failed reproduction attempts.
