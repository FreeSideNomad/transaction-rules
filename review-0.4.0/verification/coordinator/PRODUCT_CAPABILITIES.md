**Coordinator note.** [Verification](verification/PROD.md) sampled ten matrix rows and confirmed all ten. The product suite passes 27 of 27, and every cited anchor resolves. The verifier made three corrections, which take precedence over the text below:

- The test breakdown is 19 single-test products, 7 card tests and 1 regression, for 27 in total, not 28.
- Row 10 ends with the lease overpaid (receivable below −5,000). It does not show a "negative receipt".
- Row 1's "fully supported" covers only the calculation slice tested.

All 20 blueprints already carry "Design & production notes", so [TR-101](FINDINGS.md#tr-101) means pulling those notes together and scoping them, not adding caveats that are missing. PROD-002 and COMP-003 become [TR-107](FINDINGS.md#tr-107), which is an ergonomic gain, not a capability gap. The `PRODUCTS.md` header still says 0.3.0 ([TR-010](FINDINGS.md#tr-010)).

**Solver exposure ([TR-002](FINDINGS.md#tr-002), [TR-004](FINDINGS.md#tr-004)).** No catalogue product as configured falls outside the solver's supported domain. Product 11, the deferred-interest promotion, is the nearest risk, judged by analysis only. Products 8 and 10 are exposed to the exact-mode residual only if a caller fixes every slot.
