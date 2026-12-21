# transaction-rules 0.4.0 independent review

Reviewed commit `31fad1824c6033aa7c62bbf10bf4cf89acdb03b7` (v0.4.0) on an Apple M5 running macOS 26.3.1. Ten review packages were written independently across three lanes: financial behaviour, design and usability, and operations and reliability. Each package was then verified by a different lane on a clean copy of the pinned commit. Every Critical or High claim was reproduced. [Environment](baseline/ENVIRONMENT.md) · [Scope](baseline/COVERAGE.md) · [Findings](FINDINGS.md) · [Roadmap](ROADMAP.md) · [Verification](verification/)

## Adoption decision

**Adopt now** for product design, reconciled forecasts and conventional loan calculations whose dates and assumptions you check independently. **Pilot** live servicing with a shadow ledger, synthetic or parallel-run data, and two product rules: no frozen transaction type shared between a schedule and the instalment in different day phases, and no field reordering across product versions declared compatible. **Defer** authoritative servicing until 0.4.1 closes [TR-001](FINDINGS.md#tr-001) and [TR-003](FINDINGS.md#tr-003). Payment solving on rebate-style or otherwise nonmonotone formulas should also wait for 0.4.1 to close [TR-002](FINDINGS.md#tr-002). The host keeps responsibility for durable commits, idempotency, concurrency and audit retention. [Production readiness](PRODUCTION_READINESS.md) · [Financial correctness](FINANCIAL_CORRECTNESS.md)

The pinned release passed 371 tests, 37 doctests, formatting, lint, documentation, the Rust 1.85 check and dependency policy. Line coverage was 96.28%. Targeted cases across feature boundaries still found three High defects. No Critical defect was found. Three confirmed defects are gaps left by fixes for 0.3.0 blockers ([cross-check](verification/coordinator/prior-review-crosscheck.md)). [Baseline](baseline/CHECKS.md) · [Testing](TESTING.md)

## Decisions for the maintainer

| Question | Assessment |
|---|---|
| 1. Where would you adopt it? | Conventional, reconciled forecasts and bounded product simulations today. Live pilots only behind a shadow ledger, with the two product rules above. State the supported product shapes and cash-flow contracts in writing ([TR-101](FINDINGS.md#tr-101)). |
| 2. What is the most serious defect or risk? | [TR-001](FINDINGS.md#tr-001). A back-valued credit to an unrelated position doubles a frozen principal debit from −12 to −24. Replay reports success and returns only the unrelated credit. The trigger is exact: one frozen type shared by a scheduled transaction and the instalment in different phases, in either order. A one-line compile-time rejection closes it for 0.4.1. |
| 3. What is the biggest architectural weakness? | Forecast and live implement routine posting and trigger decisions separately, so their policies drift: admission ([TR-006](FINDINGS.md#tr-006)), internal postings and date guards ([TR-005](FINDINGS.md#tr-005)). Frozen history is also identified too coarsely to replay phase-sensitive slots ([TR-001](FINDINGS.md#tr-001)). Build around explicit posting origin and one executor with declared mode policy. |
| 4. Which existing decision is most valuable? | Compiling inspectable product definitions into reusable runtime plans, with separate public live and forecast account types. Live and forecast solving already share one algorithm. |
| 5. Which five improvements have the highest value, in order? | (1) Reject the cross-phase frozen-type shape and add the replay regression ([TR-001](FINDINGS.md#tr-001)). (2) State the solver's monotone domain and require exact zero in exact mode ([TR-002](FINDINGS.md#tr-002), [TR-004](FINDINGS.md#tr-004)). (3) Document and then enforce ordinal layout for compatible versions ([TR-003](FINDINGS.md#tr-003)). (4) Validate forecast date boundaries and document forecast admission ([TR-005](FINDINGS.md#tr-005), [TR-006](FINDINGS.md#tr-006)). (5) Add independent financial oracles and the missing mutation fixture ([TR-102](FINDINGS.md#tr-102), [TR-009](FINDINGS.md#tr-009)). |
| 6. What should be simplified or removed? | Share routine posting and trigger logic between modes. Replace the ambiguous reuse of one frozen type across slots with explicit origins, or with typed rejection. Keep the product catalogue as checked examples with scoped support claims, not as product subclasses. |
| 7. What would change without compatibility constraints? | Named, versioned state and origin-aware postings from day one ([TR-003](FINDINGS.md#tr-003), [TR-106](FINDINGS.md#tr-106)). Forecast inputs carry their own dates and an explicit admission policy. A declared solve domain and outcome policy replaces the `adjust_last_payment` boolean. A typed forecast snapshot ([TR-104](FINDINGS.md#tr-104)). |
| 8. What would make the library exceptional? | Published, checkable financial contracts. Small independent model oracles in the release suite. A reference integration proving that replay, restore and posting totals agree. Common products should stay concise to configure. |
| 9. What prevents 1.0? | Frozen-history replay identity, positional state migration, solver guarantees broader than the solver's domain, and missing cross-mode and versioned recovery tests. See the [1.0 criteria](ROADMAP.md#10--release-criteria). |
| 10. What should the maintainer do next? | Turn the TR-001 variant probe into a regression and ship the compile-time guard together with the TR-004 exact-mode fix and the solver and compatibility documentation, as 0.4.1. Then design posting origin and named state together for 0.5. Both change the saved format. |

## Scores

Scale from the review prompt: 10 reference quality, 8 strong with identifiable limitations, 7 good with meaningful gaps, 6 competent with significant weaknesses, 5 substantial improvement needed. Owners follow the [execution plan](plan/EXECUTION_PLAN.md). Where verification changed a package score, the change is noted.

| Dimension | Score | Owner | Why | Evidence | Confidence |
|---|---:|---|---|---|---|
| Financial correctness | 7 | FIN | Rounding, accrual and conventional loans are well supported. The exact-mode residual and unstated solver assumptions are contract gaps | [TR-002](FINDINGS.md#tr-002), [TR-004](FINDINGS.md#tr-004), [FIN](FINANCIAL_CORRECTNESS.md) | Medium: selected products and arithmetic cases |
| Mathematical robustness | 6 | FIN | Exact cent verification is sound inside the monotone domain. Outside it, the public promise fails, and the final-slot correction assumes one-for-one sensitivity | [TR-002](FINDINGS.md#tr-002) | High for examples, medium in general |
| Architecture | 7 | ARCH | Strong boundaries between product, runtime and account state. Parallel forecast and live loops drift in observable ways | [TR-006](FINDINGS.md#tr-006), [Architecture](ARCHITECTURE.md) | High |
| Domain modelling | 7 | PROD | Positions and effective-dated terms compose well. Currency, due obligations and collection lifecycle are external or implicit | [Products](PRODUCT_CAPABILITIES.md) | Medium |
| Rust idiomaticity | 8 | ARCH | Private state behind read-only access, central `Result` errors and shared immutable plans. Expression framing and snapshot typing need cleanup | [TR-105](FINDINGS.md#tr-105), [TR-104](FINDINGS.md#tr-104) | Medium-high |
| Public API design | 7 | API | Coherent main workflows and useful mode separation. Gaps at input-date and historical-slot boundaries | [TR-005](FINDINGS.md#tr-005), [TR-007](FINDINGS.md#tr-007), [API](API_DESIGN.md) | High |
| Developer experience | 7 | API | All eight scenarios work. Home-grown products and effective-dated changes remain verbose, and errors lack field paths | [TR-103](FINDINGS.md#tr-103) | High |
| Extensibility | 7 | ARCH | Functions, namespaces, rate methods and account rules cover substantial variation. Context coupling affects reproducibility | [TR-105](FINDINGS.md#tr-105) | High |
| Product modelling flexibility | 8 | PROD | Twenty tested products across several sectors. Allocation waterfalls and phased products need careful construction | [TR-107](FINDINGS.md#tr-107), [products.csv](work/PROD/products.csv) | Medium |
| Live account processing | 6 | LIVE | Progression, projection, rejection rollback and prepared day-end work. One accepted product shape silently drifts on replay | [TR-001](FINDINGS.md#tr-001) | High |
| Reliability and error handling | 7 | TEST | Structured errors and atomic refusals on the paths tested. Confirmed ledger drift, and one misleading error variant | [TR-001](FINDINGS.md#tr-001), [TR-008](FINDINGS.md#tr-008) | Medium |
| Persistence and compatibility | **6** (package: 7) | STATE | Current-format restart is reliable. The documented route for a shape change can relabel balances. Lowered after verification reclassified STATE-001 as a documented-contract defect | [TR-003](FINDINGS.md#tr-003) | High for current format, medium for migration |
| Performance | 8 | PERF | A 30-year mortgage solves in 15.3 ms and a forecast takes 1.2 ms. Portfolio throughput and memory are unmeasured | [Performance](PERFORMANCE.md), [TR-109](FINDINGS.md#tr-109) | Medium |
| Testing quality | 8 | TEST | Broad suite with independent values, a Python port and generators. No adversarial cross-feature cases. One guard is excluded from mutation testing | [TR-009](FINDINGS.md#tr-009), [Testing](TESTING.md) | High for breadth, medium for independence |
| Documentation | **7** (package: 8) | API | Substantial runnable guide and migration notes. Lowered because four confirmed defects are missing or wrong contract statements | [TR-002](FINDINGS.md#tr-002), [TR-003](FINDINGS.md#tr-003), [TR-004](FINDINGS.md#tr-004), [TR-006](FINDINGS.md#tr-006) | Medium-high |
| Maintainability | 7 | ARCH | A clear module split and indexed compiled execution, alongside a large runtime facade and duplicated transaction sequences | [Architecture](ARCHITECTURE.md) | Medium-high |
| Production readiness | 5 | Coordinator | Covers authoritative live financial use. Two High defects affect live state and persistence, and the host carries durable commits, idempotency, concurrency and audit. Ready for pilots behind a shadow ledger | [Production readiness](PRODUCTION_READINESS.md) | High |
| **Overall** | **7** | Coordinator | A well-engineered calculation engine for its intended scope, with unusually good baseline hygiene. Three High contract defects are bounded and cheap to guard in 0.4.1. This average does not offset the production-readiness score | All chapters | Medium-high |

## Report index

- [Financial correctness and calendars](FINANCIAL_CORRECTNESS.md)
- [Architecture](ARCHITECTURE.md)
- [API design and eight consumer scenarios](API_DESIGN.md)
- [Product capabilities](PRODUCT_CAPABILITIES.md)
- [Production readiness and persistence](PRODUCTION_READINESS.md)
- [Performance measurements](PERFORMANCE.md)
- [Testing and validation](TESTING.md)
- [Competitive analysis](COMPETITIVE_ANALYSIS.md)
- [Canonical findings](FINDINGS.md)
- [Prioritised improvement roadmap](ROADMAP.md)

## Disclosed limits

- **Severity dispute.** The TR-003 severity is disputed (verifier: Medium; coordinator: High), and the reasoning is recorded in the register.
- **Analysis only.** Product 11's exposure to the solver limits was judged by analysis alone, without a probe.
- **Unverified comparator claims.** Fineract's re-amortization claims and the Strata FixedCouponBond and DayCounts rows are unverified.
- **Load during timing.** Benchmarks ran on a shared developer machine. The verification rerun had a load average of about 4.
- **Mutation testing.** The release has no production diff, so the CI mutation job was not run.
- **Write location.** The review wrote only to this directory and to disposable source copies. No production source was changed.
