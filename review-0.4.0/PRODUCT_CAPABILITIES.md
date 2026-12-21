# Product capabilities

**Coordinator note.** [Verification](verification/PROD.md) sampled ten matrix rows and confirmed all ten. The product suite passes 27 of 27, and every cited anchor resolves. The verifier made three corrections, which take precedence over the text below:

- The test breakdown is 19 single-test products, 7 card tests and 1 regression, for 27 in total, not 28.
- Row 10 ends with the lease overpaid (receivable below −5,000). It does not show a "negative receipt".
- Row 1's "fully supported" covers only the calculation slice tested.

All 20 blueprints already carry "Design & production notes", so [TR-101](FINDINGS.md#tr-101) means pulling those notes together and scoping them, not adding caveats that are missing. PROD-002 and COMP-003 become [TR-107](FINDINGS.md#tr-107), which is an ergonomic gain, not a capability gap. The `PRODUCTS.md` header still says 0.3.0 ([TR-010](FINDINGS.md#tr-010)).

**Solver exposure ([TR-002](FINDINGS.md#tr-002), [TR-004](FINDINGS.md#tr-004)).** No catalogue product as configured falls outside the solver's supported domain. Product 11, the deferred-interest promotion, is the nearest risk, judged by analysis only. Products 8 and 10 are exposed to the exact-mode residual only if a caller fixes every slot.

[PROD evidence](work/PROD/REPORT.md) · [Canonical findings](FINDINGS.md)

Reviewed all 20 blueprints in `PRODUCTS.md` and mapped them to the pinned integration tests at commit `31fad1824c6033aa7c62bbf10bf4cf89acdb03b7`. The [capability matrix](work/PROD/products.csv) gives each tested slice, missing policy and practical integration boundary. All 27 integration tests passed, covering twenty products, seven card scenarios and one engine regression. The catalogue shows a reusable single-account calculation model with breadth across deposit, lending and cash flow. Product readiness depends on whether the consumer can express and independently validate the full contract, including exceptions.

| Claim | Expected behaviour and basis | Observed behaviour | Source or evidence | Confidence |
|---|---|---|---|---|
| Deposits, loans and fixed cash flows share reusable configuration | Dated rates, accrual, capitalisation and charge rules cover several products | Twenty products execute in one integration suite. Examples include progressive tiers, penalties, fixed and adjustable coupons, and refinancing inputs | [catalogue mapping](work/PROD/products.csv), [suite log](work/PROD/evidence/product-suite.log) | High for mapped slices |
| The catalogue exercises live and forecast mechanics for loan products | Products 5–12 can solve, advance, project and reload with aligned balances | Each invokes the helper that verifies slots, cutoff, positions and loaded continuation | `tests/financial_products.rs:46–95` and product rows 5–12 | High for helper scenarios, which share the engine |
| A simple credit-card workflow can be modelled | Distinct interest positions, a fixed waterfall, promotion expiry, late fee and hardship waiver | Seven tests confirm those behaviours. The blueprint explicitly qualifies its illustrative allocation rules | `PRODUCTS.md:1263–1441`, `tests/financial_products.rs:2138–2721` | High for examples |
| Illustrative loan schedule can handle nonstandard payments | Loan variants model date shifts, balloons, partial payment mechanics and grace | Clear examples for fixed slots, date shifts and early prepayment. The deferred-interest blueprint works around the solve discontinuity by treating the promotional and post-promotional branches separately | `PRODUCTS.md:535–1158`, `tests/financial_products.rs:915–1962` | High for model paths |
| Engine tracks positions of different denominations | Currency support would require units by position or posting and explicit conversion invariants | Positions and transactions carry decimal balance and identifiers. A currency label is convention or external metadata. Native money-unit checks, FX posting semantics and per-currency quantisation were not found | `src/account.rs:144–195`, `src/model.rs:20–34,372–403`, `GUIDE.md:286–299` | High for current public types |

## What the examples prove

- **Deposits and ordinary receivables.** The tiered savings example moves income through accrued interest, capitalisation and withholding positions. The term-deposit example verifies penalty and redemption on an effective business date. The fixed-rate mortgage example validates a holiday and extended maturity. These are good executable examples of the calculation kernel.
- **Phase changes and exceptions.** The adjustable, interest-only, balloon, promo and grace examples use dated rules and different solving windows. Multiple contract phases can require careful coordination of schedules, dates and positions. The promo example is candid about the need to choose the payoff branch before solving. A more general solver would need the guarantees recorded in FIN and could still need product-level bounds.
- **Collections and credit.** A generated instalment can stand in for a repayment in the model. A real collection or card lifecycle needs additional state such as matched settlements, reversals, arrears, cure and ageing. The catalogue demonstrates a late fee and a particular waterfall. It does not furnish a collection state machine or a reference for any regulator's requirements.
- **Fixed coupon, cash management and hosting.** Three coupons and par redemption demonstrate a fixed cash-flow model. A treasury sweep moves decimal positions within one account. Preserve the boundary with external pricing, collateral controls, external ledger commits and multi-account workflows.

## Recommendations

1. Publish a tested support matrix. Define `fully supported` for a specific calculation slice and give readers a short integration appendix on inputs, output cutoff, cash settlement, required host responsibilities and unsupported cases. Generate evidence links from the catalogue and named test targets.
2. Define an optional dated allocation primitive with an explicit total conserved, per-bucket caps, and residual treatment. Use it for card payments, fee/principal allocation, overdraft collections and arrears. A typed helper or extension can establish utility before expanding the core model. Document ordering and rollback on rejected allocations.
3. Investigate factoring contractual due obligations from booked settlements as a separate servicing layer. Start with partial payment, missed payment, cure and reversal reference cases. Carry an obligation identifier and explicit due balance across save/replay. Consider this only after banking integration cases show it belongs inside the library.
4. Keep FX conversion, portfolio netting, external transfer atomicity and legal accounting in a host or sibling library until explicit money units and transaction boundaries are in scope. Parameterised precision alone would leave conversion and conservation undefined.

| Dimension | Score / 10 | Why | Evidence | Confidence and gaps |
|---|---|---|---|---|
| Domain modelling | 7 | Account products and effective-dated terms compose well. Currency, declared due obligations and collection lifecycle are external or implicit | [capability matrix](work/PROD/products.csv) G2–G6 | Medium. Boundary depends on whether target is calculation or servicing |
| Product modelling flexibility | 8 | Twenty tested examples cover several distinct sectors, and extension hooks help when native rules are insufficient. Branches, allocation and phased products need careful construction | [capability matrix](work/PROD/products.csv) 4, 7, 11, 14–17, 20 | Medium. Broad examples do not certify production policy completeness |
