> **Reviewer:** independent agent (general-purpose), no shared context
> **Date:** 2026-12-24
> **Reviewed:** strategies, products, public API and documentation at 0d09ecd; told to ignore: earlier reviews, reports and the plan
> **Status:** findings addressed, 2026-12-24, see RESPONSE.md

# Adversarial review: transaction-rules 0.6.0, strategies, products, public API and documentation

**Date:** 2026-12-24
**Reviewed:** `src/strategies.rs`, `src/model.rs`, `src/rules.rs`, `src/runtime.rs` (building and checking), `src/lib.rs`, `tests/strategies.rs`, `tests/extension_names.rs`, `examples/products/savings`, `README.md`, `GUIDE.md`, `PRODUCTS.md`, `CHANGELOG.md`, `docs/design/strategies-and-extensions.md`, `Cargo.toml`, at snapshot 0d09ecd against b52fb8a
**Sources checked against:** the code of both snapshots; published transaction-rules 0.5.0; versions pinned in `Cargo.lock`; the [Cargo semver rules](https://doc.rust-lang.org/cargo/reference/semver.html); the [serde field attributes](https://serde.rs/field-attrs.html)
**Method:**
- Diff review including unchanged callers and error paths. Practice taken from search summaries of [adversarial-review](https://github.com/SathiaAI/adversarial-review/blob/main/SKILL.md) and [adversarial-code-review](https://github.com/contrueCT/adversarial-code-review); I did not open those pages.
- Invariant checking: each stated guarantee ("nothing can post it", "everything is found") was attacked with a concrete product. No external source, it was a candidate in the brief.
- Semver check: one program of call forms, compiled against 0.5.0 from crates.io and against 0.6.0, using the Cargo semver rules.
- Library claim verification: serde `flatten`, untagged enums and decimals, by running them.

In the reproductions, `def` is `examples/products/savings/account_type.json` and `growth` / `income` are the two products beside it, as `serde_json::Value`. `build(def, product)` is `resolve` followed by `AccountTypeRuntime::new`. All of them were run in `…/apps/review/str` (`tests/zz_adv.rs`, `tests/zz_adv2.rs`).

## Findings

### Critical

None found.

### Major

#### M1. `active_when` on a constraint, a validation or the instalment is silently ignored, so the item applies to every product
- **Claim broken:** "`check` finds the mistakes that do not depend on a product: unknown strategies, choices and fields" (GUIDE.md, Account types with strategies). Also "a misspelt `active_when` would otherwise make the item apply always" (`src/strategies.rs`, `Conditional::unknown`), the exact failure that field is meant to prevent.
- **Failure scenario:** the author wants a minimum balance only for products that pay interest out:
  ```rust
  def["constraints"] = json!([{"name":"min","expression":"account.balance >= 5000","reason":"min",
                               "active_when":{"interest":"paid"}}]);
  let rt = build(def, growth);              // accepted
  rt.post(&mut acc, &ExternalTransaction::new("deposit", dec!(100), start))
  // Ok(Rejected { reason: "min", rule: "min" }) in the growth saver, which capitalizes
  ```
- **Evidence:** output as shown. A validation inside a transaction type with `"active_when":{"nonsense":"x"}` is accepted too. An `instalment` with `"active_when":{"interest":"paid"}` is present in the resolved growth saver. Cause: `constraints: Vec<Rule>` and `instalment: Option<InstalmentType>` are not `Conditional`, and `Rule`, `InstalmentType` and `RateType` do not refuse unknown fields.
- **Fix:** refuse unknown fields in these places when reading an `AccountTypeDefinition`, for example with a wrapper that has the `unknown` map but no `active_when`. Do not add `deny_unknown_fields` to the shared types without a decision, because `AccountType` JSON of 0.5 may have extra fields. Alternatively make constraints and the instalment `Conditional`. Add a test for each place.

#### M2. A correct product is refused because of the validations of a type that it does not have
- **Claim broken:** "`resolve` … refuses what does not fit together" (CHANGELOG.md) and "What the product did not choose is not in it" (`src/strategies.rs`, module documentation).
- **Failure scenario:** a type and the formula that only its validation reads both belong to `paid`:
  ```rust
  def["named_formulas"] = json!([{"name":"payout_limit","expression":"account.balance / 2",
                                  "active_when":{"interest":"paid"}}]);
  // append to def["transaction_types"]:
  {"name":"payout","maximum_precision":false,"rules":[["Debit","balance"]],
   "validations":[{"name":"l","expression":"transaction.amount <= account.payout_limit","reason":"limit"}],
   "active_when":{"interest":"paid"}}
  ```
  `income` builds. `growth` gives: `'transaction.amount <= account.payout_limit' reads 'payout_limit', which is not active with its choices`.
- **Evidence:** the same happens if the validation reads a number of an `optional` extension (`account.nop.n`) that the product leaves out. `types_of` (`src/strategies.rs`) copies the validations of the inactive type, and `check_reads` and the runtime go through them by `AccountType::formula_uses` (`src/model.rs:633`). The only ways out are to make the formula unconditional, or to have the extension in every product.
- **Fix:** clear `validations` on a type that becomes inactive in `types_of`. For hand-written products, also skip inactive types in `formula_uses`. The validations can never run. Neither `shape_hash` nor the position-rule hashes cover them.

#### M3. An inactive frozen type stops a product from using an extension
- **Claim broken:** "The product does not have this type" (`TransactionType::inactive`), together with "A product with an extension cannot have frozen transaction types" (GUIDE.md, Limits).
- **Failure scenario:** the strategy `bills` has the choices `simple` (a frozen fee) and `invoices` (an extension):
  ```rust
  {"name":"fee","maximum_precision":false,"frozen":true,"rules":[["Debit","balance"]],
   "active_when":{"bills":"simple"}}
  "extensions": {"nop":{"version":1,"optional":true,
      "settings":[{"name":"x","value":1,"active_when":{"bills":"invoices"}}]}}
  ```
  `simple` builds. `invoices` gives: `extension 'nop' cannot work with frozen type 'fee'`, although it does not have `fee`.
- **Evidence:** `src/extension.rs:614` searches `p.transaction_types`. The copy without inactive types, `active`, is made for the other checks at line 602 but not used here. No product of such an account type can use the extension.
- **Fix:** search `active.transaction_types`. Before that, decide whether an upgrade that makes a frozen type inactive while old frozen postings can still be run again must stay refused.

#### M4. The advice to use an account rule for another choice fails on the catalog's own product family
- **Claim broken:** "If a customer agrees something else, use an account rule, not another product." (PRODUCTS.md, number 21) and "To change one account from a date on, use account rules: `Suppress` one scheduled transaction and `Add` the other." (GUIDE.md, Changing a choice). The design note says the same.
- **Failure scenario:** in number 21, `interest_capitalized` and `interest_paid` have `active_when` on the transaction type. I put the same two conditions on `def`, built `growth`, then suppressed `interest_capitalized` and added a scheduled `interest_paid`:
  ```text
  rule yes: the product does not have transaction type 'interest_paid': it is inactive
  ```
- **Evidence:** `check_postable` (`src/rules.rs:510`). The test `an_account_rule_changes_from_a_date_on` passes only because the sample files leave both transaction types unconditional.
- **Fix:** say in the guide, the catalog and the design note that this works only if the added transaction's type is active in the product. A type that accounts may switch to must have no `active_when`. In number 21, remove the condition from the two interest types or drop the advice.

### Minor

#### m1. A trigger on an inactive type is accepted and never runs
- **Claim broken:** "everything is found before an account is opened, except a formula that reads a position which nothing fills with these choices" (GUIDE.md)
- **Failure scenario:** `interest_paid` is only for `paid`, and an unconditional trigger withholds tax on `interest_paid`. The growth saver builds without a message, and no tax is ever posted on its capitalized interest.
- **Evidence:** `check_posts` (`src/model.rs:849`) looks at `generated`, not at `trigger`.
- **Fix:** refuse it in `resolve`, or name this second exception in the guide and the design note's "Not checked".

#### m2. A late entry after an upgrade issues a posting of an inactive type
- **Claim broken:** "Nothing can post it." (CHANGELOG.md; also the design note and the rustdoc)
- **Failure scenario:** version 2 has a triggered `charge` of 15. Version 3 lists 2 in `compatible_versions` and chooses `free`, so `charge` is inactive. A late deposit of 1 moves the balance from 878 to 894 and returns `charge -15, adjustment: true`.
- **Evidence:** `adjustments` in `src/live.rs` does not ask `postable`. An external `charge` of 7 in the history was replayed too. The amounts follow from the re-run, and the guide warns against this upgrade, so only the absolute claim is wrong.
- **Fix:** write "No new entry, schedule, trigger, instalment, rule or extension can post it. Corrections of postings made before an upgrade still can."

#### m3. The version of the account type does not protect accounts as described
- **Claim broken:** "A change of the account type reaches a product only when the product is given a new version." (GUIDE.md) and "these two say everything" (design note, What an account saves)
- **Failure scenario:** account type version 2 doubles the accrual formula. The product changes only `account_type_version` to 2 and keeps `version` 2. A state saved before loads, and one night accrues 7.30 instead of 3.65.
- **Evidence:** `tests/zz_adv2.rs`: `product version still 2, accrued 7.3000`. `check_choices` compares only the name and version of the account type, and the saved state does not have the latter.
- **Fix:** state it as a rule for the author ("raise the product's `version` whenever you change `account_type_version`"), not as something the crate ensures.

#### m4. Decimals written as JSON numbers lose digits without an error
- **Claim broken:** "Exact arithmetic: decimal throughout" (README.md). The guide's section on `values` does not say to use strings.
- **Failure scenario:** `"values": {"v": 1234567.1234567890123456789}` is read as `1234567.1234567892`, and `12345678901234567890123` as `12345678901234568000000`. The same numbers as strings are exact.
- **Fix:** say in the guide that `values` should be strings, or refuse numbers that are not integers.

#### m5. Duplicate keys in a product file: the last one wins
- **Failure scenario:** `"choices": {"i":"a","i":"b"}` gives `b`, and `"values": {"v":"5000","v":"0"}` gives `0`. The same goes for a strategy named twice inside one `active_when`. Duplicate struct fields, such as two `active_when`, are refused.
- **Claim broken:** none literally, but it is a contradiction in a file that the crate accepts without a message.
- **Fix:** refuse duplicates when reading these maps, or document it.

#### m6. A misspelt name in an account type's `extension_order` is dropped
- **Claim broken:** "As in `AccountType`, with all extensions." (`AccountTypeDefinition::extension_order`)
- **Failure scenario:** with one extension `nop`, both `"extension_order": ["nop","arears"]` and `["arears"]` are accepted. The same list written directly in an `AccountType` is refused.
- **Evidence:** `resolved` filters the list by the extensions present, and `check` does not compare it with `extensions`.
- **Fix:** in `check`, require each name to be an extension of the account type and to occur once.

#### m7. A setting whose value is JSON `null` cannot be expressed and does not read back equal
- **Claim broken:** "What it is. Without it the product must say." (`Setting::value`)
- **Failure scenario:** `{"name":"cap","value":null,"active_when":{…}}` is refused with "its choices need setting 'cap'", while `"config": {"cap": null}` works. `Setting { name, value: Some(Value::Null) }`, written and read again, is `None`, so it is not equal.
- **Fix:** read a present `null` as `Some(Null)` with a `deserialize_with`, or document it. The existing test uses `null` for "missing" and would have to change.

#### m8. The text search for reads refuses products that do not read the item
- **Claim broken:** "No formula reads a named formula or an extension that the product does not have." (`check_reads`)
- **Failure scenario:** (a) A position and an optional extension are both named `nop`, and a constraint is `account.nop >= 0`. The product with the extension builds. The one without is refused with "reads 'nop'", though it reads the position. (b) The constraint `'account.f' != ''` is refused because of the text inside the string.
- **Evidence:** `reads_of_account` (`src/named.rs`).
- **Fix:** for extensions look for `account.<name>.`, and skip string literals. Or let the compiler decide and only use the search to improve its message.

#### m9. Mistakes in `values` names are not found by `check` or `resolve`
- **Claim broken:** "`check` finds the mistakes that do not depend on a product" (GUIDE.md)
- **Failure scenario:** values named `balance` (a position), `annual_rate` (a property), `start_date`, `1x` or `interest-x` all pass `check` and `resolve`. They are refused only when a runtime is built, as "named formula '…'", a word that is not in the author's file.
- **Fix:** check names of `values` in `check`, and call them values in the message.

#### m10. Upgrade notes: some call forms and one struct are described wrongly
- **Claim broken:** "`&Vec<Transaction>`, slices and arrays convert; for another container pass a slice" and "`AccountState` and `Pending` … This matters where they are written out in full" (CHANGELOG.md)
- **Failure scenario:** these compile with 0.5.0 and not with 0.6.0 as the `history` argument: `&mut Vec<Transaction>`, `&mut [Transaction]`, `&&Vec<Transaction>` and `Default::default()`. The first three are vectors or slices, not other containers. `&Arc<Vec<_>>`, `&Box<[_]>` and `&Cow<[_]>` fail too, as the note implies. So does using `AccountTypeRuntime::reverse` as a function pointer with a slice argument.
- **Evidence:** `cargo check` of the same source in `…/apps/review/semver` (0.5.0, passes) and `semver6` (0.6.0). `Pending` is `#[non_exhaustive]` (`src/live.rs:991`), so no application can write it out in full.
- **Fix:** write "pass `&history[..]` for anything but `&Vec`, `&[_]` and `&[_; N]`", and take `Pending` out of that sentence.

#### m11. Catalog: wrong statement of versions, and a transaction type renamed by accident
- **Claim broken:** "The first twenty use features up to `0.3.0`" (PRODUCTS.md, line 3)
- **Evidence:** products 1, 2 and others call `with_day_of_month` (lines 87, 205, 403, 648 …). CHANGELOG.md lists it as new in 0.5.0, and it is not in the sources of 0.3.x or 0.4.0. Also, in product 3 this change renamed the type `early_withdrawal` to `withdrawals`, the name of the strategy in number 21. The prose still speaks of early withdrawal, and `tests/financial_products.rs:496` still uses `early_withdrawal`.
- **Fix:** write "up to `0.5.0`", and restore `early_withdrawal`.

#### m12. Rustdoc and source comments that are wrong
- `src/strategies.rs:5` says "See `docs/design/strategies.md`". That file does not exist; it is `strategies-and-extensions.md`.
- `src/model.rs:840`: "Require unique names within each kind of product item and check index limits." now stands on `can_be_read`, and `check_names` has no comment.
- **Fix:** correct the path, and move the comment back.

## Claims checked and found correct
- "Entering it is `Error::InvalidParams`, in a forecast too" (GUIDE.md): existing tests for `post`, `post_back_valued` and forecasts pass. In my forecast to a date before the inactive entry's date the entry is not looked at; past it, the call is refused.
- "a product in which something posts it is not built" (GUIDE.md): tests for schedules, triggers, instalments and extensions pass, and `RuntimeBuilder::build` calls `check_posts` for hand-written products.
- "`&Vec<Transaction>`, `&[Transaction]` and `&[]` work as before" (GUIDE.md): compiled, also `&vec![]`, `&Vec::new()`, a collected `Vec`, and `apply_changes::<LiveAccount>`.
- "What 0.5 saved loads" (GUIDE.md): `tests/saved_by_0_5_0.rs` passes for product, state, live account, postings and pending day-end.
- `values` as formula text: `-5`, 28 decimal places, the largest and smallest decimal and `1.10` give exactly their value, and `1 - account.v` with a negative value is right.
- An unknown field directly on a conditional item is refused, as are a duplicate field, a `null` or numeric `active_when`, and a missing name.
- A definition from the sample, with a value of `1.50`, reads back equal (except for m7).
- `tests/strategies.rs` (16), `tests/extension_names.rs` (3) and `tests/saved_formats.rs` (2) pass. 42 guide and catalog doc tests pass, 1 is ignored. `cargo doc` with `-D warnings` is clean.

**Not checked:** the full test suite, Rust 1.85, the links in the published README, the solver with an inactive type, and `forecast_with_external` on a projection of a live account with an inactive entry. I read only the parts of `src/extension.rs` and `src/live.rs` needed for the findings above.

## Open questions
- Should a product be told that a value it sets has no effect with its choices? `withdrawal_charge: 15` with `withdrawals: free` cannot be refused, because `values` cannot have `active_when`; a value that nothing reads is accepted. For settings of extensions the same mistake is refused.
- `AccountTypeDefinition::version` is 0 if left out, while `Product::account_type_version` is required. Is a definition without a version meant to be valid?
- `cargo package --list` includes `review-0.6.0/PLAN.md` and the older review folders. 0.5.0 shipped its review folders too. Is that intended?
