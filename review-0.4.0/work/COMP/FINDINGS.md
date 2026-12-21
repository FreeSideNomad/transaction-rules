# Competitive evaluation opportunities

## COMP-001 · Add a closed-form comparison for a simple homogeneous loan

- **Class and impact** — Feature opportunity, Medium benefit. A separate equation provides a stable check of schedule and payment semantics for well-defined products.
- **Confidence** — High for the reference contract. No independent execution of NumPy Financial was needed to verify the documented equation.
- **Location and example** — `src/solver.rs:40–190`, `GUIDE.md:454–493`. Match zero-rate and positive uniform-period end-of-period loans to a documented payment equation. [NumPy Financial PMT contract](https://numpy.org/numpy-financial/latest/_api_stubs/numpy_financial.pmt.html)
- **Recommendation** — Use checked Decimal arithmetic or independently specified values, then verify both minimum-cent regular amount and exact final adjustment. Do not add Python as a runtime dependency.
- **Delivery** — Small test change and guide note, no compatibility impact.
- **Acceptance test** — Tests cover equation assumptions and distinguish exact equation magnitude from posted rounding.

## COMP-002 · Preserve accrual period provenance for products that need it

- **Class and impact** — Feature opportunity, Medium benefit. Bond and lending products with a stub or shifted payment date need clear period boundaries.
- **Confidence** — High that the comparator exposes the distinction. Confirm demand and dependency capabilities before designing a new abstraction.
- **Location and example** — `src/model.rs:250–339`, `src/plan.rs:166–224`. A weekend-adjusted coupon can accrue over original contractual boundaries while posting on a different date. [Strata schedules](https://strata.opengamma.io/schedules/) · [Strata period data](https://strata.opengamma.io/apidocs/com/opengamma/strata/basics/schedule/SchedulePeriod.html)
- **Recommendation** — Prototype a resolved period view derived from existing schedules with an explicit day-count helper. An extension recipe may suffice before adding public types.
- **Delivery** — Medium. Keep current date and JSON representations during evaluation. Public serialization requires a compatibility design.
- **Acceptance test** — A stub, a leap-day case and an adjusted coupon each give independently determined cash flows and show contractual and posting dates.

## COMP-003 · Establish an allocation example before growing a servicing workflow

- **Class and impact** — Feature opportunity, Medium benefit. A generic multi-bucket repayment allocation model might help arrears and credit products, though its complexity is material.
- **Confidence** — High for comparator documentation, medium for fit with this library.
- **Location and example** — `src/model.rs:183–199,370–383`, `GUIDE.md:791–859`. A partial payment is allocated across overdue fee, overdue interest, due principal and future instalments. [Fineract 1.15.0 Advanced payment allocation](https://fineract.apache.org/docs/1.15.0/)
- **Recommendation** — Model one reproducible product example, including a reversal and history reprocessing. Decide from that evidence whether the host or crate owns bucket allocation. Keep servicing permissions and durable accounting in host integrations.
- **Delivery** — Medium for a representative example, large for a generic stable facility. A new optional facility can preserve existing models if persistence is explicitly versioned.
- **Acceptance test** — Allocation ordering, residual amounts and reversals reconcile to an external posting ledger at each dated step.
