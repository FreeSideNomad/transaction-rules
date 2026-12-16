# Code quality report: transaction-rules 0.4.0

This report measures library code only (`src/`), with the same method as
[the 0.3.2 report](code-quality-0.3.2.md):

- **Complexity:** clippy's `cognitive_complexity` and `too_many_lines`, with every function
  scored.
- **Smells:** clippy's `pedantic` and `nursery` groups.
- **Risk:** per-line coverage from `cargo llvm-cov --all-targets`, combined with complexity into
  a CRAP score: `cc² × (1 − coverage)³ + cc`.

## 1. Before and after

| Measure | 0.3.2 | 0.4.0 |
|---|---|---|
| Public functions (whole crate) | 143 | 126 |
| Public functions on `AccountTypeRuntime` and its builder | 58 | 48 |
| Duplicate API families | 6 (the `_live` calls, `forecast_live*`, `check_rules*`, `Schedule::*_with`, singular calendar setters, three ways to evaluate) | 0 |
| Schedule code | in transaction-rules (`schedule.rs`, 5 public queries, 6 crate-private helpers) | in business-calendar 0.2 (3 public queries: `is_due`, `get_all_dates`, `occurrences`); transaction-rules keeps only date helpers |
| Clippy `pedantic` + `nursery` findings | 300 in the 0.3.2 report; 256 as published | **0**, and both groups are now a CI gate |
| Lint exceptions in library code | – | 2, both with a written reason: `float_cmp` in `brentq` (exact zero and same-point tests are part of the algorithm) and `ref_option` on a serde `with` helper (serde dictates `&Option<T>`) |
| Cognitive complexity, median / 90th percentile | 2 / 4 | 1 / 3 (scored over every function and closure, so not directly comparable) |
| Functions with complexity ≥ 10 / ≥ 15 / > 25 | 10 / 3 / 1 | 1 / 0 / 0 |
| Highest complexity | 30 (`Schedule::due_flags_with`) | 10 (`compute_payment_cutoff`) |
| Functions over 100 lines / over 60 | 8 / 14 | 0 / 8 |
| Complexity exceptions (`#[expect]`) | – | **0** |
| Functions with CRAP > 30 | 1 (`due_flags_with`, 32.4) | **0** |
| Functions with complexity ≥ 4 and coverage < 80 % | 1 (`History::new`, 74 %) | 1 (the same) |
| Line coverage (CI gate 95 %) | 95.5 % | 96.3 % |
| Tests | 405 | 408 (the schedule unit tests moved to business-calendar) |

business-calendar 0.2.0, measured the same way: highest complexity 11 (`CalendarIndex`'s
intersection, unchanged from 0.1), 0 functions over 60 lines, line coverage 99.1 %, 58 tests
including a property test of `Schedule` against a reference implementation. Every viable mutant
of the new schedule code is caught (119 of 119; 7 exclusions, each with a written reason).

## 2. What changed

**Duplication removed.**
- The instalment calls (`calculate_payment`, `calculate_payment_from`, `fix_instalment`,
  `unfix_instalment`, `apply_calculated_instalment`, `instalments` and `payment_cutoff`) each
  exist once. They take either account type through the sealed `ChangeableAccount` trait, the
  pattern `apply_changes` already used.
- `projection` replaces both `forecast_live` calls.
- `check_rules`, the `Schedule` queries and the calendar setters each have one form.

**Every lint finding fixed.**
- The 0.3.2 release already fixed 44 of the 300 findings: the 23 numeric casts now go through
  checked helpers (`add_offset`, `offset_from`, `type_index`), plus the pass-by-value, panics-doc
  and redundant-closure findings.
- 0.4.0 fixes the other 256:
  - Most were fixed by clippy's automatic fixes and checked by the test suite: `use_self`,
    `must_use`, the 92 `redundant_pub_crate` findings, literal separators and similar.
  - The rest were fixed by hand: the missing `# Errors` docs, the `map_or` rewrites, items
    declared after statements, the `Debug` impl, the `sod`/`eod` names flagged by
    `similar_names`, and the long first doc paragraphs.
**Complexity: every function under the limits, with no exceptions.** The 9 functions over the
limits were split, not suppressed. (An earlier draft of this release silenced them with
`#[expect(clippy::cognitive_complexity)]`; those are all gone.)
- `check_rule` into one check per rule kind; `CalendarRegistry::build` into registration,
  defaults and schedule checks; `open_base` into properties, dates and start schedules;
  `live::rerun` into replay, frozen checks and adjustments; `plan_with_rules` and
  `build_product_plan` by rule kind; `solve_from` into slot selection, last-payment adjustment
  and the root search.
- `Schedule::due_flags_with` and `get_all_dates` left the crate (next section).

**Schedules moved to business-calendar 0.2.** The Python original's `Schedule` has two queries,
`is_due` and `get_all_dates`. The Rust port had grown five more, used only inside the crate. Now:
- business-calendar owns `Schedule`, `Frequency`, `EndType` and the 50-year horizon, with
  `is_due`, `get_all_dates`, and `occurrences` (each due date in a window with the scheduled date
  it comes from). Everything else is private.
- transaction-rules builds its forecast due-flags and its start-date and payment-cutoff checks on
  `occurrences`, and uses one adjustment enum, `BusinessDayCalculation`. Its own
  `BusinessDayAdjustment` and the per-schedule calendar names are gone.

- 26 functions became `const fn`. That is a promise that they stay free of side effects.
- In `brentq` the solver now uses `mul_add` and `f64::midpoint` where clippy suggested them.
  Every golden figure and solver step count is unchanged.

**Conventions made explicit** in `src/lib.rs`:
- Items inside private modules are `pub`, and the public API is what `lib.rs` re-exports.
  Clippy's `redundant_pub_crate` enforces this.
- rustc's `unreachable_pub` enforces the opposite convention, so it is switched off. The two
  lints are the two halves of a style choice, so they can't both be on.

## 3. Gates in CI

- `cargo clippy --all-targets -- -D warnings`, with `clippy::pedantic` and `clippy::nursery`
  enabled for library code.
- Complexity limits in `clippy.toml`: cognitive complexity 15, 100 lines per function. No
  function is exempt.
- Line coverage of at least 95 %.
- Mutation testing on each pull request's changed lines.
  - Each exclusion in `.cargo/mutants.toml` names a mutant that can't change behaviour, with the
    reason. Only the `brentq` ones are anchored to line numbers (its operators repeat on nearby
    lines); the rest match by function, so moving code does not silently re-enable them.
  - The schedule exclusions moved to business-calendar with the code.

## 4. Performance

Measured on Apple Silicon, release build, idle machine, two alternating rounds of 0.3.2 (`405e461`)
and 0.4.0; figures are the second round. `bench_schedule` is new in 0.4.0 and was also built
against 0.3.2's API for the comparison.

| Benchmark | 0.3.2 | 0.4.0 |
|---|---|---|
| `calculate_payment`, 30-year mortgage (15 forecasts) | 15.0 ms | 15.1 ms |
| Live day-end, 0 / 5 rules | 0.57 / 0.57 µs | 0.58 / 0.62 µs |
| `pending`, 5 rules | 0.44 µs | 0.46 µs |
| `load_state`, 5 rules | 6.5 µs | 6.6 µs |
| `terms_hash`, 5 rules | 0.60 µs | 0.59 µs |
| `get_all_dates` to 2054, monthly, 2 excluded | 10.2 µs | 6.4 µs |
| `get_all_dates`, monthly, 240 repeats | 6.5 µs | 5.3 µs |
| `get_all_dates`, monthly, next business day | 29.5 µs | 22.8 µs |
| `get_all_dates`, monthly, closest business day | 32.0 µs | 25.3 µs |
| `get_all_dates`, daily | 97.4 µs | 85.7 µs |

What this means:
- **Forecasts, solves and live accounts: no change beyond run-to-run noise** (about ±4 % on the
  sub-microsecond live figures; the two rounds swapped which version was ahead). The refactors
  split functions but kept the same loops, and the generic instalment calls compile to the same
  code as the old `_live` copies.
- **Schedule queries are 12–37 % faster.** `get_all_dates` skips the 50-year horizon arithmetic
  for dates well inside it, and only tracks duplicates when a calendar can map two scheduled dates
  to one business day.
- **One regression found and fixed before release.** The first build of the moved schedule
  computed the horizon on every query and always built a duplicate set: the daily
  `get_all_dates` took 355 µs, 3.6× 0.3.2. The fix above brought it to 86 µs.
- The forecast's due flags now come from `occurrences`, an iterator over the window, instead of a
  hand-written flag loop. It is not separately visible in the mortgage solve, whose time is
  dominated by formula evaluation (58 ns per accrual × 15 forecasts × 30 years of days).

## 5. What is left

No function is near the complexity limits (15): the highest is 10 here and 11 in business-calendar. What remains:

- business-calendar's code from 0.1 (calendars and indexes) has 60 clippy `pedantic`/`nursery`
  findings. Its new schedule module has none, but the crate does not gate on those groups yet.
- **Code only edge-case tests reach.** Section 5 of the 0.3.2 report stands, apart from the
  removed `_live` calls. The unused features it lists come from the Python original
  (`EndRepeats`, `exclude_dates`, `valuation_difference` and others). They stay, and they need
  catalog products that use them rather than removal.
