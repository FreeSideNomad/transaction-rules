# Plan: transaction-rules 0.6.0, strategies and extensions

24 December 2026. Branch `strategies-and-extensions`, from `main` (0.5.0, b52fb8a).

## Why

Trying to build real loans on 0.5 showed two gaps:

1. **Lists and allocations do not fit in positions and formulas** (invoices, instalments, which payment
   settled what). Products grew helper positions and many triggers. → **Extensions**: registered Rust
   code with its own typed state for each account.
2. **Products that differ in a few rules repeat the whole definition.** → **Strategies**: one account
   type states the choices, a small product file makes them.

## What must stay as it is

- Adjustments come from back-valuing alone. An extension's state is restored and its days are run again
  like balances; nothing else makes adjustments.
- A posting exists for the general ledger. State that follows from the rules gets none.
- A product without extensions and strategies gives the same postings, to the cent and to the sequence
  number, and a state saved by 0.5.0 loads.
- MSRV 1.85, no `unsafe`, documented public items, `pedantic` and `nursery` clean, line coverage at least 95 %, no
  missed mutants in the change.

## Steps

| # | Step | Done when |
|---|---|---|
| 1 | Bring the trial code over in two commits: extensions, then strategies | tests pass |
| 2 | Make it fit to publish (list below) | each has a test that failed before |
| 3 | A state and postings saved by the published 0.5.0 as a fixture | loads, and a late entry gives the same adjustments |
| 4 | Documentation: README, crate docs, GUIDE (two sections, errors, saving, upgrading), PRODUCTS (one new entry), design note, CHANGELOG, sample JSON files | doc tests run every example |
| 5 | Checks of `.github/workflows/ci.yml`, run here, with mutation tests of the diff | all pass; results in `CHECKS.md` |
| 6 | Speed and size against 0.5.0 (`bench_live`, `bench_mortgage`, `bench_schedule`) | no loss without extensions |
| 6b | The two applications that use the crate, `a private application` and `transaction-rules-demo`, against this branch, in copies of their repositories (asked for by the owner) | both build and pass their tests; what had to change in them is listed |
| 7 | Adversarial review by a reviewer without this context | saved as written; each finding checked, then fixed or answered |
| 8 | Report to the owner | the owner approves push, pull request, publish and tag, each by name |

## Step 2: what the trial code lacks

- **An inactive transaction type is marked by a validation with a special name.** Forecasts do not run
  validations, so a forecast posts a type that the product does not have. An extension can post one too.
  → a field, `TransactionType::inactive`, that every way in checks.
- **Names of extensions, their numbers and dates are not checked.** One that no formula can read, or a
  number and a date of one name, is accepted. → refused when the runtime is built.
- **`Conditional::when` takes one choice only**, though the JSON takes several. → `when_any`.
- **Every `ExternalTransaction` must now write `detail: None`.** → `ExternalTransaction::new` and `with_detail`.
- The design note is about one loan project. → a note about this crate only.

## Not in 0.6.0

- A strategy with a value date, or chosen by the account. The design note says how it could be done.
- Migration of an extension's saved state to a new version. The version is saved, and another is refused.
- Renaming `AccountType`, which every application uses.
