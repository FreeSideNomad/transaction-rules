# Product capability opportunities

### PROD-001 · Distinguish tested product slices from complete servicing models

- **Class** — Feature and documentation opportunity.
- **Category and impact** — High documentation and adoption benefit potential. Consider the card example's fixed demonstrative allocation, treasury sweep inside one account, or loan schedule with internally generated payments.
- **Confidence** — High that the catalogue tests individual slices. Scope of any real deployment depends on the product contract.
- **Contract and location** — `README.md:29–34`, `PRODUCTS.md:8–38,1263–1441,2034–2150`, `tests/financial_products.rs:46–95,2393–2721,3651–3818`.
- **Evidence** — [Product matrix](products.csv) and [integration suite](evidence/product-suite.log).
- **Recommendation and alternatives** — Add scenario-based support tiers and a host responsibility table for settlement, arrears, ledgers, FX and audit. A scoped label on README links is lower effort than maintaining each blueprint's caveats in several places.
- **Delivery** — Small effort. No runtime or data change. Product and technical writers need agreement on what supported means.
- **Acceptance test** — Each blueprint lists one executable claim, its scope and at least one concrete integration responsibility or untested policy. Example terminology is consistent with the README.

### PROD-002 · Reusable allocation rules would reduce hand-coded payment waterfalls

- **Class** — Feature opportunity.
- **Category and impact** — Medium product benefit potential. Card allocations, principal-first or fee-first loans and arrears buckets can share rules currently decomposed into custom ordered postings.
- **Confidence** — Medium. The card example demonstrates the repeated pattern. Additional candidate products need reference cases.
- **Contract and location** — `PRODUCTS.md:1263–1441`, `tests/financial_products.rs:2138–2368,2493–2547`, `src/live.rs:141–222`.
- **Evidence** — Ordered trigger sequence consumes payment-clearing balance. Integration tests verify particular allocations and completion of the clearing position.
- **Recommendation and alternatives** — Prototype an opt-in allocation helper that returns the exact input allocated plus any explicit residual. Keep named positions and dated configuration. Continue composing ordered triggers if the tested gains are too small to support a shared abstraction.
- **Delivery** — Medium effort. Include independent scenarios and avoid altering historical application semantics. Configuring a new primitive may affect persisted products only when adopted.
- **Acceptance test** — A combined payment conserves its amount across buckets and residual; rejects invalid caps atomically; preserves expected balance and ordering across replay; demonstrates at least three product uses without duplicating policy logic.
