# Strategies and extensions: why they are as they are

Notes on the design of 0.6.0. How to use both is in the [guide](../../GUIDE.md).

## Two gaps

**Lists did not fit.** A loan with instalments, invoices or arrears needs to know which payment settled what.
Positions hold one number each and formulas read numbers. Such products grew helper positions, and many
triggers that kept them in step. An *extension* holds the list as a typed value and answers with postings.

**Products repeated each other.** Interest that is added to the balance and interest that is paid out are two
products, but one kind of account: same positions, same transactions, another scheduled transaction. A
*strategy* names that difference, and a product states its choice.

## Extensions

| Question | Decision | Why |
|---|---|---|
| Data or code? | Code, registered in Rust; its settings are data in the product | Allocation needs loops and lists. The expression language has neither on purpose |
| Who keeps the state? | The engine, in the account | It must go back in time together with the balances |
| How does a late entry correct it? | The engine takes the copy from before that day and runs the days again | Adjustments have one source, back-valuing. An extension has no code for corrections |
| How many copies? | One for each day before which the state changed, within `max_back_value_days` | Most days change nothing |
| How does it post? | It returns types and amounts; the engine posts them like triggered transactions | Rounding, position rules, triggers and constraints stay in one place |
| Does it hear its own postings? | No, and no extension hears what they trigger | No loops |
| Several extensions? | The product states the order; one can read those before it | The result must not depend on the order of a map |
| How does an entry say more than an amount? | `detail`, JSON beside the posting, covered by the digest of the history | A posting is for the general ledger, and the ledger does not need it |
| Reject an entry? | A constraint that reads a number of the extension | Rules of a product stay formulas |
| Frozen types? | Refused in a product with an extension | A frozen posting is not made again on a re-run, so its extension would not be asked |
| A new version of the state? | Refused when loading | The version is saved, so a way to convert can be added later without a change of the format |

**An extension can look ahead** (`number_on`, `due_dates`) because a plan of instalments depends on days to
come. It gets the terms in force on the day of the event, not those known now. Otherwise a re-run of an old day would
see a rate that was entered later for a later day, and give another result than the first run.

## Strategies

Account type (`AccountTypeDefinition`) + product (`Product`) → *resolve* → the full `AccountType` that the engine runs. It
is a layer before the runtime. The engine knows of it in one place: a transaction type can be `inactive`.

**All products of an account type have the same positions and transaction types, in the same order.** A posting
names its type by number, so number 7 means the same everywhere. A type that a product does not have therefore stays in
the list, marked `inactive`. Nothing can post it: not an outside entry, live or in a forecast; not a schedule, trigger or
instalment (refused when the runtime is built); not a rule of one account; not an extension. One case is left on purpose: if
an account moves to a version without the type, a late entry can still correct what the old version posted.

**Conditions stand on the items** (`active_when`), not in a menu that lists the items of each choice:

| | Menu | `active_when` |
|---|---|---|
| What does `paid` do? | in one place | search for `paid` |
| A new item, forgotten in the menu | always active, no error | cannot happen: there is no second place |
| Two strategies on one item | needs a rule of its own | both must hold |
| A formula by choice | its text moves into the menu | two items with one name |

The second line decided it. A mistake in a menu posts money without an error.

**No defaults.** Every product makes every choice. A strategy that is added later must be answered by each product.

**A setting replaces the whole setting of that name.** With deeper merging `{"months": 1}` and `{"days": 14}` would become both.

**`values`** are numbers that a product sets for the rules of its account type. They are named formulas that are only
a number. So one constraint serves a product with a limit of 0 and one with 10,000.

**Account rules are not strategies.** An `AccountRule` is for what one customer agreed, from a date on. Every
account stores its own rules, and they cannot change a formula or a transaction type.

**Not checked:** a formula that reads a position which nothing fills with these choices. It reads zero. And a trigger on
a type that the product does not have. It never runs.

## What an account saves

Nothing new for strategies: the name and version of its product, as before. The product names the version of its account
type, so these two say everything, if the author gives the product a new version whenever its `account_type_version`
changes. The crate cannot check that.

When a product changes a choice, it needs a new version. Existing accounts stay on the old one. With `compatible_versions` the
state loads, but the engine then runs *all* days by the new choice, also those before the change: a late entry would post
differences for days that were right. So this is no way to change a choice from a date on.

## Later: a choice with a date

Not built. The JSON above would stay as it is.

- **Fixed at opening:** the product lists what an account may choose; the account saves what differs; one
  runtime for each combination in use.
- **From a date on:** the choice is a dated value, like a dated property. If the date has passed, the engine runs
  the days again and posts the differences, as for a new rate. Each combination keeps its compiled plan, and the
  engine takes the plan of the day. Same positions and types in all plans is what makes this possible.
- To be decided then: schedules with a condition (the saved state has one list of them), and extensions that only one choice has.

Until then, two account rules (`Suppress` one scheduled transaction, `Add` another) change one account from a date on, if the product has both transaction types. The test
`an_account_rule_changes_from_a_date_on` does this.

## Later: extension states in binary

Not built. Notes of 2026-12-26.

**Now.** The states are part of [`AccountState`](../../src/state.rs) (`extensions` and `extension_snapshots`), so they are saved
with the account. In memory a state is the extension's own type. It is saved as JSON, also when the host saves the rest with
a binary format such as `postcard`: there each set of states is one string of JSON (`src/text.rs`).

**What there is to gain.** A list of items with a date and an amount, 12 or 360 of them, on Apple silicon. An account saves
such a state once for each change within `max_back_value_days`.

| | JSON | JSON without the detour | postcard, amount as text | postcard, amount as number and scale |
|---|---|---|---|---|
| Size, 12 / 360 items | 457 / 13,681 bytes | the same | 229 / 6,842 bytes | 181 / 5,402 bytes |
| Write, 12 items | 1.8 µs | 0.5 µs | 0.6 µs | 0.4 µs |
| Read, 12 items | 2.0 µs | 0.7 µs | 0.3 µs | 0.2 µs |

The detour: a state goes through a `serde_json::Value` on its way to and from text.

**The difficulty with `postcard`.** It does not say in the data what comes next, so it cannot read back types that ask. These
are written without an error and fail when they are read: a `Decimal` without `#[serde(with = "rust_decimal::serde::str")]`,
`serde_json::Value`, untagged, internally tagged and flattened types, and fields left out with `skip_serializing_if`. The
compiler accepts all of them, and nearly every extension has a `Decimal`.

**Options**

| | For the author of an extension | In the crate | Finds an unsupported type |
|---|---|---|---|
| A. Leave out the detour | no change | small; same format | not needed |
| B. A format that describes itself (CBOR, MessagePack) | probably no change; not tried | a dependency; sizes not measured | not needed |
| C. `postcard`, chosen by the extension | annotates each amount, must know the list above | a dependency, a mark for the format | in tests, for the data that they have |
| D. C, and the runtime checks the type when it is built | as C | as C, and code that walks the type | when a runtime is built, but not `skip_serializing_if` |
| E. C with our own `#[derive(ExtensionState)]` | one derive in place of two, no annotations | a second crate for the derive, published together | when it is compiled |

E would write a `Decimal` as number and scale, also in lists, maps and options, and refuse other types, and serde options that
`postcard` cannot read, with a message that says what to use. Types of other crates would need support here or a type around them.

For C, D and E:

- The saved state must say which format it has. States in JSON must still load, and an extension that does nothing stays on JSON.
- A state read from binary has bytes until the runtime gives it its type. Before that it cannot be written as JSON.
- A changed `State` needs a new `VERSION` in any case. JSON forgives a new field with a default; `postcard` does not.

**Order.** A first: it is the largest gain in time for the least change. If size becomes a problem with a real extension, try B,
then E. C alone is a trap. All can come without breaking extensions that exist, if JSON stays the default.
