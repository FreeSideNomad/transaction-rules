# Response to Independent Adversarial Review of `transaction-rules` 0.3.0

- **Base reviewed commit:** `1d73886` (`engine-0.3` in `/Users/igormusic/research/transaction-rules-0.3`)
- **Remediation commits:** `1ad5c26` (fixes, regression suite `tests/code_review_2.rs`, docs/benchmarks) and `c691532` (mutation-testing triage on `1d73886..HEAD`)
- **Release decision:** Transaction-rules 0.3 rejects account snapshots, compact state, and pending day-ends written by 0.2.0. Product-version compatibility applies within the 0.3 persistence format. B4a and B4b below describe the historical remediation. The migration paths and positive compatibility tests have since been removed.

---

## 1. Verdict Summary Across All 15 Findings

### Confirmed Release Blockers (6 items — 8 sub-cases)

| ID | Finding | Verdict | Root Cause & Fix Location | Regression Test (`tests/code_review_2.rs`) |
|---|---|---|---|---|
| **B1** | Maturity overpayment on EndOfDay loans | **Confirmed** | Solver included `EOD` maturity slots in `from_off..=to_off`, while public `forecast` stops at opening of `maturity`. Added internal `forecast::forecast_through_eod` and `solver::closing_balance` (`src/forecast.rs`, `src/solver.rs`) so `EndOfDay` instalment types solve through `maturity` end-of-day while public `forecast` semantics stay unchanged. | `b1_end_of_day_maturity_instalments_are_included_in_solver_cutoff` |
| **B2** | Adjusted solve succeeds with non-zero residual principal | **Confirmed** | After the 5-step adjustment loop (`adjust_last_payment = true`), oscillating trigger feedback (e.g. equal match payment) could leave `balance != 0` yet commit. `solve_window` (`src/solver.rs`) now checks `balance.is_zero()` and rejects atomically with `Error::UnsolvablePayment` on the clone when nonzero. | `b2_adjusted_solve_refuses_atomically_when_residual_is_nonzero` |
| **B3** | Frozen fee vanishes on compatible upgrade replay | **Confirmed** | Removing a frozen fee's `ScheduledTransaction` in a compatible upgrade kept `shape_hash` identical; `LiveAccount::rerun` had no matching slot so stored frozen root postings disappeared silently. Added `Mode.consumed_frozen: HashSet<(Date, u16)>` (`src/live.rs`); `rerun` verifies every stored frozen root posting in `from..=open` matches a slot and fails atomically with `Error::AccountMismatch` otherwise. | `b3_retired_frozen_schedule_fails_replay_atomically_across_compatible_upgrade` |
| **B4a** | v0.2 `adjusted_last` treated as user-fixed on reopen | **Confirmed** (non-prod) | `0.2.0` stored solver-adjusted last slots with `is_fixed: true` + `adjusted_last: Some(off)`. In `0.3`, `fix_instalment` clears `adjusted_last`, so both set together uniquely identifies a migrated `0.2` adjustment; `ForecastAccount::reopen` (`src/account.rs`) clears `is_fixed` while preserving native `0.3` user-fixed slots. | `b4_legacy_v02_adjusted_last_and_supplied_schedule_migrate_cleanly` |
| **B4b** | v0.2 `AccountState` drops custom schedules on later `Date` change | **Confirmed** (non-prod) | `0.2.0` state lacked `supplied_schedules`. Before start-date re-evaluation or derived-segment rebuilds, `rules::apply_to_clone` (`src/rules.rs`) compares pre-batch stored schedules against `evaluate_schedule(..., &orig)` when `acc.supplied_schedules.is_empty()` and infers custom flags cleanly. | `b4_legacy_v02_adjusted_last_and_supplied_schedule_migrate_cleanly` |
| **B5a** | `Pending` succeeds after draining untaken postings read by custom namespace | **Confirmed** | Custom namespaces reading `acc.transactions()` saw untaken postings in `pending()`, which `take_postings` later drained before `roll()`. Added `#[serde(skip)] transactions_read: Cell<bool>` set inside `AccountCore::transactions()` (`src/account.rs`) and `Pending.base_untaken: Option<usize>` (`src/live.rs`); `roll()` rejects with `Error::StalePending { reason: PendingStaleReason::AccountChanged, .. }` if observed untaken postings changed, while standard products unaffected by `transactions()` preserve existing `pending -> take_postings -> roll` workflows (`tests/pending.rs`). | `b5_b6_and_secondary_guards` |
| **B5b** | `Pending` cross-account collision on plain `dates` / `start_date` / `schedules` | **Confirmed** | `state::terms_hash` (`src/state.rs`) hashed rules, dated dates, properties, and dated properties, omitting `start_date`, plain `dates`, and `schedules`. Added `start_date`, plain `dates`, and `schedules` to `terms_hash` (and unit test `terms_hash_includes_start_date_dates_and_schedules`). | `b5_b6_and_secondary_guards` |
| **B6** | Direct JSON `reopen` / `reopen_live` allows reordered same-name positions | **Confirmed** | `AccountCore` lacked an ordered schema hash, so swapping positions passed count checks. Added `#[serde(default)] product_shape: Option<u64>` (`src/account.rs`), populated on `open_base`, `LiveAccount::from_state`, `reopen`, and `reopen_live`, and enforced in `check_reopen_shape` (`src/account.rs`) after count checks. | `b5_b6_and_secondary_guards` |

### Confirmed Secondary Defects (6 items)

| ID | Finding | Verdict | Root Cause & Fix Location | Regression Test (`tests/code_review_2.rs`) |
|---|---|---|---|---|
| **S1** | `take_postings` lacked runtime ownership check | **Confirmed** | Updated `AccountTypeRuntime::take_postings(&self, acc: &mut LiveAccount) -> Result<Vec<Transaction>, Error>` (`src/runtime.rs`) to invoke `self.check_live(acc)?`; updated all callers and `GUIDE.md`. | `b5_b6_and_secondary_guards` |
| **S2** | `Solved.last_payment` reported adjusted slot when final slot was user-fixed | **Confirmed** | `solve_window` (`src/solver.rs`) now reads `last_payment` directly from the final slot in `from_off..=to_off` after applying/adjusting payments. | `b5_b6_and_secondary_guards` |
| **S3** | Product position/property/date named `start_date` shadowed `account.start_date` | **Confirmed** | `model::check_names` (`src/model.rs`) rejects `"start_date"` across `positions`, `properties`, and `dates` with `Error::InvalidProduct`. | `b5_b6_and_secondary_guards` |
| **S4** | `valuation_difference` used unchecked `Decimal` arithmetic | **Confirmed** | Updated `valuation_difference` (`src/diff.rs`) to return `Result<BTreeMap<Date, Vec<TransactionDifference>>, Error>` using `checked_add`/`checked_sub` and mapping overflow to `Error::Arithmetic`. | `b5_b6_and_secondary_guards` |
| **S5** | `apply_changes` failed when paid-off loan suppressed all remaining slots | **Confirmed** | `apply_changes_forecast` (`src/runtime.rs`) forecasts to maturity via `solver::closing_balance` when `maturity >= a` and no slot remains in `a..=maturity`; returns `Applied { solved: None }` if `balance.abs() < 0.01`, else `Error::UnsolvablePayment`. | `s5_paid_off_loan_can_suppress_remaining_instalment_slots` |
| **S6** | `RateType::get_fee` mishandled ranges crossing lower tier bound (`from < 0`) | **Confirmed** | Clamped `let start = processed.max(t.from);` in `RateType::get_fee` (`src/model.rs`) so out-of-band prefixes do not skip covered sub-intervals across tier boundaries. | `b5_b6_and_secondary_guards` |

### Intentional / Spec-Defined Contract Boundaries (3 items)

1. **`R3.7` Union Trigger-Cycle Validation:** Intentional by design (`docs/design/engine-0.3-account-rules.md:270-272`). Cycle rejection checks the union of product triggers and all attached account triggers regardless of disjoint periods, preventing latent cycles across future rule boundary transitions.
2. **Look-Ahead Indexing (`account.<prop>[future_date]`) in Derived Segments:** Documented behavior in `GUIDE.md`. Derived schedule segments evaluate segment boundary dates with `value_date` at the boundary while explicit `[date]` lookups read any explicitly indexed date and rebuild whenever properties/dates change.
3. **`positions_after` on Adjustment Postings:** Matches `LiveAccount` replay design (`R10`): back-dated adjustment emissions record delta postings emitted at replay close (`parent: None`) rather than synthesizing intermediate historical posting snapshots.

---

## 2. Why Functional Tests Passed While Bugs Remained

Happy-path functional suites mostly covered standard `StartOfDay` mortgage amortisation, whole-dollar balances, compatible upgrades preserving existing slots, standard `AccountCore` expressions without untaken `transactions()` reads, and in-range tier lookups (`0..=amount`). Every defect surfaced under adversarial boundary conditions:
- **Cutoff/boundary alignment** (`EndOfDay` maturity slots vs opening-of-day forecast cutoff, `get_fee` crossing `t.from`).
- **Fixed-point / integer-cent oscillation** (trigger feedback doubling step size on odd-cent principal).
- **Schema & temporal invariants** (`terms_hash` missing plain dates/`start_date`, missing ordered `product_shape` on direct reopen, retired frozen scheduled slots during replay, `transactions()` observation side effects in custom namespaces).
- **Arithmetic & state edge cases** (`Decimal::MAX` overflow in `valuation_difference`, paid-off loans suppressing trailing slots).

Adding red→green unit and integration tests in [`tests/code_review_2.rs`](../transaction-rules-0.3/tests/code_review_2.rs) alongside differential mutation testing locks down all of these invariants.

---

## 3. Verification Results (After Commit `c691532`)

- **Formatting, Lint, Docs, Tests & Deny (`cargo fmt --check && cargo clippy --all-targets -- -D warnings && RUSTDOCFLAGS="-D warnings" cargo doc --no-deps && cargo test --release && cargo test --doc && cargo deny check`):** All passed (`exit 0`) on `1ad5c26`, followed by `cargo test --release --test code_review_2` (`exit 0`, 6/6 passed) after `c691532`.
- **Code Coverage (`cargo llvm-cov --all-targets --fail-under-lines 95`):** Passed (`96.50%` line coverage across `5,166` lines on `1ad5c26`).
- **Mutation Testing (`cargo mutants --in-diff` across `1d73886..c691532`):**
  - Initial run (`1d73886..1ad5c26`, 53 mutants): 37 caught, 13 unviable, 3 missed in `src/rules.rs:281-282`, 0 timeouts.
  - After triage in `c691532` (added start-date supplied-schedule test in `tests/code_review_2.rs` to kill `rules.rs:281:39`; excluded equivalent `rules.rs:282:(27|64)` predicates in `.cargo/mutants.toml`): `cargo mutants --in-diff` re-run on `src/rules.rs` tested 5 mutants with **4 caught, 1 unviable, 0 missed, 0 timeouts** (full diff `1d73886..c691532` result: **0 missed, 0 timeouts**).
- **Performance Benchmarks (9 alternating rounds vs `0.2.0`, Apple Silicon, `bench_live`):** All `R10.5a` targets passed (recorded in `CHANGELOG.md`):
  - `load_state + post + take_postings + save_state`: `0.496 µs` vs `0.744 µs` (`−33.3%`, target `<= 20 µs`)
  - `load_state, 0 rules`: `0.249 µs` vs `0.301 µs` (`−52 ns`, `−17.3%`)
  - `load_state, 0 rules, 5 properties + 2 dates`: `0.346 µs` vs `0.378 µs` (`−32 ns`, `−8.5%`, target within `50 ns`)
  - `pending, 0 / 3 / 5 rules`: `0.354 / 0.359 / 0.361 µs` vs `0.611 µs` (`−40.9%` vs `0.2` 0-rule)
  - `day-end, 0 / 3 / 5 rules (10,000 consecutive)`: `0.461 / 0.481 / 0.483 µs` vs `0.455 µs` (`+4.8%` vs `0.3` 0-rule, target `< 5%`)
  - `accountRate.<name>` overhead vs `accountType.<name>`: `−0.5 ns` (target `< 50 ns`)
  - `terms_hash (LiveAccount), 0 / 3 / 5 rules`: `0.110 / 0.347 / 0.575 µs` (5 rules `< 1 µs`)
  - `100k accounts, 10% with 3 rules (derived)`: `0.042 s` (target `≈ 0.2 s`)
