# Changelog

## 0.6.0 (2026-12-26)

Two new concepts: account types with strategies, and extensions. A product that uses neither gives the same
postings as with 0.5.0, and what 0.5.0 saved loads.

Breaking, in Rust code only:

- `ExternalTransaction` has a new public field, `detail`: write `detail: None`, or use the new
  `ExternalTransaction::new`.
  An application that reads this type from a request now accepts a `detail` too. The next call is then refused until the
  details were taken with `take_details`: do that, or set the field to `None` first.
- `AccountType` (`extensions`, `extension_order`), `TransactionType` (`inactive`) and `AccountState` (`extensions`,
  `extension_snapshots`) have new public fields. This matters where they are written out in full.
- A validation with an `active_when` in its JSON is refused. 0.5.0 ignored it, as it does with other unknown fields.
- `post_back_valued`, `reverse` and `apply_changes` take `impl Into<PostingHistory>`. `&Vec<Transaction>`, `&[Transaction]`
  and `&[Transaction; N]` convert; for all else, such as `&mut Vec<Transaction>`, pass `&history[..]`.
- `serde_json` is now a dependency, with its feature `float_roundtrip`, for the configuration and the saved state of
  extensions.

Fixed:
- **An `advance` that failed after more days than `max_back_value_days` lost the record of issued postings.** The error came
  back and the balances were right, but the next late entry, reversal or back-dated change was refused with the right
  history, and accepted with an incomplete one. This was so in 0.5.0 too, whenever a formula failed on a later day.
  With 0.5.0, do not go on with an account after a failed `advance`: load it again as it was saved before the call.

New:
- **Account types with strategies.** An `AccountTypeDefinition` holds what a family of products shares, and names what
  differs as strategies with choices. `active_when` on a transaction type, schedule, scheduled or triggered transaction,
  constraint, named formula, rate table, instalment or setting of an extension says for which choices it applies. A `Product` is a small file with its choices, its
  `values` and its settings of extensions. `AccountTypeDefinition::resolve` makes the full `AccountType` of both and refuses
  what does not fit together. Also new: `Conditional`, `Choices`, `ExtensionOfType` and `Setting`. See the guide and number 21
  of the product catalog.
- **Extensions**: code with its own typed state for each account, set up in the product (`AccountType::extensions`)
  and registered with `RuntimeBuilder::extension`. It hears the start and end of each day and every posting, and
  answers with postings. Formulas read its numbers and dates as `account.<extension>.<name>`. The state is saved with the
  account and taken back in time for late entries, reversals and changes of terms, so that adjustments come from
  back-valuing as before. New: `Extension`, `ExtensionContext`, `ExtensionEvent`, `ExtensionSettings`, `ExtensionStates`,
  `StateMut`, `AccountCore::extension_state` and, for tests, `AccountTypeRuntime::check_run_again`. See the guide.
- **Several extensions in one product** run in the order of `AccountType::extension_order`. One can read the numbers and
  dates of those before it.
- **An extension can look ahead**: due dates to come, and a named formula for a day to come
  (`ExtensionContext::number_on`), by the terms in force on the day of the event.
- **Changed numbers of extensions**: a product lists in `ExtensionSettings::publish` what the outside wants to hear of, and
  `AccountTypeRuntime::published_numbers` and `number_changes` tell what a call changed.
- **`ExternalTransaction::detail`**: JSON for the extensions, such as the invoice that a payment is for.
  `AccountTypeRuntime::take_details` returns it by sequence. Store it, and pass it with the postings in `PostingHistory::new`.
- **`TransactionType::inactive`**: a type that the product does not have, but that keeps its place. No new entry,
  schedule, trigger, instalment, account rule or extension can post it. Corrections of postings that an earlier version of
  the product made still can.
- `ExternalTransaction::new` and `with_detail`.
- `AccountState`, `Transaction`, `ExternalTransaction`, `Details` and `Pending` can be stored in binary formats that do not
  describe themselves, such as `postcard`. Before, they were written but could not be read back. Their JSON now has the
  fields that are empty too.

## 0.5.0 (2026-12-22)

Breaking, with no migration: products, saved accounts and pending day-ends from 0.4 may be refused.

- **Schedules come from `business-calendar` 0.3.**
  - `Frequency::MonthEnd` is removed, in code and JSON. Use `Frequency::Monthly` with day of month
    31: `.with_day_of_month("31")` on a `ScheduleType`, `.with_day_of_month(31)` on a `Schedule`.
  - The 50-year horizon applies only to schedules without an end, and to all of those. A schedule
    with an end date or a number of repeats runs to it. A plain daily schedule without an end used to
    have no horizon: one that starts before the account now stops before the account does, and a
    live account open for more than 50 years stops accruing on it.
  - `Schedule` and `ScheduleType` have a new public field, `day_of_month` and
    `day_of_month_expression`.
- `InstalmentType::solve_for_zero_position` is renamed `solve_for_zero`, in code and in product
  JSON, because it can name a formula. There is no alias: product JSON with the old name is refused.
- **The open day of a live account is now its business date.** `LiveAccount::open_day()`,
  `AccountState::open_day`, `Pending::day` and `Error::StalePending { day, .. }` are renamed
  `business_date`, and `PendingStaleReason::DayMismatch` is `BusinessDateMismatch`, in code, saved JSON
  and messages. There are no aliases: saved states, live accounts and pending day-ends with the old
  names are refused.
- **Requires `safe-expr` 0.3 and `business-calendar` 0.3.** Types of both are part of this crate's API,
  so an application that also depends on either directly must move to 0.3 with it.
- `AccountType` has a new public field, `named_formulas`, and `Transaction` has `reverses`.
- **Every posting has an `action_date`,** the day it was booked; `value_date` is the day it counts
  from. The engine sets it. They differ only on live accounts, for back-valued postings, what those
  trigger, adjustments and reversals: these are booked on the business date. It is required in JSON, so
  postings and forecast accounts saved by 0.4 are refused.
- `post_back_valued` and a back-dated `apply_changes` refuse with `Error::InvalidParams` any history
  that is not exactly what the account issued for the days run again: with a posting missing, added or
  changed. They used to return adjustments for the difference. An application that deletes a posting
  from its store and lets a re-run correct the rest must use `reverse`.
- For this, `AccountState` has a new field, `issued`: per day of the snapshots, an `IssuedPostings` with
  the number and digests of the postings issued. It is required, so states and live accounts saved by
  0.4 are refused.
- Days cannot be run again (`Error::AccountMismatch`) if a type posted on them had other position
  rules in the product version of that time. This changed balances without a posting. A change to an
  internal type, or to the order of the types, is not noticed: see the guide's section on upgrades.
- Formulas are type-checked when the runtime is built, and account rules when they are checked or
  attached. The built-in names have declared types, so `account.start_date + 1` or
  `value_date + account.balance` is refused there and not on the first day it runs. So is a formula
  whose result cannot fit its place: amounts, intervals and numbers of repeats must be numbers,
  schedule dates must be dates, validations and constraints must be bools. A name the application
  registers without a type is checked when the formula runs, as before. A schedule's expressions
  are checked even if the application always replaces the schedule through
  `OpenParams::with_schedule`, so a placeholder must have the right type: a date for the start, not
  `"0"`.
- `apply_changes` on a projection of a live account is refused with `Error::InvalidParams`. It used
  to succeed and silently forget the live balance: forecasts then started from zero on the account's
  start date. Apply the change to a clone of the live account and take a new projection of it.
- **`adjust_last_payment` gives a last payment in whole cents or `Error::UnsolvablePayment`.** A
  product that capitalises unrounded interest is refused whenever the last payment would not be
  whole cents. 0.4 refused it only if the payment's transaction type is rounded to the cent; with
  one that keeps maximum precision it returned a payment such as 888.463199... Round the interest
  that is capitalised to the cent to avoid the error.
- `forecast` and `forecast_with_external` to a date more than 50 years after the account's start date
  are refused with `Error::InvalidParams`. They used to return `Ok` with nothing posted after that
  date, so a projection of an old live account silently stood still.
- A product is refused with `Error::InvalidProduct` when a frozen transaction type is posted by
  both the instalment and a scheduled transaction at a different timing (one at start of day, the
  other at end of day). A back-dated re-run reposted that day's stored postings in both phases,
  so an unrelated back-valued posting could silently double the frozen debit while returning
  `Posted`. Account rules that would add such a scheduled transaction are refused too. Products
  that used this shape must give the scheduled transaction its own frozen type; same-timing
  sharing is unaffected. Found by the 0.4.0 review (TR-001); tests in `tests/code_review_3.rs`.
- `terms_hash` covers a schedule's day of month, so a pending day-end computed by 0.4 is stale.
- Error messages say more. A formula that fails to compile says what uses it:
  ``in expression `...` of scheduled transaction 'interest': ...``. One that fails in a schedule
  names the schedule, one in a forecast's triggered transaction its type and date, and one an
  instalment is solved for the solve. The solver's error for a search range without a sign change
  says "the balance has the same sign ...", not "the position ...".

New:
- **`AccountTypeRuntime::reverse`** takes one external posting out of a live account, such as a returned
  cheque or a bounced payment, with everything it triggered, and runs the days from its value date
  again without it. Nothing is deleted: it returns reversals, whose `reverses` names the posting they
  take out, and adjustments. The application stores them and passes them in later histories like any
  other posting. The guide now states the rule that postings are only ever added.
- **Named formulas.** `AccountType::add_named_formula("total_due", "account.principal_due +
  account.interest_due")` defines a formula that others read as `account.total_due`: product
  formulas, account rules, `evaluate` and other named formulas. They are data on the product, a list
  of `NamedFormula`, compiled once when the runtime is built and evaluated on each read. Nothing is
  stored on the account, and `shape_hash` does not cover them, as it covers no other formula.
  Refused when the runtime is built: cycles, formulas that nest too deep or grow too large with the
  formulas they read, any use of `transaction`, names that cannot be read in a formula, and names
  already taken by a position, property, date, `start_date` or another named formula. An error while one is evaluated names it and the formula that read it.
- **An instalment can be solved for a named formula**, such as the total of two positions, or one
  that stops at zero, such as `max(account.principal, 0)`.
- **The order of triggers is now a promise:** those on the same transaction type run in the order they
  were added to the product, and each sees what the ones before it did. They always ran in this way.
- **Day of month.** `ScheduleType::with_day_of_month`, an expression such as
  `day(account.start_date)`: monthly dates fall on that day, or on the last day of a shorter month.
  A loan first due at `account.start_date + months(1)` no longer drifts to the 29th when it starts
  on 30 or 31 January. The sample mortgage uses it.
- **Formula functions** `year_fraction(convention, from, to)` and
  `instalment_fraction(from, to, start_date, months)`. An application's function of the same name
  replaces them. Round their interest to 12 digits before the cent, or exact half cents can go the
  wrong way: see the guide's day-count section.
- `DayCount`: six day-count conventions with an exact `year_fraction` between two dates
  (`YearFraction`, in integers), read from and saved as a code such as `ACT/360`.
- `instalment_fraction`: the part of a year when each instalment period counts as 30 days a month,
  spread evenly over its actual days, as in Apache Fineract.
- **Moves to `safe-expr` 0.3**: rounding modes (`round(x, 2, 'half_up')`), lambdas over
  collections an application registers, and type checks when a formula is compiled.

## 0.4.0 (2026-12-15)

Removes duplicate API added in the 0.3 line, and moves schedules to `business-calendar` 0.2.
Saved accounts and product JSON from 0.3 must be rewritten (see the schedule entry below).

Behaviour changes:
- On projections of live accounts, `forecast` to a date before the open day returns
  `Error::InvalidParams` (it did nothing), and `apply_calculated_instalment` leaves the slots on or
  before the open day alone, as solves already did.
- Live accounts stop a schedule at its 50-year horizon, as forecasts do (they ran past it).
- A schedule supplied in `OpenParams::schedules` adjusts by its definition's calendars.
- At open, a due date before the account start that is scheduled on or after it is checked across
  the schedule's dates, not only the first.

- **Schedules come from `business-calendar` 0.2.** `Schedule`, `Frequency`, `EndType`,
  `HORIZON_YEARS` and `horizon` are re-exported from it, with the Python original's two queries,
  `is_due` and `get_all_dates`, and `occurrences` (due dates in a window with the scheduled date
  each comes from). Their errors are `CalendarError`; account queries still return `Error`.
  - `BusinessDayAdjustment` is removed; schedules use `BusinessDayCalculation`. Migration, in code
    and in product and saved-account JSON: `NoAdjustment` → `AnyDay`, `NextWorkingDay` →
    `NextBusinessDay`, `PreviousWorkingDay` → `PreviousBusinessDay`, `ClosestWorkingDay` →
    `ClosestBusinessDayOrNext`, `NextWorkingDayThisMonthOrPrevious` →
    `NextBusinessDayThisMonthOrPrevious`.
  - `Schedule::is_due_on` is removed: `is_due` is the one query, with the horizon.
  - `Schedule::calendar_names` and `Schedule::with_calendars` are removed: a schedule's calendars
    come from its `ScheduleType`, then the account, then the runtime default. The calendar hash no
    longer covers per-schedule names, so a 0.3 account saved with calendars fails to reopen with
    `Error::AccountMismatch`; open it again from its parameters.

- **One set of instalment calls for both account types.** `calculate_payment`,
  `calculate_payment_from`, `apply_calculated_instalment`, `fix_instalment`, `unfix_instalment`,
  `instalments` and `payment_cutoff` take any `A: ChangeableAccount` (a `ForecastAccount` or a
  `LiveAccount`), the way `apply_changes` already did. On a live account they keep 0.3.2's rules:
  slots on or before the open day are history, and solves start from the live positions.
  Removed: `calculate_payment_live`, `calculate_payment_from_live`,
  `apply_calculated_instalment_live`, `fix_instalment_live`, `unfix_instalment_live`,
  `instalments_live`, `payment_cutoff_live`. Migration: drop the `_live` suffix.
- **`projection` replaces `forecast_live` and `forecast_live_with_external`.**
  `AccountTypeRuntime::projection(&LiveAccount) -> Result<ForecastAccount, Error>` returns a
  forecast account that continues the live account from its open day; forecast or solve it like
  any forecast account. Migration: `rt.forecast_live(&live, to)?` becomes
  `{ let mut p = rt.projection(&live)?; rt.forecast(&mut p, to)?; p }` (`forecast_with_external`
  for the `_with_external` form). Forecasting a projection to a date before its open day returns
  `Error::InvalidParams`, as `forecast_live` did.
- **`check_rules` takes the account calendars.** `check_rules(rules, account_calendars)` replaces
  `check_rules` and `check_rules_with_calendars`. Migration: add `&[]` to `check_rules` calls;
  rename `check_rules_with_calendars` to `check_rules`.
- **`Schedule` queries take the calendar.** `is_due(date, calendar)` and
  `get_all_dates(to, calendar)` take an `Option<&CalendarIndex>` and replace the `_with` variants.
  Migration: add `None` to calls without a calendar; drop `_with` from the others.
- **Plural calendar setters only.** `OpenParams::with_calendar`, `ScheduleType::with_calendar`,
  `Schedule::with_calendar` and `RuntimeBuilder::default_calendar` are removed. Migration:
  `.with_calendar("GB")` becomes `.with_calendars(["GB"])`, likewise `default_calendars`.
- **`Expressions::evaluate` is no longer public.** Use `AccountTypeRuntime::evaluate`, which also
  checks the account and sets the value date. `Expressions::expr_id` and `eval` stay as the
  precompiled fast path.
- **Lint gate: clippy's whole `pedantic` and `nursery` groups** for library code, with every
  finding fixed (256 at the start of 0.4.0). Visible effects: `#[must_use]` on builders and
  getters; 26 functions are `const fn` (a promise that they stay free of side effects);
  `AccountType`, `AccountState`, `RateType`, `TransactionType` and `InstalmentType` derive
  `Eq`; `# Errors` docs on every fallible
  public function. Items inside private modules are `pub` (clippy's `redundant_pub_crate`
  convention; the public API is what `lib.rs` re-exports). The one exception is `float_cmp` in
  `brentq`, whose exact zero and same-point tests are part of the algorithm.
- **`brentq` uses fused multiply-add** (`mul_add`) and `f64::midpoint` where clippy suggests them.
  Every golden figure and solver step count in the tests is unchanged.

## 0.3.2 (2026-12-15)

Live accounts support products with an instalment. No existing method signature changes; the only
source-level change is two new public fields on `AccountState` (code that builds one with a struct
literal must set them).

- `open_live`, `load_state` and `reopen_live` accept a product with an instalment (0.3.1 refused
  it with `Error::InvalidProduct`). A live account stores its instalment slots; `advance`, `roll`
  and `pending` post each instalment on its adjusted date at its stored amount, as a forecast does.
- Instalments on or before the open day are history: they cannot be solved, fixed or unfixed
  (`Error::InvalidParams`). New calls for the slots after it, starting from the live positions on
  the open day: `AccountTypeRuntime::{calculate_payment_live, calculate_payment_from_live,
  fix_instalment_live, unfix_instalment_live, apply_calculated_instalment_live, instalments_live,
  payment_cutoff_live}`.
- Forecasting a live account on a copy: `AccountTypeRuntime::{forecast_live,
  forecast_live_with_external}` return a `ForecastAccount` projected from the open day's
  positions, holding only the projected postings; `ForecastAccount::forecast_from` names that open
  day. Solving such a projection leaves its slots on or before the open day alone.
- `apply_changes` on a live account with an instalment re-derives the slots after the open day and
  re-solves them from the later of the batch's affected date and the day after the open day
  (`Applied::solved`). Back-dated batches and `post_back_valued` re-run past instalments at their
  stored amounts (frozen instalment types are reposted from `history`), so they never adjust them.
- `AccountState` gains `instalments: Vec<(Date, Decimal, bool)>` (date, amount, fixed) and
  `adjusted_last: Option<Date>`, both omitted from JSON when empty, so states of products without an
  instalment serialise as in 0.3.1. `LiveAccount` serialises `instalments` and `adjusted_last` the
  same way. `load_state` / `reopen_live` refuse slots after the open day that are not the product's
  instalment dates (`Error::AccountMismatch`).
- A live account's `terms_hash` also covers its instalment slots when it has any, so solving,
  fixing or unfixing a slot makes an earlier `Pending` stale (`PendingStaleReason::TermsChanged`).
  Without an instalment it is unchanged.

Quality gates (no behaviour change):

- CI runs `cargo clippy --all-targets -- -D warnings`, so clippy warnings fail the build.
- Library code is held to a cognitive complexity of 15 and 100 lines per function (`clippy.toml`).
  The nine functions over those limits today carry an `#[expect(...)]` with a reason, which fails
  once a function gets under the limit, so the baseline can only shrink.
- The cast lints (`cast_possible_truncation`, `cast_possible_wrap`, `cast_sign_loss`),
  `needless_pass_by_value`, `missing_panics_doc` and `redundant_closure_for_method_calls` are on for
  library code; every finding is fixed. Day offsets go through checked helpers instead of `as`.
- `reports/code-quality-0.3.2.md` records the baseline: complexity, CRAP scores, smells and code
  that only edge-case tests reach.

## 0.3.1 (2026-12-13)

- Add the explicit crates.io documentation link to docs.rs.

## 0.3.0 (2026-12-13)

Account-level rules, value-dated account dates, atomic change batches, instalment re-solving and native business-day adjustment.

- Native business-day adjustment & `business-calendar 0.1` integration: re-exports
  `business_calendar` (`Calendar`, `WeekendMask`, `BusinessDayCalculation`,
  `BusinessDayCalculator`, `CalendarIndex`, `HolidayDate`, `CalendarError`) and
  `calendar_namespace`. All five `BusinessDayAdjustment` conventions are supported natively,
  adding `BusinessDayAdjustment::NextWorkingDayThisMonthOrPrevious` (Modified Following).
  Use checked `Calendar::try_get_*` methods for adjustments, `CalendarIndex::from_calculators`
  for custom calculators and `CalendarIndex::intersection` for compiled calendars.
- Calendar registration, selection & queries: `RuntimeBuilder::{calendar, calendar_calculator,
  default_calendar, default_calendars}`, `ScheduleType` / `Schedule` `.with_adjustment`,
  `.with_calendar` and `.with_calendars` (`calendar_names`), `OpenParams::{with_calendar,
  with_calendars}` (`calendar_names`), and `AccountTypeRuntime::{calendar, default_calendar_names,
  effective_calendar_names, check_rules_with_calendars, is_schedule_due, payment_cutoff}`.
  Precedence resolves `Schedule` -> `Account` -> `Runtime default`, intersecting multiple names
  into a cached joint `CalendarIndex` while preserving no-rule `Plan` sharing across accounts with
  different calendar selections. Expired joint-calendar entries are removed from both the
  lookup map and the eviction queue.
- Shifted maturity solving & state fingerprinting: `SolveWindow { maturity, cutoff }` and
  `payment_cutoff` extend instalment solving when a maturity payment shifts onto a later business
  day (rejecting opening occurrences shifting before `start_date` and shifted cutoffs past the
  50-year horizon). `AccountState` persists optional `calendar_names` and `calendar_hash` (`None`
  when unadjusted), `reopen` / `load_state` verify
  calendar bindings, and `Pending.terms_hash` tracks resolved calendar bindings
  (`PendingStaleReason::TermsChanged` on incompatible calendar rule changes).

- Account rules: `AccountRule`, `RuleAction` (`Add`, `Replace`, `Suppress`), `RuleKind`
  (`Schedule`, `ScheduledTransaction`, `Trigger`, `Rate`), `RuleBody` and `Period`. Account-added
  rules live in the account's own namespace (`account:<name>` for schedules; `accountRate.<name>`
  for account-added rate tables).
- Atomic change batches: `AccountTypeRuntime::apply_changes`, `AccountChange` (`Attach`, `Close`,
  `Date`, `Property`) and `Applied { solved }`. Forward and open-day changes apply from now on
  without recomputing; back-dated changes on live accounts recompute through the back-valuation
  path within `max_back_value_days` (keeping frozen postings as stored, never rejected by
  constraints).
- Value-dated account dates (`DateValue`) and implicit `value_date` reads: `account.<property>`
  and `account.<date>` now read the value in effect on `value_date` (in 0.2, `account.<property>`
  errored on a value-dated property). Product schedules follow dated-date boundaries through
  derived segments.
- Forecast instalment re-solving & explicit slot fixing: `AccountTypeRuntime::calculate_payment_from`
  (atomic on a clone, leaving the account unchanged on failure), `AccountTypeRuntime::instalments`,
  `AccountTypeRuntime::fix_instalment`, and `AccountTypeRuntime::unfix_instalment`. `fixed` marks
  only caller-fixed slots (`adjust_last_payment` adjusts the final payment without fixing it),
  solving includes end-of-day instalments due on the maturity date (`forecast_through_eod`),
  adjusted solves fail atomically if the adjustment loop cannot reach exact zero, `Solved.last_payment`
  always reports the final slot (including user-fixed slots), paid-off loans (`|balance| < 0.01`)
  allow suppressing remaining slots via `apply_changes`, and when every remaining slot to maturity
  is fixed, solving succeeds unchanged if the projected closing balance is under one cent and
  refuses with `Error::UnsolvablePayment` naming the balance otherwise. `apply_changes` on a
  forecast account with an instalment re-derives slots and re-solves from the batch's
  affected-from date (re-evaluating start-date schedules when a date changes from the start date).
- `calculate_payment` and `calculate_payment_from` now return a clearer error naming the date range
  and maturity when no unfixed instalment lies on or before the maturity (previously Brent's method
  reported no sign change).
- Inspection, upgrades and caching: `AccountTypeRuntime::rules`, `AccountTypeRuntime::resolved_on`
  (`Result<Resolved, Error>`, `Source`), `AccountTypeRuntime::check_rules`, and
  `RuntimeBuilder::expression_cache_capacity` (backed by `safe-expr 0.2`'s bounded `ProgramCache`,
  `parse_decimal_literal`, and `Environment::has_namespace`).
- `Pending` records `terms_hash` (FNV-1a over `start_date`, plain `dates`, `schedules`, `rules`,
  dated dates, properties and dated properties, hashing decimals as normalised `(mantissa, scale)`
  and allocating no dated series when none are present) plus `base_untaken` when custom namespaces
  read `acc.transactions()`; `roll` refuses a `Pending` computed under other account terms or after
  observed untaken postings change. Custom namespaces evaluated during `pending` see untaken
  postings on the account.
- Public equality & hardening: `PartialEq`/`Eq` on `OpenParams`, `Applied`, `Solved`,
  `TransactionDifference`, `ExternalTransaction`, `Transaction`, `Calendar` and `Schedule` (cache
  field removed); forecast schedules with rules keep the 0.2 schedule-own 50-year horizon parity;
  build/load/deserialisation/replay hardening (`check_names` duplicate, reserved `start_date` and
  `u16::MAX` checks, eager product `Plan`, `sparse_instalments` horizon/overflow bounds, snapshot
  & `History` sequence checks, atomic `AccountMismatch` refusal on replay if a compatible upgrade
  retired a frozen scheduled slot, `RateType::get_fee` `to <= from => 0`, lower-tier-bound
  handling & checked arithmetic, non-cancelled schedule `evaluated` enforcement, `product_shape`
  checked on direct `reopen`/`reopen_live`, scheduled `Op::Set` (`TransactionType::set`)
  execution when evaluating to zero, and `OpenParams` duplicate property normalisation &
  schedule-name validation).
- Clean constructors and `Default` on configuration/input types: `OpenParams::new` with
  `with_property`, `with_date`, `with_schedule` and `with_rule`, `TransactionType::new`, and
  `Default` for `ScheduleType`.

Breaking:

- The 0.3 persistence format is a breaking change. Transaction-rules 0.2.0 account snapshots,
  compact account state, and pending day-ends are unsupported. Direct account snapshots require
  a product shape hash. Compact state records supplied schedules explicitly, and pending day-ends
  require a terms hash.
- `Error` is now a crate-owned `#[non_exhaustive]` enum (`Display`, `std::error::Error`,
  `From<safe_expr::Error>`, `Error::message`) replacing `pub use safe_expr::Error`, with variants
  `Formula(safe_expr::Error)`, `InvalidProduct(String)`, `InvalidParams(String)`,
  `InvalidRule(String)`, `AccountMismatch(String)`,
  `StalePending { day: Date, reason: PendingStaleReason }` (`DayMismatch`, `TermsChanged`,
  `ProductChanged`, `AccountChanged`, `ShapeMismatch`), `UntakenPostings`,
  `OutsideBackValueWindow { value_date: Date, earliest: Date }`, `UnsolvablePayment(String)` and
  `Arithmetic(String)`. `safe_expr` is re-exported for callers implementing custom `Namespace` /
  `ObjectNamespace` registrations.
- `Account` is split into `ForecastAccount` (`open`, `reopen`, `forecast`,
  `forecast_with_external`, `calculate_payment`, `calculate_payment_from`, `instalments`,
  `apply_calculated_instalment`, `schedule_dates`, `apply_changes`) and `LiveAccount` (`open_live`,
  `load_state`, `reopen_live`, `post`, `post_back_valued`, `advance`, `pending`, `roll`,
  `take_postings`, `save_state`, `apply_changes`, `open_day() -> Date`) over a shared `AccountCore`
  expression context (both dereference to `AccountCore`). `Environment<AccountCore>`,
  `Namespace<AccountCore>`, `RuntimeBuilder::variable`, `per_account::<T>`, `position`, `rules`,
  `resolved_on`, `evaluate`, `schedule` and `Expressions` work uniformly for both;
  `insert_extension` is available on both `LiveAccount` and `ForecastAccount`.
- Account methods check runtime ownership by product name and runtime id across `ForecastAccount`,
  `LiveAccount`, and shared queries (`position`, `schedule`, `evaluate`, `resolved_on`,
  `take_postings`), and `resolved_on` now returns `Result<Resolved, Error>`.
  `AccountTypeRuntime::take_postings` returns `Result<Vec<Transaction>, Error>` and
  `valuation_difference` returns `Result<BTreeMap<Date, Vec<TransactionDifference>>, Error>`.
  `PendingStaleReason::DayMismatch` carries `Date`. Several 0.2 error messages were reworded or
  moved to structured `Error` variants: stale pending reasons (`DayMismatch(day)`, `TermsChanged`,
  `ProductChanged`, `AccountChanged`, `ShapeMismatch`), `open_day < start_date` and
  unreopened/mismatched accounts (`AccountMismatch`), unsolvable payments (`UnsolvablePayment` naming
  date range / maturity / projected closing balance), `OutsideBackValueWindow`, `UntakenPostings`,
  and checked arithmetic (`Arithmetic`).
- `Account::apply_calculated_instalment(&mut self, amount)` moved to
  `AccountTypeRuntime::apply_calculated_instalment(&self, acc: &mut ForecastAccount, amount: Decimal) -> Result<(), Error>`,
  enforcing the same product and reopen ownership checks as every other forecast runtime method.
- `AccountTypeRuntime::apply_calculated_instalment` keeps caller-fixed slots untouched (unless
  reset via `unfix_instalment`).
- Account fields on `AccountCore` (`start_date`, `positions`, `properties`, `dated_properties`,
  `dates`, `dated_dates`, `schedules`, `transactions`) are now private behind read-only getters
  (`start_date()`, `positions()`, `properties()`, `dated_properties()`, `dates()`, `dated_dates()`,
  `schedules()`, `transactions()`). `dated_properties` and `dated_dates` share `Option<Arc<...>>`
  storage across clones; the JSON wire format is unchanged.
- `Pending`, `Applied`, `Resolved`, `TransactionDifference` and `Source` are now
  `#[non_exhaustive]` (alongside `Solved`, `PostOutcome` and the other public enums).
- `Schedule::{is_due, is_due_on, get_all_dates}` (and new `is_due_with`, `is_due_on_with`,
  `get_all_dates_with`) now return `Result<_, Error>` (`Error::InvalidParams` if an adjusted
  schedule has no calendar; `Error::Arithmetic` on unadjustable boundaries or fully closed months).
  Non-`NoAdjustment` variants of `BusinessDayAdjustment` are now supported natively across
  `RuntimeBuilder`, `open`/`open_live`/`load_state`/`reopen`/`reopen_live`, and schedule rules.
- `ScheduledTransaction` and `TriggeredTransaction` have a required `name`.
  `add_scheduled_transaction` and `add_trigger_transaction` take it first. Building a runtime
  refuses duplicate names within each of schedules, scheduled transactions, triggers and rate tables,
  and reserves the `accountRate` namespace root (disallowed in product expressions and application
  registrations).
- `OpenParams.dates` changes from `Vec<(String, Date)>` to `Vec<(String, DateValue)>` (`Date`
  converts via `Into`), and `OpenParams` gains `rules: Vec<AccountRule>` and
  `calendar_names: Vec<String>`. `ScheduleType` and `Schedule` gain `calendar_names: Vec<String>`.
- `AccountState` (`calendar_names`, `calendar_hash`, ...) and `Pending` gain new fields (`AccountState`
  struct literals need the new fields; `Pending` is now `#[non_exhaustive]`).

Measured with `cargo run --release --example bench_live` (Apple Silicon), medians of 9 alternating
runs against `transaction-rules = "=0.2.0"` on the Everyday Savings `LiveAccount` from
`tests/common/deposit.rs`:

| Operation | 0.2.0 | 0.3.0 | Target |
|---|---|---|---|
| load_state + post + take_postings + save_state | 1.022 µs | 0.770 µs (−24.7 %) | ≤ 20 µs |
| advance by one ordinary day | 0.541 µs | 0.633 µs (+17.0 %) | ≤ 10 µs |
| advance over a month-end | 1.156 µs | 1.286 µs (+11.2 %) | ≤ 20 µs |
| post_back_valued, 10 days back, 100 postings a day | 129.327 µs | 145.867 µs (+12.8 %) | ≤ 2000 µs |
| load_state, 0 rules | 0.423 µs | 0.375 µs (−48 ns, −11.3 %) | unchanged from 0.2 |
| load_state, 0 rules, 5 properties + 2 dates | 0.527 µs | 0.532 µs (+5 ns, +0.9 %) | within 50 ns of 0.2 |
| load_state, 3 rules (cache warm) | — | 6.056 µs | < 11 µs |
| load_state, 5 rules (cache warm) | — | 7.434 µs | < 15 µs |
| cache miss: 3-rule load, one new expression text, less warm load | — | 1.600 µs | 5–30 µs |
| pending, 0 rules | 0.847 µs | 0.511 µs (−39.7 %) | 0.2 comparison |
| pending, 3 rules | — | 0.525 µs | — |
| pending, 5 rules | — | 0.532 µs (−37.2 % vs 0.2 0-rule) | < 5 % over 0.2 |
| day-end (advance one day), 0 rules, 10,000 consecutive | 0.610 µs | 0.649 µs (+39.0 ns) | rate call < 5 ns over 0.2 |
| day-end (advance one day), 3 rules, 10,000 consecutive | — | 0.679 µs | — |
| day-end (advance one day), 5 rules (no suppression), 10,000 consecutive | — | 0.678 µs (+11.1 % vs 0.2, +4.5 % vs 0.3 0-rule) | < 5 % over 0.3 0-rule |
| `accountRate.<name>` over `accountType.<name>` (median of 9 × 10,000 day-ends) | — | +5.5 ns | < 50 ns |
| `terms_hash` (`LiveAccount`), 0 / 3 / 5 rules | — | 0.156 / 0.486 / 0.781 µs | < 1 µs (5 rules) |
| 100k accounts, 10 % with 3 rules: load + day-end + hash over 0-rule (derived) | — | 0.060 s | ≈ 0.2 s |

## 0.2.0 (2026-12-11)

Live accounts.

- `AccountTypeRuntime::open_live`, `advance`, `post`, `post_back_valued`, `take_postings`,
  `save_state`, `load_state`; `PostOutcome`, `AccountState`, `Account::open_day`.
- `AccountTypeRuntime::pending` and `roll`, and `Pending`: a day-end computed in advance and
  applied later without evaluating anything. `Pending` records the product version and shape;
  `roll` refuses figures computed under another.
- Transaction types can be `frozen` (back-valuation re-posts their stored postings) or `internal`
  (never returned, stored or adjusted), and carry `validations`; products carry `constraints`,
  `version`, `compatible_versions` and `max_back_value_days`; `Rule`.
- Postings carry `sequence`, `parent`, `adjustment` and `positions_after`.
- `Frequency::MonthEnd`; `Schedule::is_due_on` computes due dates without the horizon.
- `AccountType::shape_hash` and `position_name`.

Breaking:

- `Transaction` is no longer `Copy`. `AccountType` and `TransactionType` have new fields (struct
  literals need `..Default::default()`; both implement `Default`).
- Position overflow is an error (was a panic). An external transaction before the start date is an
  error in `forecast_with_external` (was ignored).
- Building a runtime rejects a type that is both frozen and internal, a frozen type that triggers
  or is triggered by a non-frozen type, and an internal type that triggers a non-internal one.

Measured with `cargo run --release --example bench_live` (Apple Silicon), the Everyday Savings
product from `tests/common/deposit.rs`:

| Operation | Measured | Target |
|---|---|---|
| load_state + post + take_postings + save_state | 0.88 µs | ≤ 20 µs |
| advance by one ordinary day | 0.51 µs | ≤ 10 µs |
| advance over a month-end | 1.06 µs | ≤ 20 µs |
| post_back_valued, 10 days back, 100 postings a day | 110.66 µs | ≤ 2000 µs |

## 0.1.0

First release.
