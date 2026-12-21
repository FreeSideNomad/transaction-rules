# Independent verification of PROD

Reran the product suite on a clean archive of pinned commit `31fad1824c6033aa7c62bbf10bf4cf89acdb03b7`. 27 tests passed in 2.65 seconds, which matches the 27 in `work/PROD/evidence/product-suite.log`. Every line anchor cited in `products.csv` for `PRODUCTS.md` and `tests/financial_products.rs` points to the named blueprint or test. [Suite log](evidence/b/prod-suite.log), [static checks](evidence/b/prod-static.log)

```sh
cargo test --locked --test financial_products
```

The 27 tests are 19 single-test products, 7 card tests for product 14 and 1 engine regression. The REPORT's "twenty products, seven card scenarios and one engine regression" adds up to 28. Reword it.

## Catalogue rows

I sampled ten rows across every support level used. The matrix has no "unverified" level. Every row cites source, so none could be sampled. All requested categories have rows: deposits 2–4, current account 1, mortgages 5–8, loans 9 and 12, lease 10, revolving credit 15, cards 14, overdraft 13, balloon 8, payment holidays 5 and 9, arrears G2, penalties 3 and G2, fees 1, 9 and 13, restructuring G3, multi-currency G4, bonds 18.

| Row | Independent check | Verdict and report consequence |
|---|---|---|
| 1 Current account, Fully supported | Test rejects a zero deposit and an over-balance withdrawal atomically. It attaches a capped standing order (`min(6000, max(0, balance))`), suppresses the February fee and runs `pending`/`roll` at the adjusted month-end through save and load | Confirmed for the tested slice. The label overstates the product, because holds and authorised balance are host-side. Scope "Fully supported" to the calculation slice, as PROD-001 recommends |
| 5 Fixed mortgage, Fully supported | `calculate_payment(true)` reaches zero. It covers a fixed first slot, a 3-month `Suppress` holiday, extension to MLK Day 2057 (cutoff 2057-01-16), unfix-and-resolve, and `assert_runs_live` | Confirmed |
| 9 Personal loan, Fully supported | After a 2-month holiday, 10 slots remain and the payment goes up. Principal stays positive at the start of the shifted EOD cutoff and is zero the day after. The fee is 300.00 | Confirmed |
| 10 Lease, Awkward | Residual is fixed at 15,000 and `fees_billed` is 540. After an unscheduled curtailment, `lease_receivable` ends below −5,000 | Confirmed level. Correct the wording: the account ends up overpaid (receivable negative) because later rentals are not re-solved. It is not a "negative receipt". This supports the Awkward label |
| 11 Deferred-interest promo, Awkward | Scenario A fixes six payments of 200 and never solves. Scenario B fixes the promo slots at 100 and solves only from 2027-08-02. The blueprint note (`PRODUCTS.md:1069`) states the step discontinuity | Confirmed. No test solves across the promo threshold. See the FIN cross-check below |
| 13 Overdraft, Fully supported | A 1,000 draw plus its 5 fee is rolled back as `overdraft_limit_exceeded`. A temporary limit of 2,000 allows it. Interest checks are 4.02 and 11.66 | Confirmed |
| 14 Card, Partial | The 7 tests and the waterfall assertions exist. The blueprint itself (`PRODUCTS.md:1433–1439`) says US cards need APR-descending excess allocation | Confirmed. Partial is correctly stated |
| G2 Arrears, Partial | `product_14_tsys_delinquency…` underpays 20 against a minimum of 30. It asserts a 35 late fee on the shifted due date, and the frozen fee survives a back-valued waiver. There is no days-past-due, ageing or penalty-rate test | Confirmed |
| G4 Multi-currency, Unsupported | `src/` and `GUIDE.md` never mention currency or denomination. `GUIDE.md:288–290` rounds every non-max-precision amount to the cent, so 0- and 3-decimal currencies cannot be quantised natively | Confirmed. You could add the fixed cent quantisation as concrete evidence |
| 3 Term deposit, Fully supported (spot) | The anchor resolves to `product_03_term_deposit_cd_penalty_and_rollover`, and the suite passes | Confirmed at anchor level only. I did not read its assertions |

## Findings

| ID | Independent check | Verdict and report consequence |
|---|---|---|
| PROD-001 | **Strongest claim:** `PRODUCTS.md:3–6` and `README.md` call these "complete" products. The catalogue header still says `0.3.0` in a 0.4.0 release. **Counterexample sought:** all 20 blueprints already carry "Design & production notes", and some name host duties. Product 1 says scheduled debits are not constraint-checked, product 11 gives the branch-first solve, and product 14 states the US allocation gap. The notes are scattered, and there is no host-responsibility table or support tier | Confirmed, with nuance. Acknowledge the existing notes, and frame the recommendation as consolidating them and scoping "complete". It is not a missing caveat. Add the stale `0.3.0` label as a small doc fix |
| PROD-002 | **Counterexample sought:** an existing allocation helper. A search of `src/` and `GUIDE.md` for allocation and waterfall finds only memory-allocation comments. The card waterfall uses 6 ordered `add_trigger_transaction` rules with `min`/`max` over `payment_clearing`, which depends on insertion order (`PRODUCTS.md:1433`) | Confirmed that there is no primitive. A waterfall can be expressed today, so this is an ergonomics and safety opportunity, not a capability gap. Keep Medium confidence |

## Cross-check with FIN-001 to FIN-003

Only products 5–12 use the solver (`calculate_payment` or `assert_runs_live`).

- **FIN-003 (final adjustment assumes one-for-one sensitivity):** no catalogue product is affected. Each instalment type is a single debit leg on the solved position. These are `redemption` (mortgage.json, products 5, 6 and 8, and product 7's own builder), `repay` (9, 11, 12) and `rental` (10).
- **FIN-001 (non-monotone balance):** no catalogue product reproduces it as configured. Product 11 is the closest. Its waiver applies to every payment that clears principal by `promo_check`, so the closing balance stays non-increasing with a downward step. That is not FIN-001's bounded rebate window. The step can still leave no exact cent root when later slots are fixed. Example: promo slots solved and post-promo slots fixed at a small positive amount, so the balance jumps from about +75 to below zero at 200. The blueprint avoids this by choosing the branch first. Verdict: inconclusive, from analysis only, with no probe run. A product with a tiered or window-limited rebate tied to the payment amount would hit FIN-001. The bonus saver (row 4) and card promo (row 14) are payment-conditioned but never solved.
- **FIN-002 (fixed-only exact solve accepts residual):** no catalogue test solves with every slot fixed. Exposure is latent for products 8 and 10 (fixed final slot) if a caller also fixes every regular slot.

Report consequence: row 11 should cite FIN-001/FIN-003 as the reason it is Awkward, and say that the solver contract assumes a monotone balance. The FIN limits do not lower the support level of any other catalogue row.
