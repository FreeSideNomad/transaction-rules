# Code quality report: transaction-rules 0.3.2 (pre-release)

Branch `claude/live-instalments-527f9d`, library code only (`src/`, 341 functions, about 9,900 lines).
I measured it with the tools already on this machine and changed none of the repo's lint
configuration:

- **Complexity:** clippy's `cognitive_complexity` and `too_many_lines`, with thresholds set to 1 so
  that every function gets a score.
- **Code smells:** clippy's `pedantic` and `nursery` lint groups.
- **Risk:** per-line coverage from `cargo llvm-cov --all-targets`, combined with complexity into a
  CRAP score: `cc² × (1 − coverage)³ + cc`. Above 30 is the usual "change with care" line.

Clippy measures *cognitive* complexity, Sonar's measure, which penalises nesting. That is closer to
"hard to read" than McCabe's cyclomatic count. No cyclomatic tool is installed; see section 6.

## 1. Summary

| Measure | Result |
|---|---|
| Cognitive complexity, median / 90th percentile | 2 / 4 |
| Functions with cognitive complexity ≥ 10 / ≥ 15 / > 25 | 10 / 3 / 1 |
| Functions over 100 code lines (clippy default) / over 60 | 8 / 14 |
| Functions with CRAP > 30 | 1 (`Schedule::due_flags_with`, 32.4) |
| Functions with cognitive complexity ≥ 4 and coverage < 80 % | 1 (`History::new` in `live.rs`, cc 6, 74 %) |
| Overall line coverage | 95.5 % (CI gate is 95 %) |
| Mutation testing on this release's diff | 97 mutants: 2 remaining survivors, excluded with a written reason |
| Pedantic + nursery clippy findings | 300, mostly style (see section 3) |

**Verdict:** the code is in good shape. Complexity sits in a handful of known hot spots: schedule
date generation, rule checking and plan building. All of them are well covered. This release's new
code is all low complexity: the highest is `resolve_after_change` at cc 5, which was moved out of
the existing `apply_changes_forecast` unchanged.

## 2. Complexity hot spots

| Function | Location | Cognitive cc | Code lines | Coverage | CRAP |
|---|---|---:|---:|---:|---:|
| `Schedule::due_flags_with` | `src/schedule.rs:525` | **30** | 120 | 86 % | **32.4** |
| `Schedule::get_all_dates_with` | `src/schedule.rs:421` | 19 | 78 | 92 % | 19.2 |
| `check_rule` | `src/rules.rs:437` | 15 | **175** | 89 % | 15.3 |
| `rerun` (back-valuation replay) | `src/live.rs:607` | 14 | 101 | 97 % | 14.0 |
| `plan_with_rules` | `src/plan.rs:513` | 13 | 148 | 92 % | 13.1 |
| `CalendarRegistry::build` | `src/calendars.rs:84` | 12 | 105 | 89 % | 12.2 |
| `AccountCore::check_start_adjustments` | `src/account.rs:512` | 11 | 58 | 93 % | 11.0 |
| `AccountCore::open_base` | `src/account.rs:574` | 10 | 124 | 100 % | 10.0 |
| `solve_from` | `src/solver.rs:71` | 10 | 141 | 93 % | 10.0 |
| `terms_hash` | `src/state.rs:240` | 10 | 51 | 100 % | 10.0 |

`build_product_plan` (`src/plan.rs:726`) is also over 100 lines, but it has low complexity: it is
long and flat.

The one real risk is `due_flags_with`, which is both the most complex function and the
least covered of the hot spots. It already has four mutation exclusions in `.cargo/mutants.toml`
(infinite-loop mutants), so it is hard to test exhaustively. It is the best candidate for a
refactor: split the per-frequency stepping out of the windowing.

## 3. Code smells (clippy pedantic + nursery, 300 findings)

**Worth acting on (about 30):**

- **Numeric casts (23):** `cast_possible_truncation`, `cast_possible_wrap` and `cast_sign_loss`.
  Day offsets go between `i64` and `usize` with `as`, for example `AccountCore::offset` at
  `src/account.rs:816` does `days_from(..) as usize`, which wraps a negative offset to a huge index.
  Callers guard against this today, but nothing enforces it. Transaction-type indices go
  `usize → u16` at `src/live.rs:135,162,225,284` and `src/forecast.rs:73`. The fix is `try_from`,
  or a checked helper used in one place.
- **Long functions (8):** the `too_many_lines` list in section 2.
- **`needless_pass_by_value` (2):** `live::named` and `Schedule::arithmetic_error` take an error by
  value only to format it.
- **`missing_panics_doc` (2):** `AccountType::add_transaction_type` and `add_rate_type` can panic,
  and their docs don't say so.
- **`float_cmp` (1):** `brentq` at `src/solver.rs:332`. This is intended: it is a faithful port of
  scipy's root finder. Allow it at that site.

**Style noise (about 270), to skip or allow wholesale:** `redundant_pub_crate` (90), `use_self` (51),
`must_use_candidate` (26), `missing_const_for_fn` (25), `return_self_not_must_use` (24) and
`option_if_let_else` (10).

**Duplication, by reading the code (no duplicate detector is installed):**

- **New in this release.** `apply_calculated_instalment_live`, `fix_instalment_live` and
  `unfix_instalment_live` in `src/runtime.rs` repeat the slot loops of
  `ForecastAccount::{apply_calculated_instalment_from, fix_instalment, unfix_instalment}`. Also, the
  "repost frozen originals" block appears twice in `src/live.rs`, in `run_scheduled` and in
  `run_instalment`. About 40 lines in all; easy to pull into shared helpers.
- **Already there.** `AccountCore::check_start_adjustments` has two near-identical "adjusted
  occurrence before start date" blocks, one for schedules and one for the instalment schedule.

`#[allow(clippy::too_many_arguments)]` is set on `post_one` and `rerun` in `src/live.rs`.

## 4. A gap in CI

CI runs `cargo clippy --all-targets` **without `-D warnings`**, so a clippy warning never fails
CI. Locally I have been running `cargo clippy -- -D warnings`, which passes. Whatever lints we add
will only be gates once CI denies warnings.

## 5. Code that exists for esoteric cases

Complexity and smell metrics say nothing about whether code is *needed*. To find code that only
serves unusual cases I compared two coverage runs (same toolchain, nightly `llvm-cov`, doctests
included):

- **Realistic:** the 20 `PRODUCTS.md` catalog products, the mortgage goldens, the deposit product,
  the Python port, `scenarios`, `payment_study`, `live_equivalence`, the new live-instalment
  scenarios and the guide's doc examples (88 tests plus 37 doctests).
- **All:** every test.

Code the full suite runs but the realistic set never does exists only for cases no realistic
product reaches. I also checked what the demo (`transaction-rules-demo/engine`) calls, which
features the catalog uses, and traced each candidate line to the commit that added it with
`git blame`.

### Overall

| Measure | Result |
|---|---|
| Line coverage, realistic tests / all tests | 86.7 % / 96.8 % |
| Lines in library functions that only edge-case tests run | 778 |
| … of which reject bad input or format an error | 403 |
| … of which are behaviour | 375 (about 4 % of the library) |
| Functions no realistic test runs at all | 18 (118 lines) |
| Public functions the demo never calls | 35 of 127 |
| … that neither the demo nor the catalog nor the guide uses | 8 |

The 403 rejection lines are not esoteric: the engine takes product definitions from users, so it
has to reject bad ones, and the error tests exist for that. The **375 behaviour lines** are the
real candidates.

### Where the edge-only behaviour came from

| Origin (commit) | Behaviour lines | Mainly in |
|---|---|---|
| Native business-day adjustment and business-calendar 0.1 (`c6ab9d6`) | 118 | calendar precedence in `check_rule`, custom calculators, the implicit default calendar, per-rule calendar bindings, `account:` schedule references, `ClosestWorkingDay` window ends, `exclude_dates` |
| Account rules and account plans, 0.3 R2/R3 (`58ad982`, `3c0dd27`) | 49 | `check_transaction_rules` union logic, triggered-transaction rules, schedule overrides in `plan_with_rules` |
| This release (`443bbd2`) | 37 | `apply_calculated_instalment_live`, `unfix_instalment_live`, reposting a *frozen* instalment type from history in `run_instalment` |
| Engine split (`54f74d1`) | 32 | moved code; the same branches as below |
| Codex 0.3.0 review fixes (`1ad5c26`) | 15 | `resolve_after_change`: the maturity moving or the payment cutoff passing during a change |
| Code review 1 (`b1fe391`) | 12 | count limits in `check_names`, hardening |

The calendar work is the biggest source by a wide margin: a third of all edge-only behaviour.
The demo uses per-account calendar names and effective calendars, so part of it is real, but
custom calculators (`calendar_calculator`), per-rule calendar bindings and `exclude_dates` are
used by neither the demo nor any catalog product.

### Features nothing realistic uses

| Feature | Catalog | Demo | Tests | Note |
|---|---|---|---|---|
| `EndType::EndRepeats` / `ScheduleType::with_repeats` | 0 | 1 mention | 18 | counted schedules; every product ends by date or not at all |
| `calendar_calculator` (custom calculators) | guide only | 0 | 3 | |
| `exclude_dates` on schedules | 2 (docs) | 0 | 15 | |
| `DateValue::Dated` | 2 (docs) | 0 | 7 | |
| `valuation_difference` | docs | 0 | 6 | |
| `expression_cache_capacity` | docs | 0 | 0 | a tuning knob with no test at all |
| Triggered-transaction and rate *account rules* | 0 | yes | 1–8 | the demo needs these; the catalog should get one |
| Frozen instalment type on a live account | 0 | 0 | 1 | added in this release for completeness |

Public functions nothing outside the tests uses: `expr_id`, `transaction_amount`, `set_frame`,
`get_max_to_amount`, `shape_hash`, `with_repeats`, plus two `#[doc(hidden)]` hooks
(`shares_plan_with`, `bench_terms_hash`) that exist for tests and benches. Matching is by name, so
treat this list as a lead, not proof.

`Schedule::with_calendars` is the one public function that *no* test runs, realistic or not.

### Mutation-testing exclusions

`.cargo/mutants.toml` holds 16 exclusions. Each marks a guard that tests cannot reach or that
cannot change the result. Some are genuine equivalent mutants; others are defensive code for
situations that may never occur. The one I added in this release (`forecast_through_eod`'s early
return) is the second kind.

### What I'd do with it

1. **Don't cut anything in 0.3.2.** Removing public API is a breaking change, and 0.3.x is
   meant to be additive.
2. **Decide per feature, with the product owner:** `EndRepeats`, custom calendar calculators,
   per-rule calendar bindings, `exclude_dates`, `DateValue::Dated` and the frozen-instalment
   replay. For each one, either add a catalog product that needs it (so it is exercised by
   realistic tests) or deprecate it in 0.3.x and remove it in 0.4.
3. **Add a catalog product with a triggered rule and a rate rule,** because the demo depends on
   both and the catalog doesn't cover them.
4. **Keep the comparison as a recurring report:** two `llvm-cov` runs and a short script, the
   same way the CRAP report works (item 4 in section 6). A rising "edge-only behaviour" count is
   the signal that speculative code is piling up.
5. **Before adding code for a reviewer's "what if",** ask for the product that needs it. Code
   review rounds are the second-largest source of edge-only code after the calendar work.

## 6. Proposed setup

1. **Make clippy a gate:** change CI to `cargo clippy --all-targets -- -D warnings`.
2. **Complexity limits through clippy**, using a `clippy.toml` plus a `[lints.clippy]` table in
   `Cargo.toml`:
   - `cognitive_complexity = "warn"` with `cognitive-complexity-threshold = 15`. Today only
     `due_flags_with` (30) and `get_all_dates_with` (19) break it.
   - `too_many_lines = "warn"` with `too-many-lines-threshold = 100`. Today 8 functions break it.
   - Mark today's offenders with `#[expect(clippy::..., reason = "...")]`. New code is then held to
     the limits while the old code is paid down one function at a time, and each `expect` fails
     once its function gets under the limit, so the baseline can only shrink.
3. **Selected pedantic lints as warnings** (not the whole group): the three `cast_*` lints,
   `needless_pass_by_value`, `missing_panics_doc`, `redundant_closure_for_method_calls` and
   `similar_names`. Fix the 23 casts and the 4 other findings, with an `allow` plus a reason on
   `brentq`'s `float_cmp`.
4. **A CRAP report** in CI, published as a report rather than a gate: a short script that joins
   the clippy complexity JSON with `cargo llvm-cov --lcov`, which is what produced this report.
   The alternative is the `debtmap` crate, which does the same thing but needs `cargo install`.
5. **API compatibility:** `cargo-semver-checks` in the release steps. It would have flagged the
   two new public fields on `AccountState` automatically. Needs `cargo install`.
6. **Optional:** `rust-code-analysis-cli` (Mozilla) if you want McCabe cyclomatic complexity, the
   maintainability index and Halstead metrics as a trend. Needs `cargo install`.

### Done in 0.3.2

Items 1–3 and the duplication from section 3: CI denies clippy warnings, the complexity limits are
in `clippy.toml` with nine `#[expect]`s on today's offenders, and the cast, pass-by-value,
panics-doc and redundant-closure lints are on for library code with every finding fixed.
`similar_names` was left off: its only findings are the deliberate `sod`/`eod` pairs in
`plan.rs`. Item 5 (`cargo-semver-checks`) was not installed.

### As first proposed before 0.3.2

- The decisions in section 5 come first: fixing casts or setting limits on code that may be
  deprecated is wasted effort, so settle what stays before item 3.

- Items 1–3, including fixing the 23 casts and the other findings, and removing the new
  duplication from section 3.
- Item 5, if you're happy for me to `cargo install cargo-semver-checks`.

### Proposed after 0.3.2

- Refactoring `due_flags_with` and `check_rule` below the limits.
- The CRAP report in CI (item 4).
