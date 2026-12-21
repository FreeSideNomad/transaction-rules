# Independent verification of API

Replayed the consumer example on a clean `git archive` of `31fad1824c6033aa7c62bbf10bf4cf89acdb03b7`, and ran three extra probes of my own. Both runs exited 0. Results: [consumer](evidence/c/api-consumer.log), [extra probes](evidence/c/verify-c-probes.log) from [review_verify_c.rs](evidence/c/review_verify_c.rs).

```sh
cp work/API/consumer/review_api_consumer.rs <copy>/examples/
CARGO_TARGET_DIR=<scratch>/target-C cargo run --locked -j 3 --example review_api_consumer
cp verification/evidence/c/review_verify_c.rs <copy>/tests/
cargo test --locked -j 3 --test review_verify_c -- --nocapture --test-threads 1
```

**Scenario count.** The example has eight numbered scenarios (lines 66–160), plus three boundary probes A, B and C. All compile against public exports only and print the same output as the package log. The report accurately states that the eight `PROPOSED.md` sketches are not compiled.

| ID | Independent check | Verdict and report consequence |
|---|---|---|
| API-001 | Replay reproduces the change. The rustdoc scopes the restriction to live accounts: `fix_instalment` errors when "on a live account, `date` is on or before the open day" (`src/runtime.rs:1113–1114`). `projection` says only that "solves leave the instalments on or before the open day alone" (`src/runtime.rs:1229–1230`). Extra probe: `apply_calculated_instalment` on a projection leaves the past slot at 2,761.69 (`set_calculated` honours `forecast_from`, `src/runtime.rs:189–196`), while `fix`/`unfix` do not (`199–207`). Forecasting projections to 2030-01-15 with and without the past fix gave identical principal (458,763.60) and identical 1,877 postings | Confirmed. This is documented by omission, not a contract violation. It is an inconsistency between the guarded slot mutators. It is display-only and does not change balances or postings. **Recommend Low** rather than Medium |
| API-002 | Replay reproduces it. Reverse direction probe: a deposit with `value_date` Jan 1 placed under the Jan 3 key posts on Jan 3. Accrual to Jan 5 was 2.000 against 4.000 if it had posted on its value date. The before-start guard checks keys only (`src/forecast.rs:162`). Docs: `ExternalTransaction.value_date` is "Value date." (`src/model.rs:624`). `forecast_with_external` says "grouped by date" (`src/runtime.rs:1032–1033`). Precedence is unstated | Confirmed. This is undocumented precedence with a silent financial effect, so it is a defect-class gap rather than documented behaviour. Keep Medium. It requires caller misuse, because `group_by_date` cannot produce it |
| API-003 | Replay probe C: `position` on a deserialised `ForecastAccount` errors until `reopen`. This is documented at `src/account.rs:192–198` | Confirmed. It is documented behaviour and a design preference |
| API-004 | Probe: an invalid validation formula gives ``Formula(Error("in expression `transaction.amount >* 0`: syntax error at 20: unexpected '*'"))``. A misspelt scheduled formula gives ``... `account.balanse * 2`: unknown variable 'account.balanse'``. Neither names the transaction type (`deposit`) or the scheduled transaction (`interest`). The cause is that `Expressions::new` iterates de-duplicated source strings (`src/expressions.rs:35–41`) | Confirmed. The error carries the expression text and position but no field path. Design preference, Medium benefit, as stated |

No failed reproduction attempts. One unrelated probe check, whether the projection snapshot JSON contains the fixed amount, returned false because of the serialised format. It was not pursued and bears on no finding.
