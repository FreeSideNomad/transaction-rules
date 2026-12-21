# Independent verification of TEST

Verifier A. I replayed the supplied overflow probe and mutation-tested the excluded guard on a fresh `git archive` of `31fad1824c6033aa7c62bbf10bf4cf89acdb03b7`. [Overflow probe output](evidence/a/review_operational_test.log) and [mutant suite run](evidence/a/test002-mutant-le.log).

```sh
cargo test --locked -j 3 --test review_operational_test -- --nocapture   # exit 0
# separate copy, src/forecast.rs:205 `to < acc.first_day().0` -> `to <= acc.first_day().0`
cargo test --locked -j 3 --no-fail-fast                                  # exit 0, 408 passed (all targets + doctests)
```

| ID or claim | Independent check | Verdict and report consequence |
|---|---|---|
| Overflow probe | Final balance 79228162514264337593543950331 = `Decimal::MAX` (…335) − 4. Sequences 1, 2, 3 | Confirmed |
| Baseline "371 tests + 37 doctests" | The unmutated pinned suite totals 408 passing across 35 result lines in my mutant run. That is consistent, and the mutant changes no outcome | Consistent. Coverage percentages were not rerun |
| TEST-001 | No pinned test combines a frozen scheduled slot and the instalment on one type. `tests/live_instalments.rs:626` covers a frozen instalment alone, and `check_kinds` counts only scheduled slots. My variant probe ([LIVE note](LIVE.md)) shows the gap is specifically cross-phase. **Limitation:** the proposed "no-effect replay" oracle catches doubling but not mis-*ordering*. When phases are wrong but totals agree, as in a phase-sensitive rule between the slots, it still needs the ordering check named in the acceptance criteria | Confirmed. Keep it as a high-benefit test opportunity tied to LIVE-001. Add the reverse phase order (scheduled EOD, instalment SOD), which also fails |
| TEST-002 | `.cargo/mutants.toml:29–33` excludes `replace < with (==\|<=) in forecast_through_eod` with a comment that it is "Not equivalent, but unreached". The guard is at `src/forecast.rs:205–207`. The `<=` mutant survives all 408 pinned tests | **Confirmed.** The exclusion is accurate and the gap is real. Not shown: whether `<=` actually changes a result (non-equivalence rests on the source comment). I did not run the `==` mutant. Keep Medium |

No disagreement with the package.
