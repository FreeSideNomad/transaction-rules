> **Reviewer:** independent agent (general-purpose), no shared context
> **Date:** 2026-12-24
> **Reviewed:** extensions and the engine at 9030d9b; told to ignore: earlier reviews, reports and the plan
> **Status:** findings addressed, 2026-12-24, see RESPONSE.md

# Adversarial review: transaction-rules 0.6.0, extensions and the engine

**Date:** 2026-12-24
**Reviewed:** …/wt/tr-060-review, snapshot 9030d9b, `git diff main 9030d9b`: src/{extension,live,forecast,account,issued,state,text,solver,plan,runtime,namespaces,named}.rs, their tests, GUIDE.md "Extensions" and "Live accounts", and the extension half of docs/design/strategies-and-extensions.md
**Sources checked against:** the code of 9030d9b and of `main`; published transaction-rules 0.5.0 (compiled and run beside 0.6.0); serde_json 1.0.157, postcard 1.1.3, safe-expr 0.3.0 and business-calendar 0.3.0 (compiled and run, their source not reviewed); the [serde_json feature list](https://lib.rs/crates/serde_json/features)
**Method:**
- Fault injection with a state comparison. An extension fails at its n-th event, and the whole account is compared as JSON before and after ([combining fault injection with property-based testing](https://www.researchgate.net/publication/261961117_Combining_Fault-Injection_with_Property-Based_Testing)).
- Failure modes per mechanism: load, roll, rollback, digest, state copies ([fault injection for FMEA](https://www.researchgate.net/publication/49516688_Experience_with_fault_injection_experiments_for_FMEA)). I read only the search summaries of these two papers.
- Differential testing: 0.5.0 against 0.6.0, live against forecast and projection, in-memory state against JSON state.
- Library claim check: serde_json floats, and its features when another crate turns them on.
- Diff reading against the stated guarantees.

All reproductions are in `…/apps/review/ext` (`tests/zz_adv.rs`, `tests/zz_adv2.rs`, `cmp/`). The checkout under review was not changed.

**Shared set-up for the snippets**

`Ext` has `NAME = "ext"`, `VERSION = 1` and config `{fee, fail_on?}`.
- Its state is `{limit, heard: Vec<String>, f: f64}`. `open` reads property `limit`.
- At `EndOfDay` it posts `fee`. It records each `detail` that it hears.
- It returns an error on the day `fail_on`.

`product(version, config)` has these parts:
- positions `balance` and `fees`, property `limit`, types `deposit` (credits `balance`) and `fee` (credits `fees`)
- `max_back_value_days = 5` and `compatible_versions = 1..version`

`dep(amount, day)` is a deposit. `d(m, d)` is a day in 2027.

## Findings

### Critical

None found.

### Major

#### M1. A failed `advance` erases the record of issued postings: the right history is then refused and an empty one is accepted
- **Claim broken:** "An error from it fails the call and changes nothing." (GUIDE.md, Extensions); "Any error: the call to the runtime fails and changes nothing." (src/extension.rs, `on_event`)
- **Failure scenario:** The window is 5 days and the business date is 10 January, with a deposit of 1000. `advance` to 25 January fails on the 20th. `advance_days` calls `trim_snapshots` each day, and that drains `acc.issued`. `Rollback` puts back the snapshots but not `issued`. After the error:
  - the correct history is refused for every day still in the window, so late entries and reversals there stop working;
  - an empty history is accepted, and the deposit of 1000 disappears from the balance without an error.
- **Evidence:** src/live.rs:395 (`acc.issued.drain`), called from `advance_days`; `Rollback::restore` at src/live.rs:120 has no `issued`.
  ```rust
  let r = rt(product(1, json!({"fee": "1", "fail_on": "2027-01-20"})));
  let mut acc = r.open_live(params()).unwrap();
  r.advance(&mut acc, d(1, 10)).unwrap();
  r.post(&mut acc, &dep(dec!(1000), d(1, 10))).unwrap();
  let stored = r.take_postings(&mut acc).unwrap();
  let before = r.save_state(&acc).unwrap();
  r.advance(&mut acc, d(1, 25)).unwrap_err();
  assert_eq!(before, r.save_state(&acc).unwrap());   // fails: issued has 6 days before, 0 after
  ```
  - Right history: `Err("... 0 postings were issued and it has 1 (1 too many)")`
  - `post_back_valued(&mut acc, &dep(dec!(1), d(1, 9)), &[])`: `Ok(Posted)`, and `balance` is then 1 instead of 1001.
  - Injecting an error at 28 different events of a 60-day `advance` changed `issued` all 28 times.
  - The fault is older than this change. 0.5.0 does the same with a division by zero in a formula (5 issued days before, 0 after). Extensions add a new source of such errors and repeat the promise.
- **Fix:** Keep `issued` in `Rollback` when `with_snapshots` is set. Or do not trim `issued` inside `advance_days`; `advance` trims again after success. Add a test that compares `save_state` before and after an `advance` that fails beyond the window.

#### M2. A state that has not gone through JSON skips the version check and keeps the old product's configuration; an added extension panics
- **Claim broken:** "A saved state has the extension's `VERSION`, and only that version loads" (GUIDE.md, Extensions, Limits); "Others are refused." (src/extension.rs, `VERSION`)
- **Failure scenario:** `AccountState` is a plain value, so `new_rt.load_state(old_rt.save_state(&acc)?)` is a natural in-process upgrade. `ExtensionSet::load` returns early for `Repr::Open`, and `Held` carries its own `Arc<Config>`. The new runtime then runs the old code with the old configuration. `reopen_live` behaves the same with a `LiveAccount` that was not deserialised.
- **Evidence:** src/extension.rs:682 (`Some(open) => ... return Ok(())`), src/extension.rs:747 (`states[i]`).
  ```rust
  let old = rt(product(1, json!({"fee": "1"})));
  let new = rt(product(2, json!({"fee": "2"})));
  let state = old.save_state(&old.open_live(params()).unwrap()).unwrap();
  let json: AccountState = serde_json::from_str(&serde_json::to_string(&state).unwrap()).unwrap();
  assert_eq!(state, json);                       // they are "equal"
  let fees = |s| { let mut a = new.load_state(s).unwrap();
      new.advance(&mut a, d(1, 2)).unwrap(); new.position(&a, "fees").unwrap() };
  assert_eq!(fees(state), fees(json));           // fails: 1 and 2
  ```
  - `reopen_live` also gives 1.
  - The new product uses another type, `Ext2`, with the same name and `VERSION = 2`. The JSON state is refused ("has version 1, not 2"). The in-memory state loads, and the old version 1 code posts its fee.
  - The new product adds a second extension: `load_state` succeeds, then `advance` panics with `index out of bounds: the len is 1 but the index is 1` at src/extension.rs:747.
- **Fix:** In `load`, do not trust `Repr::Open`. Convert it with `stored()` and load it like JSON, or check slot count, name and version and bind the new configuration. At least `load_state`, `reopen_live` and `reopen` need this. `roll` uses the same function.

#### M3. `roll` accepts a pending day-end of another extension state and overwrites the state
- **Claim broken:** "`AccountChanged` — positions, sequence, or untaken postings observed by custom namespaces ... changed after `pending` was computed." and "The built-in checks cover recorded engine state." (GUIDE.md, Live accounts)
- **Failure scenario:** A payment for invoice A is posted, and `pending` is computed and stored. The payment is then rolled back in the application's database and entered again for invoice B with the same amount. Sequence, positions and terms are the same, so `roll` accepts the old `Pending`. The account now says that A was paid, while its stored posting has the detail B. The next re-run would then book the differences.
- **Evidence:** the checks around src/live.rs:1080 compare `base_positions` and `base_sequence`. `Pending` has no base for the extension states.
  ```rust
  let r = rt(product(1, json!({"fee": "0"})));
  let mut acc = r.open_live(params()).unwrap();
  let mut a = acc.clone();
  r.post(&mut a, &dep(dec!(5), d(1, 1)).with_detail("invoice A")).unwrap();
  let pending = r.pending(&a).unwrap();
  r.post(&mut acc, &dep(dec!(5), d(1, 1)).with_detail("invoice B")).unwrap();
  r.roll(&mut acc, &pending).unwrap();           // Ok; should be StalePending
  // heard: before ["deposit:\"invoice B\""], after ["deposit:\"invoice A\""]; take_details gives "invoice B"
  ```
  I did not run the later re-run that would book the differences.
- **Fix:** Store the base states, or a digest of them, in `Pending` and return `AccountChanged` if they differ. Do it before publishing, while the format is new.

#### M4. A float in `detail` or in a state does not survive JSON; the history is then refused for good
- **Claim broken:** "store it with the postings and pass it with them in a `PostingHistory`" (GUIDE.md, Extensions); `detail` is documented as any JSON
- **Failure scenario:** serde_json without its feature `float_roundtrip` can read a float back one unit off in the last place. The digest is over `detail.to_string()` of the value before storage. A host that stores `Details` as JSON text exactly as told cannot make a late entry, a reversal or a back-dated change for that day any more. The same happens to an `f64` in an extension's state, and `check_run_again` then fails.
- **Evidence:** src/issued.rs:97; Cargo.toml has `serde_json = "1"` without features. Of 10,000 values tried, 1,058 changed.
  ```rust
  r.post(&mut acc, &dep(dec!(5), d(1, 1)).with_detail(1.1714285714285715_f64)).unwrap();
  r.advance(&mut acc, d(1, 3)).unwrap();
  let h = r.take_postings(&mut acc).unwrap();
  let det = r.take_details(&mut acc).unwrap();
  let det: Details = serde_json::from_str(&serde_json::to_string(&det).unwrap()).unwrap(); // ...717
  r.post_back_valued(&mut acc, &dep(dec!(1), d(1, 1)),
      PostingHistory { postings: &h, details: &det }).unwrap();   // Err: "at least one changed"
  ```
  After `save_state` → JSON → `load_state`, `check_run_again` with the exact original details gives "running again gives another extension state".
- **Fix:** Turn on `float_roundtrip` for the serde_json dependency. State in the guide that a store which changes numbers breaks the digest, as it already says for the state's 64-bit numbers. Alternatively refuse floats in `detail`.

#### M5. The digest of a `detail` depends on key order when any crate in the build turns on `serde_json/preserve_order`
- **Claim broken:** "A history with another detail, or without it, is refused." (GUIDE.md, Extensions). Here an equal detail is refused.
- **Failure scenario:** Cargo joins features, so the application or any dependency can turn on `preserve_order`. `detail.to_string()` then follows insertion order. A store that reorders keys, as PostgreSQL `jsonb` does, returns a detail that is `==` to the original and is refused. By the same mechanism, adding a crate with that feature later should change the digests that saved accounts are checked against; I did not run that second case.
- **Evidence:** src/issued.rs:97. Same test, two builds:
  ```rust
  let entered: Value = serde_json::from_str(r#"{"invoice": 7, "amount": 5}"#).unwrap();
  r.post(&mut acc, &dep(dec!(5), d(1, 1)).with_detail(entered)).unwrap();
  r.advance(&mut acc, d(1, 2)).unwrap();
  let h = r.take_postings(&mut acc).unwrap();
  let kept = r.take_details(&mut acc).unwrap();
  let stored = Details([(0, serde_json::from_str(r#"{"amount": 5, "invoice": 7}"#).unwrap())].into());
  assert_eq!(kept, stored);                      // holds in both builds
  r.post_back_valued(&mut acc, &dep(dec!(1), d(1, 1)), PostingHistory { postings: &h, details: &stored })
  ```
  - Default build: `Ok(Posted)`
  - With `--features serde_json/preserve_order,serde_json/arbitrary_precision`: `Err("... at least one changed ...")`
- **Fix:** Hash the value by walking it, with object keys sorted. The digest is saved with the account, so this is cheap only before 0.6.0 is published.

### Minor

#### m1. A state whose `PartialEq` leaves out a field is silently reset each day on a live account, but not in a forecast
- **Claim broken:** "The result is the same as a forecast to `to` with the same external transactions" (GUIDE.md, `advance`)
- **Failure scenario:** `start_day` replaces the state by the last copy if the two are `==`. The trait asks for `PartialEq` and does not say that it must cover every field.
- **Evidence:** src/live.rs:369. The state is `L { n, days }`, `PartialEq` compares only `n`, and `days += 1` at each `EndOfDay`. After 8 day-ends the live account has `days: 0` and the forecast has `days: 8`.
- **Fix:** Document on `type State` that values which compare equal are interchangeable and that the engine keeps the older one.

#### m2. `check_run_again` does not "compare every posting"
- **Claim broken:** "runs an account's days again and compares every posting, balance and state" (GUIDE.md, Extensions)
- **Failure scenario:** It compares totals for each day and type. An extension that splits 10 into two postings differently on each run passes.
- **Evidence:** the postings of the first run were 10, 1, 9, 2, 8 (the zero was not posted). The split comes from a global counter, so the re-run splits differently, and the result is `Ok(())`.
- **Fix:** Compare the re-run's log posting by posting, or say "totals for each day and type".

#### m3. A state that JSON cannot hold is found only when the saved account is serialised
- **Claim broken:** "Test that an account's days give the same again" as the test for an extension (src/runtime.rs, `check_run_again`), and the bounds on `type State`, which such a state satisfies
- **Failure scenario:** `type State = BTreeMap<(u32, u32), u32>` builds, runs, passes `check_run_again`, and `save_state` returns `Ok`. `serde_json::to_string` of the result then fails with "key must be a string".
- **Evidence:** test `h_split_and_unsavable_state`.
- **Fix:** Let `check_run_again` also take each state through JSON and compare. That would find M4's floats as well. State the JSON requirement on `type State`.

#### m4. A term changed on the opening day never reaches the state made by `open`, until some later re-run
- **Claim broken:** "a new rate counts from its own day, however late or early it is entered" (GUIDE.md, Extensions)
- **Failure scenario:** The extension copies property `limit` in `open`. The property is changed from 1 January on 1 January, the opening day: the state keeps 10. The same change entered on 3 January gives 99. In the first case `check_run_again` from 1 January fails for a correct extension, and a late entry for that day would switch the state.
- **Evidence:** test `f_change_on_opening_day`. `rerun` calls `extension::open` again, but `apply_changes_live` runs nothing if `from >= open`. The guide documents this for postings ("What today's start of day or earlier postings already posted is not revisited"), not for extension states.
- **Fix:** Document it in "Extensions" and on `check_run_again`, with the advice not to copy terms into the state.

#### m5. `Some(null)` as a detail becomes `None` in storage
- **Claim broken:** "`AccountState`, `Transaction`, `ExternalTransaction`, `Details` and `Pending` can be stored in binary formats" (CHANGELOG.md)
- **Failure scenario:** `ExternalTransaction::with_detail(Value::Null)` comes back with `detail: None` from both JSON and postcard. An extension hears `Some(null)` from the original and `None` from the stored one.
- **Evidence:** test `g_null_detail_and_postcard` prints `Some(Null) None None`.
- **Fix:** Let `with_detail` treat null as no detail, or document it.

#### m6. `ExtensionEvent::Transaction` cannot get another field without a breaking release
- **Claim broken:** the intent of `#[non_exhaustive]` on `ExtensionEvent` (src/extension.rs)
- **Failure scenario:** The attribute on the enum covers new variants, not new fields of a struct variant. An implementer can match `Transaction { transaction_type, amount, external, detail }` without `..`. Adding, for example, the sequence or the action date would break that code.
- **Evidence:** from the Rust language rule and the declaration; not compiled as a separate crate. `PostingHistory` and `ExtensionSettings` also have only public fields and no attribute.
- **Fix:** Put `#[non_exhaustive]` on the variant too. Decide the same for `PostingHistory`, with a constructor.

## Claims checked and found correct
- "A product that uses neither gives the same postings as with 0.5.0" (CHANGELOG.md): 400 random lives with late entries and reversals on the fixture's savings product, run on both versions. All 483,111 output lines were equal, including sequences, parents, action dates and `positions_after`.
- No extra cost per day without an extension: best of 15 runs over 20 years, three times. 0.5.0 took 104–106 ns per day and 0.6.0 took 102–114 ns, which is within noise. `Transaction` stays at 96 bytes; `LiveAccount` itself grew from 424 to 488 bytes.
- An error in the middle leaves the account unchanged for `post`, `post_back_valued`, `reverse` and back-dated `apply_changes`: errors injected at successive extension events, whole account compared as JSON, no difference. For `apply_changes` this also covered the re-solve of instalments, sampled at growing intervals. `advance` is M1.
- Live, forecast and projection agree with extensions: a 30-year loan with solved instalments and two extensions (`number_on`, one reading the other, triggers, an internal type). Same solved payment, same postings in the same order over 200 days, and again over 100 days from a projection.
- `number_on` resets the frame also after an error (src/extension.rs): by reading. The result is held, the frame is reset, then the error is returned.
- State copies at the edge of the window (`trim_snapshots`, `replay_snapshot`): by reading. The last copy on or before the first day is kept. The project's property test for late, in-time, stored and forecast lives also passed here.
- "what 0.5.0 saved loads" (CHANGELOG.md): the project's fixture test passed, also with `preserve_order` and `arbitrary_precision` turned on.
- Missing, extra and wrong-version extensions are refused for states read from JSON: the project's test passed. In memory see M2.

## Open questions
- Can an existing account ever gain an extension? With JSON, a compatible new version that adds one is refused ("there is no saved state of extension"), and the only way is to edit the saved JSON by hand. Is that intended, and should "Limits" say so?
- How should an implementer unit-test `on_event`? `ExtensionContext` and `StateMut` cannot be built outside the crate, so every test needs a full runtime.
- `number_on` cannot detect that a formula reads a balance through a custom namespace or function. Should the guide say so?
- Not checked:
  - errors inside `pending` + `roll` and a one-day `advance`: my injection hit no event there
  - the state of a `ForecastAccount` after a failed forecast or solve
  - a panic inside an extension that the host catches
  - swapping `extension_order` for an in-memory state
  - memory use of accounts with large states
