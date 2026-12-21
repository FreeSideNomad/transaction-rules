# transaction-rules 0.4.0 independent review

**Draft at pause.** Cross-verification, scoring and integration of all packages remain open. Links to final chapters will resolve when the review is published.

Reviewed commit `31fad1824c6033aa7c62bbf10bf4cf89acdb03b7` on Apple M5 and macOS. Three reviewers covered financial behaviour, API and design, and live operations. The saved work includes runnable probes and benchmark samples. [Environment](../baseline/ENVIRONMENT.md) · [Scope](../baseline/COVERAGE.md) · [Findings](../FINDINGS.md) · [Roadmap](../ROADMAP.md)

## Adoption decision

Use v0.4.0 for independently reconciled projections, product design and conventional loan calculations whose assumptions and dates have been verified. Pilot live use with synthetic or parallel-run data, accepted external inputs and reconciliation. Defer authoritative servicing with frozen back-valuation, unrestricted product formulas in payment solving, or positional state upgrades until the relevant failure modes are addressed. Integrate durable state and ledger posting commits, input deduplication, audit retention and concurrency in the host. [Production readiness](../PRODUCTION_READINESS.md) · [Financial correctness](../FINANCIAL_CORRECTNESS.md)

The pinned release passed 371 unit and integration tests, 37 doctests, formatting, lint, documentation generation, the Rust 1.85 check and dependency policy checks. Measured line coverage was 96.28%. Targeted cases still found defects across feature boundaries. [Baseline results](../baseline/CHECKS.md) · [Testing](../TESTING.md)

## Decisions for the maintainer

| Question | Assessment |
|---|---|
| 1. Where would you adopt it? | Start with conventional, reconciled forecasts and bounded product simulations. Use a shadow ledger for live pilots and specify supported product shapes and cash-flow contracts. |
| 2. Most serious defect or risk? | An unrelated historic credit can double a frozen principal debit when a scheduled transaction and an instalment reuse a frozen type across day phases. Principal moved from −12 to −24 and the returned postings contained only the unrelated credit. |
| 3. Biggest architectural weakness? | The engine duplicates ordinary posting decisions across forecast and live loops, then identifies frozen history too coarsely for phase-sensitive replay. Build around explicit phase and posting origin, with mode-specific input and output policy. |
| 4. Most valuable design decision? | Compile inspectable product definitions into reusable runtime plans, with separate public live and forecast account types. Live and forecast solving already share one algorithm. |
| 5. Five highest-value improvements? | Guard frozen replay. Bound and document solve guarantees. Make state upgrades shape-aware. Define forecast date and input semantics. Add independent financial and recovery oracles to release tests. |
| 6. What should be simplified or removed? | Share routine posting and trigger logic. Replace the ambiguous same-type replay configuration with explicit origins or typed rejection. Keep the product catalogue as checked examples. |
| 7. What would change without compatibility constraints? | Use named, versioned snapshots and origin-aware postings from day one. Give forecasts explicitly dated inputs and explicit admission policies. Replace the adjustment boolean with a declared solve and outcome policy. |
| 8. What would make the library exceptional? | Publish checkable financial contracts, small independent model oracles and a reference integration that proves replay, restoration and posting totals agree. Keep common products concise to configure. |
| 9. What blocks 1.0? | Unresolved frozen-history replay and state migration risks, solver guarantees that exceed its domain, and missing cross-mode and versioned recovery tests. |
| 10. What should happen next? | Add the frozen-replay case as a regression, ship an atomic guard or phase-aware fix, and seek a companion patch that documents and narrows the solver contract. |

## Scores

Scores use the prompt's 1–10 scale. Overall quality is a judgement about the crate's intended scope and release risks. Production readiness covers authoritative live financial use.

## Report index

- [Financial correctness and calendars](../FINANCIAL_CORRECTNESS.md)
- [Architecture](../ARCHITECTURE.md)
- [API design and eight consumer scenarios](../API_DESIGN.md)
- [Product capabilities](../PRODUCT_CAPABILITIES.md)
- [Production readiness and persistence](../PRODUCTION_READINESS.md)
- [Performance measurements](../PERFORMANCE.md)
- [Testing and validation](../TESTING.md)
- [Competitive analysis](../COMPETITIVE_ANALYSIS.md)
- [Canonical findings](../FINDINGS.md)
- [Prioritised improvement roadmap](../ROADMAP.md)
