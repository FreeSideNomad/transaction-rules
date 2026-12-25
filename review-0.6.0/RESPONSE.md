# Response to the adversarial reviews of 0.6.0 (2026-12-24)

Two independent reviewers read snapshot 0d09ecd: [engine and extensions](REVIEW-ENGINE.md) (E) and
[strategies, API and documentation](REVIEW-STRATEGIES.md) (S). No finding was critical. All nine major ones were
confirmed in the code, and fixed with a test that failed before, except S-M4, which is documentation.

| Finding | Verdict | Change |
|---|---|---|
| E-M1 A failed `advance` loses the record of issued postings | confirmed, in 0.5.0 too | Issued postings are trimmed only after success. `an_advance_that_fails_beyond_the_window_changes_nothing`, and one without an extension |
| E-M2 A state that was never JSON keeps the old configuration, or panics | confirmed | A state of another runtime is read like JSON. `a_state_that_was_never_json_loads_like_one_that_was` |
| E-M3 `roll` accepts the day-end of another state | confirmed | `Pending::base_issued`, a digest of the issued postings and details. `a_day_end_of_another_state_is_stale` |
| E-M4 A fraction changes in JSON | confirmed | `serde_json` feature `float_roundtrip`. `a_fraction_in_a_detail_or_a_state_survives_json` |
| E-M5 The digest of a detail depends on the build | confirmed | Digest of the value with sorted keys. `a_detail_has_one_digest`, also run with `preserve_order` and `arbitrary_precision` |
| E-m1 `PartialEq` that leaves out a field | documented | on `Extension::State` |
| E-m2 `check_run_again` compares totals | documented | rustdoc and guide |
| E-m3 A state that JSON cannot hold | fixed | `check_run_again` saves and loads each state |
| E-m4 Terms changed on the opening day | documented | `Extension::open` and guide: do not copy terms into the state |
| E-m5 `null` as a detail | fixed | It is no detail, everywhere |
| E-m6 Fields of an event | fixed | `#[non_exhaustive]` on the variant and on `PostingHistory`, with `PostingHistory::new` |
| S-M1 `active_when` ignored on constraints, validations, the instalment | confirmed | Constraints, rate tables and the instalment can have it; on a validation it is refused |
| S-M2 Validations of an inactive type refuse a product | confirmed | They are left out |
| S-M3 An inactive frozen type stops an extension | confirmed | Only active types count. If an old version of the product posted such a type, a late entry for those days is still refused by the engine's check of frozen postings |
| S-M4 Advice on account rules | confirmed | Guide, catalog and design note say what it needs; number 21 allows it |
| S-m1 A trigger on an inactive type | documented | as the second thing that is not checked |
| S-m2 Corrections after an upgrade | documented | changelog and design note |
| S-m3 Version of the account type | documented | a rule for the author. `AccountTypeDefinition::version` is now required |
| S-m4 Decimals as JSON numbers | documented | write strings |
| S-m5 Keys that are there twice | fixed | refused in strategies, choices, conditions, values and extensions |
| S-m6 Wrong `extension_order` | fixed | `check` |
| S-m7 A setting that is `null` | fixed | |
| S-m8 Text search for reads | partly | A position with the name of an extension works. **Not changed:** the name of an item inside a text literal still refuses the product, with a message |
| S-m9 Names of `values` | fixed | `check` |
| S-m10 Upgrade notes | fixed | |
| S-m11, S-m12 Wrong words and comments | fixed | |

Open, for the owner to decide later: how an account gets an extension that its product did not have; a way to convert the
state of an older version; unit tests of `on_event` without a runtime.
