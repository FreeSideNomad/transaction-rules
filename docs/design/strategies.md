# Account types with strategies

24 December 2026. The owner keeps the split into account type and product. Built on the branch `trial-strategies` of this crate (`src/strategies.rs`) and of
`transaction-rules-builders` (`account_type.json`, `tests/strategies`). It is a layer before the runtime:
nothing in the engine's calculation has changed.

The owner's idea: products that use the same positions and transactions are one account type. Interest that is
capitalized or paid is not two account types, but one with two choices of an interest *strategy*, and the
strategy says which scheduled transactions are active.

## Three levels

| | Says | Size |
|---|---|---|
| **Account type** | how it works: positions, transaction types, schedules, formulas, extensions, strategies | one large file |
| **Product** | its choice for each strategy, and its settings of the extensions | one small file each |
| **Account** | amount, rate, dates | as today |

The account type and the product are *resolved* into the full definition (today's `AccountType`), and the runtime
is built from that. In the trial the account type is called `AccountTypeDefinition`. If we keep it, today's
`AccountType` should get another name, such as `FullProduct`.

### Account type

```json
{
  "name": "deposit",
  "version": 1,
  "strategies": { "interest": ["capitalized", "paid"] },
  "positions": ["balance", "accrued"],
  "scheduled_transactions": [
    { "name": "interest_accrued", "...": "..." },
    { "name": "interest_capitalized", "...": "...", "active_when": { "interest": "capitalized" } },
    { "name": "interest_paid", "...": "...", "active_when": { "interest": "paid" } }
  ]
}
```

- `strategies` lists every strategy with its choices.
- `active_when` can stand on a scheduled transaction, a triggered transaction, a schedule, a named formula and a
  transaction type. An item without it always applies.
- It can name several strategies: all must hold. It can list several choices of one: `{"fees": ["a", "b"]}`.
- Two items of a kind can have one name if no product can have both. So a formula or a transaction type can have
  one form for each choice.
- An extension has the settings that most products share, in `config`. `"optional": true`: only products have it that
  name it, or whose choices make one of its `settings` apply.
- `settings` of an extension are those that depend on a choice:
  `"settings": [{ "name": "fee", "value": {...}, "active_when": { "fees": "income_over_time" } }]`.
  With one form the setting is there only with that choice, and a product can replace it. Without a `value` the product
  must give it. With several forms the choices alone decide, and a product cannot say otherwise. So a choice and its
  setting cannot disagree.
- `values` are numbers that a product can set, with the usual ones:
  `"values": { "over_applied_percent": "0" }`. Formulas read them as `account.over_applied_percent`.

### Product

```json
{
  "name": "income_saver",
  "version": 4,
  "account_type": "deposit",
  "account_type_version": 1,
  "choices": { "interest": "paid" },
  "extensions": { "arrears": { "grace_days": 5 } }
}
```

(The deposit has no extensions; the last line only shows the form.) `extensions` can also be left out,
and `"values": { "over_applied_percent": "50" }` can be added.

## Resolving

1. Check the account type, then the product against it.
2. Keep the items whose condition holds.
3. A setting of the product replaces the whole setting of that name in the account type. There is no deeper
   merging: `{"months": 1}` and `{"days": 14}` must not become both.
4. A value becomes a named formula that is only a number: the product's, or else the usual one.
5. Name, version and `compatible_versions` are those of the product.

**Positions and transaction types are the same for all products, in the same order.** So number 7 in a stored
posting means the same everywhere, and an account's saved lists fit when a choice changes. A transaction type that
is not active therefore stays in the list, but the engine refuses it when somebody enters it ("the product does not
have 'fee'"). This uses an ordinary validation. Without it a product with no fees would take a fee, move money, and
no rule would ever look at it.

All else that is not active is not in the compiled plan.

## What is checked, and when

| When | Refused |
|---|---|
| Reading the JSON | an unknown field of an account type or a product |
| Checking the account type | a condition with an unknown strategy, choice or field; a condition that no choice meets; a strategy that nothing depends on, or with fewer than two choices; two items of one name that a product could have together; forms of a transaction type that do not follow one another |
| Resolving a product | another account type or version; an unknown strategy or choice; a missing choice; an unknown extension or value; a setting that its choices need and nobody gives, that does not go with them, or that follows from them; choices for which a setting has no form; a formula that reads a named formula or an extension that is not active; a scheduled transaction, trigger or instalment that posts a transaction type that is not active |
| Building the runtime | all that is checked today, also the settings of each extension; an extension that needs a transaction type that is not active |
| Adding an account rule | a rule that posts a transaction type that is not active |

There are no default choices: every product says all of them. All this happens before an account is opened.

**Postings of a type that is not active.** The engine validates only what somebody enters, not its own postings. So
these would go through in the middle of an account's life, and the checks above are needed. What an extension posts is
known only to its code, which `resolve` does not have. Each extension checks its types in `Extension::check`, when the
runtime is built. That check now sees the active types only. An extension that posts a type and does not check it is not
found; the same was true before for a type that does not exist.

An item with conditions on two strategies is not an error (both must hold), and a choice that no item names is not
one either (`"none"` is such a choice).

**Not checked:** a formula that reads a position which nothing fills with these choices. It reads zero.

## What an account saves

Nothing new. A saved account has the name and version of its product already. The product names the version of its
account type, so these two say everything. A change of the account type reaches a product only when somebody gives
the product a new version.

**When a product changes a choice**, it needs a new version. Then:

- Existing accounts stay on the old version. The host keeps the old product file and builds a runtime from each
  version that is in use. This is the safe way.
- Or the new version lists the old one in `compatible_versions`. The saved state fits. But the engine then runs *all*
  days by the new choice. A late entry on a day before the change posts differences for days that were right. So this
  is no way to change a choice from a date on; see below.
- A schedule with `active_when` breaks this: saved accounts have a list of schedules. The engine refuses the state if
  the number of schedules differs, but not if it only has others.

## Menu or condition on the item

The other way is a menu that lists names:

```json
"strategies": {
  "interest": {
    "capitalized": { "scheduled_transactions": ["interest_capitalized"] },
    "paid": { "scheduled_transactions": ["interest_paid"], "named_formulas": { "base": "..." } }
  }
}
```

| | Menu | `active_when` |
|---|---|---|
| What does `paid` do? | in one place | read the items, or search for `paid` |
| Is this item always active? | read the whole menu | it says so itself |
| New item, forgotten in the menu | always active, no error | cannot happen: no second place |
| Renamed item | two places | one place |
| Two strategies on one item | refused, or a rule for it is needed | both must hold |
| Formula or posting rules by choice | their text moves into the menu, one form for each kind | the same rule as for all else |
| Code | a list for each kind | one wrapper for all kinds |
| A choice from a date on | the list must be turned round first: from choices to items | the condition of an item gives its active days directly |

**Chosen: `active_when`.** The main reason is the third line: a mistake in a menu posts money without an error. The
price is the first line. A tool can print the menu from the conditions.

## Account rules are not strategies

`AccountRule` can already add, replace or suppress a scheduled transaction, a trigger, a schedule or a rate table of
one account, from a date on. It should not make a product's choices:

- every account would store them (the two rules that turn "capitalized" into "paid" are 448 bytes of JSON), and an
  account with rules of its own gets a compiled plan of its own;
- a rule cannot change a formula, a transaction type or an extension;
- the text of the other transaction must be written into the account.

They stay for what one customer agreed, such as a waived fee or a standing order.

## Later: a choice of the account

The owner wants a value date for a strategy, but later. Nothing here is built. The JSON above stays as it is.

### At opening, fixed from then on

Fineract does this: a product says which of its settings a loan may set for itself, and the loan has a copy.

- **Product:** `"account_may_choose": ["interest"]`. Its own choice is then the default.
- **Account:** `OpenParams` takes choices. The saved state lists those that differ from the product. The
  engine must check them when it loads the account, because name and version no longer say everything.
- **Runtime:** one for each combination *in use*, built when first needed and shared by its accounts. For the
  instalment loan one is about 33 KB. The six strategies have at most 216 combinations, but only those in use count.
- **Cost for an account:** the few bytes of its own choices. No cost for a day.
- Extension settings are not included. If an account could set those, there would be no limit to the combinations.

### From a date on, with back-valuing

- **Account:** the choice is a dated value, like a dated property: `{"interest": {"2027-02-01": "paid"}}`.
- **Change:** a new `AccountChange`, `Choice {strategy, from, value}`. If `from` is in the past, the engine goes back
  to that day, runs the days again and posts the differences, as for a new rate. No new rule for adjustments.
- **The compiled plan has dropped the other choice's items. So how can an account switch?** By changing plans, not by
  changing a plan. The compiled plans stay as they are, one for each combination in use. The account has a list of
  periods, each with its combination, and the engine takes the plan of the day. An account that never changes has one
  period and pays nothing but a comparison.
- Positions and transaction types are the same in all plans, so balances and stored postings fit. That rule
  is in the trial for this reason.
- **What must be decided then:** the schedules. The saved state has one list, and each plan can have others. Either
  no schedule has a condition, or the state has all of them. The simple way is to allow no conditions on schedules:
  one that is not used costs one saved schedule.
- **What must be done by hand:** a balance that only the old choice cleared. If interest changes from "over time" to
  "at once", what is still deferred must be posted out. That is a transaction of the account type, not of the engine.
- **An extension** that only one choice has needs a state at the switch. Refuse it at first: a dated choice may not
  change which extensions are there.
- **Work:** the engine reads the plan in the day loop, the solver, the forecast and `resolved_on`. All need the plan of the day.
  Formulas are the larger part: named formulas belong to the runtime, not to the plan. This is not a small change.
- **Cost for an account:** about 30 bytes for each change. For a day: one comparison.

The other way is one plan with the items of all choices, each with its days. The engine has such days
for entries already (`Activity`, used by account rules). Then every account pays a test for every item on every day,
also the many that never change. So: one plan for each combination.

**Possible today, without any of this:** account rules do it for scheduled transactions and triggers. The test
`an_account_rule_changes_from_a_date_on` enters on 10 March that interest is paid out from 1 February: the days run
again, February's 102.52 is taken back from the balance and posted as paid. It costs the 448 bytes above.
The type `interest_paid` must have no condition for that: a rule cannot post a type that the product does not have.

## The loan with instalments

`account_type.json` in the builders is one account type for all loans with the extension `instalments`. Every option of
the trial loan is a strategy or a setting:

| Strategy | Choices | Changes |
|---|---|---|
| `fees` | `none`, `income_at_once`, `income_over_time` | whether a fee can be entered; whether it also credits `deferred_income` |
| `penalties` | the same | the same |
| `buy_down_fee` | `none`, `income_over_time` | whether it can be entered |
| `instalment_fee` | `none`, `flat` | a fee on every instalment; the amount is a value |
| `payout_fee` | `none`, `first_payout`, `every_payout` | a scheduled transaction or a trigger; amount and shares are values |
| `interest` | `follows_balance`, `follows_plan` | what interest is charged on, and which transactions post it |

All else is a setting of an extension: due dates, day count, order of payment, extra money, rounding, remainder, days
of grace, levels.

### Is it the same loan?

This was compared while Rust code still made the full product too.

| Test | Compared | Result |
|---|---|---|
| All 4,247 cases of the target (`tests/parity`), each loan built from a resolved product | one line for each case: matches, first difference, or what it needs | all lines as before; 657 matched then, 786 now |
| 300 random loans with several payouts, fees, down payments, late entries, reversals, saving and loading | after each event: every posting with number, dates, amount and balances; all balances; the states of the extensions; the table | the same |
| 130 product files | the transaction types and the settings of the extensions, against the builder's product | the same |

**The order of the transaction types matters.** When a late entry changes a day, the engine posts the differences in that
order. With another order the amounts are the same but the numbers of the postings are not. So the account type has the
order of the builder.

### Fineract's products

`products.txt` has 215. 130 have a file, with 52 different sets of choices, values and settings; the largest group is 32
products with one set. They differ in: interest (84 follow the balance, 46 the plan), day count, down payment (33), whole
instalments (20), interest to the period's end (3), a buy-down fee (6), a fee on every instalment (1), and what each kind
of payment does.

A file says what the loan here can do. Products that share a set still differ at Fineract: accounting, charge-off,
chargeback, how payouts are planned, what may be paid out over the amount applied for. The file cannot say these yet.

**85 have no file:**

| Products | Need |
|---|---|
| 34 | the older ("cumulative") loan type |
| 24 | an order of payment that depends on the due date |
| 8 | flat interest |
| 6 | a rule for due dates at the month's end |
| 5 | a fee that is a share of every instalment |
| 2 | no interest on what is overdue |
| 2 | payments spread "vertically" |
| 2 | nothing: they have a fee on the payout, whose amount `products.txt` does not give |
| 1 | instalments rounded to tens |
| 1 | a fixed length |

Each product is counted once, at the first thing that is missing. A case can still run on such a product if it does not use
what is missing, such as flat interest at a rate of zero.

### Where a new setting is written

| New | Written in | If it is forgotten |
|---|---|---|
| A setting of an extension, the same for every choice | its `Config`. `account_type.json` can have the usual value, to keep it out of the product files | the extension refuses the product, if the setting has no default |
| A setting that follows from a choice | the same, and its forms in `account_type.json` | resolving is refused |
| A choice | `strategies` in `account_type.json` | a product without it is refused |
| A transaction type, position, formula or schedule | `account_type.json` | the extension refuses the product |

Nothing is written twice. The tests write a `Product` for a declaration that they share with the loan made of rules; that is
`tests/kept`, and a new setting that they use needs a line there.

**No product in the list needs a second account type.** Outside the list one kind does: working-capital loans.
They have no instalments and no due dates, but a minimum payment for each period. That is another extension and
another set of transactions. Whether the older ("cumulative") loan type fits was not looked at.

### Sizes

All printed in the same way, by `serde_json`, one value on a line:

| | Bytes | Lines |
|---|---|---|
| Account type | 25,404 | 1,194 |
| Account type, as written by hand, one item on a line | 14,062 | 171 |
| A product, the first file | 1,726 | 79 |
| Today's full product | 14,504 | 701 |
| Resolved product | 17,729 | 865 |

130 products today: about 1.9 MB. With one account type: 265 KB.

### What unused positions cost

A loan of 60 instalments, paid for 24 months. "Memory" is what the open account holds.

| Window | Positions | Memory | Saved, JSON | Saved, binary |
|---|---|---|---|---|
| 10 days | 5 (today, no charges) | 3,912 | 2,776 | 2,093 |
| 10 days | 9 (today, with charges) | 4,680 | 2,967 | 2,285 |
| 10 days | 11 (one type) | 5,080 | 3,068 | 2,385 |
| 366 days | 5 | 63,624 | 51,109 | 40,884 |
| 366 days | 9 | 87,176 | 56,996 | 46,772 |
| 366 days | 11 | 98,968 | 59,938 | 49,714 |

A position that is never used costs 16 bytes of memory for each day of the window: about 200 bytes at 10 days, 5.9 KB at
366. Saved it is about 50 bytes and 1.5 KB (4 bytes a day). For Fineract's products, which all have charges, that is two
positions, `deferred_income` and `recognised`: 9 % at 10 days, 14 % at 366. A loan without charges would pay for six: 30 %
and 56 %. No difference in the time of a day could be measured. The runtime is 33 KB and not 25 KB, once for each product.

If this hurts, the engine could keep only the positions that changed in its copies for each day. This would help all
products and has nothing to do with strategies.

## What a product can set, and what it cannot

| | Does a Fineract product need its own? | Decision |
|---|---|---|
| **Amounts in a rule** | Yes. C3767: `LP1` pays out up to 50 % more than was applied for. C3769: `LP2_ADV_CUSTOM_PMT_ALLOC_PROGRESSIVE_LOAN_SCHEDULE_HORIZONTAL` 10,000 more. Most products: nothing more | `values`, built |
| **`constraints` with a condition** | No. With `values` one rule can serve all three | left out |
| **`rates`, tables by date** | No. Every loan product there has `isLinkedToFloatingInterestRates(false)`, and the savings product has one rate, which a value or a property can hold | left out |
| **`max_back_value_days`** | No product sets such a limit. The window is a choice of the host, the same for all products | left out |

The rule for the payout is a constraint: what was paid out in all, less income given back, is not more than `approved`, a
property of the account. A repayment changes neither, so it is never refused by it. One rule serves payouts and
capitalised income, also with an earlier value date. Capitalised income has a validation too, because Fineract does not
let new income use what was given back, though a payout may. The payout that opens the loan is no entry, so
`InstalmentLoanRuntime::approve` checks all constraints when the host sets the amount after opening. If a product allows
more than was applied for, the host approves that higher amount.

If a bank needs rate tables for each product, `rates` can come later in the product, replacing those of the account type by name.

## One definition of the loan

The owner decided: an account type file and product files are the only way to define a loan.

1. **Done: `account_type.json` is the only definition of the loan with instalments.** `instalments_product`,
   `instalments_deferring_product`, `instalments_choices` and `build_instalments*` are gone.
2. **Done: `InstalmentLoanRuntime::new` takes a resolved product and nothing else.** Kinds of payment, charges and `every` it
   reads from the settings of the extension. What the Rust code refused, the extension refuses, or no form of a setting has the
   choices.
3. **Done: the tests make a `Product`**, from a line of `products.txt` or from their own declaration. What only tests need, such as the
   sale of a loan, they add to the account type.
4. **To do: `LevelLoan` and the loan made of rules go**, with their tests. First the extension must do what only they do: a new
   rate, a moved due date, more instalments, flat interest, fees that are a share of the instalment, no interest on what is
   overdue, due dates counted from another day.

Only two settings for the same kind of payment are not refused any more: a file cannot have them.

## What does not fit

1. **The loan has few strategies.** The extension `instalments` has taken over nearly all choices as settings. In the 130
   files most strategies say the same. The gain here comes from *type and product in two files*, not from strategies.
   Strategies matter where rules of the product do the work: deposits, or the builder's loan without extensions.
2. **Kinds of payment.** The account type has the transaction types of all kinds; the product sets some. The engine
   takes a kind that the product does not set, and it pays nothing. The loan's `pay_as` refuses it. (Test
   `a_kind_of_payment_that_is_not_set_pays_nothing`.)
3. **No fees is still said twice.** `charges` follows from the choices, but the order of payment of each kind must name the
   same parts. If they disagree, the product is refused when it is built.
4. **Repeats in a product file.** Six kinds of payment with one order each are 54 of about 80 lines. `extra_money` alone
   for a kind, with one order for all, would halve it. That is a change of the extension's settings.
5. **Rate tables and the back-value window** stand in the account type only: see "What a product can set, and what it cannot".
6. **`every`, the time between due dates, is a setting of the product.** In Fineract each loan has its own. 135 of the
   1,348 loans had other due dates than a month apart. With products as files this shows: a bank would need a product file for each
   frequency. It belongs to the account.
