# Independent Technical and Product Review — transaction-rules

Act as a principal Rust engineer, financial systems architect, and
experienced designer of banking and lending engines.

Conduct a comprehensive, independent evaluation of this library.

Your objective is to determine how good the library is today, what
prevents it from becoming an exceptional financial calculation engine,
and which improvements would deliver the greatest value.

Be critical, evidence-driven and pragmatic. Challenge existing design
decisions, including fundamental architectural assumptions.

Do not assume the current implementation is correct because its tests
pass. Do not assume existing abstractions deserve to survive.

## 1. Understand the library

Read the entire relevant codebase, including:

- README.md
- GUIDE.md
- PRODUCTS.md
- CHANGELOG.md
- Cargo.toml
- All source modules
- Tests, examples and product configurations
- CI configuration

Understand the relationship between transaction-rules, safe-expr
and business-calendar.

Evaluate the current v0.4.0 implementation independently before
consulting previous reviews or design proposals.

Explain the library's conceptual model, intended audience, strengths
and limitations.

## 2. Financial and mathematical correctness

Investigate:

- Decimal arithmetic, precision and rounding policies.
- Interest accrual and capitalisation.
- Day-count conventions and leap years.
- Value-dated properties and tiered interest rates.
- Transaction ordering and cascading triggers.
- Business-day adjustments and calendar interactions.
- Instalment calculation and payment solving.
- Early repayments, overpayments and partial repayments.
- Negative interest rates and negative balances.
- Back-valued transactions and historical corrections.
- Fixed instalments and future payment recalculation.
- Maturity dates and final payment adjustments.

Examine the mathematical assumptions behind the payment solver.

Determine whether it handles discontinuous, non-monotonic and
rounded financial functions correctly. Verify its claim to find
the smallest whole-cent payment that repays the balance.

Identify financial invariants that should always hold and attempt
to construct counterexamples.

Where practical, independently calculate expected results and
compare them with the engine.

## 3. Architecture and domain model

Evaluate:

- AccountType and AccountTypeRuntime.
- AccountCore, ForecastAccount and LiveAccount.
- Separation of product definition, compiled configuration,
  account state and execution.
- Scheduling and transaction processing.
- Effective-dated account rules.
- Expression compilation and evaluation.
- Payment solving.
- Persistence and reconstruction.
- Dependency boundaries.
- Ownership, borrowing, cloning and mutability.

Identify:

- Unnecessary abstractions.
- Missing abstractions.
- Accidental complexity.
- Duplicated logic.
- Excessive coupling.
- Domain concepts represented by weak types.
- Invalid states that the type system could prevent.
- Responsibilities that belong in another module or crate.

Consider whether a substantially simpler architecture could provide
the same capabilities.

If you were designing this library from scratch today, what would
you do differently?

## 4. Public API and developer experience

Evaluate the library from the perspective of a new Rust developer
building a financial application.

Review:

- Discoverability and learnability.
- Naming and conceptual consistency.
- Method signatures and builder patterns.
- Type safety.
- Error handling and diagnostics.
- Boilerplate.
- Configuration ergonomics.
- JSON product definitions.
- Extensibility.
- Documentation and examples.
- API stability and migration costs.

Pay particular attention to whether v0.4.0 successfully provides
one coherent API for live and forecast accounts.

Write short examples of the ideal API for:

1. Opening a savings account.
2. Calculating a mortgage payment.
3. Posting a live transaction.
4. Making an early repayment and recalculating instalments.
5. Changing an interest rate.
6. Adding an account-specific rule.
7. Projecting an existing live account.
8. Saving and restoring an account.

Compare these examples with the existing API.

Recommend specific improvements and show proposed Rust signatures
where useful.

## 5. Live account processing and production readiness

Assess suitability for real financial applications.

Investigate:

- Deterministic execution and replay.
- Atomicity and rollback on failure.
- Idempotency and duplicate transaction handling.
- Day-end processing and recovery.
- Pending operations and stale state.
- Historical reproducibility.
- Back-valuation and frozen transactions.
- Auditability and transaction provenance.
- Product and configuration versioning.
- Persistence compatibility and migrations.
- Concurrency and integration boundaries.
- Reconciliation between forecasts and live processing.

Determine whether equivalent live and forecast scenarios produce
equivalent financial outcomes.

Clearly distinguish responsibilities that belong inside this library
from those that belong in the surrounding banking application,
ledger or persistence layer.

## 6. Product modelling capabilities

Evaluate how naturally the library can express:

- Savings and current accounts.
- Term deposits.
- Fixed and variable-rate mortgages.
- Interest-only loans.
- Consumer loans.
- Revolving credit and credit cards.
- Overdrafts.
- Balloon payments.
- Payment holidays.
- Arrears and penalty interest.
- Fees and commissions.
- Restructured loans.
- Multi-currency products.
- Bonds and other cash-flow instruments.

Review the existing product catalogue critically.

For each relevant product, distinguish between:

- Fully supported.
- Supported with awkward configuration.
- Supported through custom extensions.
- Partially supported.
- Unsupported.

Identify cases where the examples simplify important real-world
financial behaviour.

Recommend general-purpose primitives that would unlock multiple
products without introducing excessive product-specific logic.

## 7. Performance and scalability

Investigate:

- Daily iteration costs.
- Long-term forecasts.
- Repeated payment solves.
- Expression evaluation overhead.
- Schedule generation.
- Allocation and cloning.
- Rule compilation and caching.
- Account history growth.
- Back-valuation costs.
- Processing large portfolios of accounts.

Run representative release-mode benchmarks where practical.

Evaluate whether event-driven execution, segmented accrual,
precomputed schedules or incremental recalculation would provide
meaningful improvements.

Quantify performance claims wherever possible. Preserve financial
semantics when proposing optimisations.

## 8. Reliability and testing

Run the existing checks, including:

    cargo fmt --check
    cargo clippy --all-targets -- -D warnings
    cargo test --all-targets
    cargo test --doc
    cargo doc --no-deps
    cargo run --release --example bench_mortgage

Review the existing test suite for quality, independence and coverage
of meaningful financial behaviour.

Look for:

- Tests that reproduce implementation assumptions.
- Missing boundary conditions.
- Arithmetic overflow and precision loss.
- Unexpected panics.
- Invalid or inconsistent configurations.
- Unbounded execution or resource consumption.
- State corruption after failed operations.
- Serialization and reconstruction inconsistencies.
- Regression risks.

Develop additional isolated tests where necessary to validate
suspected defects.

Prioritise property-based testing, differential testing,
metamorphic testing and independently calculated reference cases.

Do not modify production source code during the review.

## 9. Competitive and strategic evaluation

Research comparable open-source financial calculation libraries,
loan engines, cash-flow modelling systems and banking platforms.

Use primary documentation and source code where available.
Cite sources and distinguish verified capabilities from assumptions.

Evaluate:

- What this library does particularly well.
- Where alternatives have stronger abstractions.
- Which ideas are worth adopting.
- What makes this library distinctive.
- What its ideal scope should be.
- Which features would dilute its purpose.

Consider whether the library should remain a focused calculation
engine or evolve toward a broader financial product execution engine.

Assess this trade-off explicitly.

## 10. Scoring

Score each category from 1 to 10 and justify every score.

| Category                         | Score |
|----------------------------------|-------|
| Financial correctness            | /10   |
| Mathematical robustness          | /10   |
| Architecture                     | /10   |
| Domain modelling                 | /10   |
| Rust idiomaticity                | /10   |
| Public API design                | /10   |
| Developer experience             | /10   |
| Extensibility                    | /10   |
| Product modelling flexibility    | /10   |
| Live account processing          | /10   |
| Reliability and error handling   | /10   |
| Persistence and compatibility    | /10   |
| Performance                      | /10   |
| Testing quality                  | /10   |
| Documentation                    | /10   |
| Maintainability                  | /10   |
| Production readiness             | /10   |
| Overall                          | /10   |

Use a demanding and consistent scoring scale:

- 10 — Exceptional, reference-quality implementation.
- 9 — Excellent, with minor opportunities for improvement.
- 8 — Strong, with identifiable limitations.
- 7 — Good, with meaningful improvements needed.
- 6 — Competent, with significant weaknesses.
- 5 — Requires substantial improvement.
- Below 5 — Fundamental concerns.

Do not inflate scores. Indicate confidence and evidence gaps.

## 11. Findings and recommendations

For every material finding, provide:

- Unique finding ID.
- Severity (Critical, High, Medium, Low).
- Category.
- Source file and line references.
- Description.
- Reproduction or concrete example.
- Financial or engineering impact.
- Recommended solution.
- Alternative solutions and trade-offs.
- Estimated implementation effort.
- Backward compatibility implications.
- Suggested regression tests.

Clearly separate confirmed defects, potential risks, design
preferences and feature opportunities.

Avoid generic advice that could apply to any Rust library.

## 12. Improvement roadmap

Produce a prioritised roadmap covering:

### v0.4.x — Correctness and reliability

Defects, financial correctness, documentation corrections and
backward-compatible improvements.

### v0.5.0 — Architecture and API

High-value simplifications, improved abstractions, API improvements
and justified breaking changes.

### Subsequent releases — Product capabilities

Features that materially expand the range of financial products
the library can support.

### v1.0.0 — Stability

Define explicit acceptance criteria for a stable public API,
financial correctness, persistence compatibility, performance,
documentation and production readiness.

For each recommendation, assess impact, effort, risk and dependencies.

Include a list of features and abstractions that should be removed,
simplified or deliberately avoided.

## 13. Final deliverables

Create a review directory named review-0.4.0 containing:

- EXECUTIVE_SUMMARY.md
- FINANCIAL_CORRECTNESS.md
- ARCHITECTURE.md
- API_DESIGN.md
- PRODUCT_CAPABILITIES.md
- PRODUCTION_READINESS.md
- PERFORMANCE.md
- TESTING.md
- COMPETITIVE_ANALYSIS.md
- FINDINGS.md
- ROADMAP.md

Include any additional test cases and benchmark results in the
review directory.

Finish with direct answers to these questions:

1. Would you use this library in a real financial institution today?
   For which purposes and under what conditions?
2. What is the most serious defect or risk?
3. What is the biggest architectural weakness?
4. What is the most valuable existing design decision?
5. What are the five highest-value improvements?
6. What should be simplified or deleted?
7. What would you change if backward compatibility did not matter?
8. What would make this a genuinely exceptional library?
9. What is preventing a stable 1.0 release?
10. What should the maintainer work on next?

## Review principles

Be intellectually independent and challenge assumptions.

Preserve good design decisions. Recommend complexity only when its
benefits justify the cost.

Do not equate more features with better design.

Do not invent defects, benchmark results or financial requirements.

Support conclusions with source code, reproducible experiments,
documented behaviour or clearly identified reasoning.

Report checks that could not be completed and explain why.

The goal is a smaller, clearer, more powerful, mathematically
reliable and maintainable financial engine.

Complete the evaluation before implementing any recommendations.

---

[Parallel execution plan](EXECUTION_PLAN.md)
