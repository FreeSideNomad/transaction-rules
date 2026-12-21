# Independent verification of LIVE

Verifier A. I replayed the supplied probe on a fresh `git archive` of `31fad1824c6033aa7c62bbf10bf4cf89acdb03b7` and added one probe of my own that varies posting phase and type. [Supplied probe output](evidence/a/review_operational_live.log), [variant probe](evidence/a/verify_a_live_variants.rs) and [its output](evidence/a/verify_a_live_variants.log).

```sh
cargo test --locked -j 3 --test review_operational_live -- --nocapture   # exit 101, 2 pass, 1 fail
cargo test --locked -j 3 --test verify_a_live_variants -- --nocapture    # exit 0, prints table below
```

**Hand derivation.** Schedule `repay` is daily from start + 1 day (Jan 2) to maturity (Jan 2), so it has one date. Jan 2 SOD scheduled debit of 7 gives principal −7. The EOD instalment, fixed at 5, gives −12. The back-valued `note` credits only `independent` and has no trigger. A replay that respects the frozen history must therefore leave principal at −12, and the stored ledger sums to −12. Observed −24. The only posting returned is the note. Because frozen types never produce adjustments, the drift is silent.

**Root cause, read at the cited lines.** `repost_frozen` (`src/live.rs:207–221`) reposts *every* stored frozen root for `(date, type)`. `History` groups roots by `(value_date, transaction_type)` only (`src/live.rs:488–495`). The dedup vector `reposted` is local to one `run_scheduled` call (`src/live.rs:232–260`). `run_instalment` skips only if the same-timing scheduled slot reposted (`src/live.rs:286–290`). The SOD pass reposts [7, 5]. Then the EOD instalment pass, which sees an empty `reposted`, reposts [7, 5] again. `consumed_frozen` is written but only used to detect retired slots (`src/live.rs:668–686`). It is not used to prevent a second repost. The comment at `src/live.rs:288` shows the author intended scheduled and instalment postings to share a frozen type, but handled only the same-phase case.

**Competing explanations checked.**
- `check_kinds` (`src/model.rs:715–738`) counts only `scheduled_transactions` per frozen type, so the product is accepted.
- GUIDE.md (lines 664–679 and 946–949), PRODUCTS.md and CHANGELOG.md do not forbid sharing a frozen type between a schedule and an instalment. GUIDE.md:822 says a frozen instalment type "is reposted from `history`".
- The probe uses public API in the documented order: fix, advance, take, then back-value with the complete history.
- No existing test combines a frozen scheduled slot and the instalment on one type. `tests/live_instalments.rs:626` covers a frozen instalment alone.

**Scope (variant probe).** Each row uses a scheduled debit of 7 and an instalment debit of 5 on Jan 2, then the unrelated note replay.

| Scheduled timing | Instalment timing | Same frozen type | Ledger principal | After replay |
|---|---|---|---:|---:|
| SOD | EOD | yes | −12 | **−24** |
| EOD | SOD | yes | −12 | **−24** |
| SOD | SOD | yes | −12 | −12 |
| EOD | EOD | yes | −12 | −12 |
| SOD | EOD | no | −12 | −12 |
| EOD | SOD | no | −12 | −12 |

The defect needs one frozen type shared by a scheduled transaction and the instalment, in *different* phases, on a day when both are stored. Both phase orders fail. On days with only the scheduled posting it does not double, because the instalment slot is empty.

| ID | Independent check | Verdict and report consequence |
|---|---|---|
| LIVE-001 | Reproduced −24 against the hand-derived −12. Root cause confirmed at the cited lines. Validation and docs permit the product. The scope probe bounds the trigger to cross-phase, same-type rows, in both orders | **Confirmed, keep High.** Silent state-vs-ledger drift with a `Posted` outcome. Add the scope bound to the finding: same frozen type, different phases, a day when an instalment is due. Mortgage-style products using a separate scheduled fee type are unaffected. The validation-patch mitigation (reject the combination in `check_kinds`) is cheap and accurate given this scope |
| LIVE report, other rows | The month-end alignment and identical-command probes passed (2/2) | Confirmed as stated. I did not rerun the 8-target existing suite separately. The full suite passed as part of the TEST-002 mutant run, apart from the known LIVE-001 probe |

No disagreement with the original package. New detail: the reverse ordering (scheduled EOD, instalment SOD) fails the same way. The probe only exercised SOD then EOD.
