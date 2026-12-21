# API findings

## API-001 · Projection permits changes to displayed historical instalments

- **Class and impact** — Potential risk, Medium. A scenario display or projection snapshot can carry a modified historical payment even though its opening position still incorporates the original payment.
- **Confidence** — High for behaviour. The current rustdoc only states the explicit date restriction for live accounts, so the best immediate classification is a semantic gap.
- **Contract and location** — `GUIDE.md:797–815`, `src/runtime.rs:127–138,189–207,1110–1142`, `src/account.rs:912–925,1108–1129`.
- **Expected and actual** — A historical slot of 2,761.69 in a live mortgage cannot be changed. A projection from the same account accepted a replacement of 1 for that slot and reported 1. Live slots stayed intact.
- **Evidence** — [Consumer probe A](consumer/review_api_consumer.rs), [stdout](evidence/consumer.log).
- **Recommendation** — Enforce the projection open-day boundary consistently for fix and unfix, or explicitly label historical slot overlays and their disconnect from resumed positions. Guarding could change callers that intentionally use overlays.
- **Delivery** — Small patch and tests, no schema change. Assess projection snapshot expectations.
- **Acceptance test** — Fix and unfix preserve historical projections and reject past or same-day edits while preserving future edits.

## API-002 · Forecast date bucket silently overrides transaction value date

- **Class and impact** — Potential risk, Medium. A misbucketed transaction may change previous-day balances and accruals without an error.
- **Confidence** — High for observed behaviour. The docs suggest `group_by_date`; precedence for conflicting input is not stated.
- **Contract and location** — `src/model.rs:617–626`, `src/runtime.rs:1030–1045`, `src/forecast.rs:132–144,156–174`.
- **Expected and actual** — A deposit whose value date is Jan 2, inserted under Jan 1, is recorded Jan 1 and included in a forecast to Jan 1.
- **Evidence** — [Consumer probe B](consumer/review_api_consumer.rs), [stdout](evidence/consumer.log).
- **Recommendation** — Check every in-scope bucket against its inputs before reset and use structured date diagnostics. Provide an additive entry point accepting dated transactions and grouping them once. Alternatively document and strongly type an explicit date override operation.
- **Delivery** — Small for check and regression coverage, medium for entry point and migration. Existing mismatched inputs would start erroring.
- **Acceptance test** — Wrongly bucketed input produces a precise date error and leaves the account as it was. Multiple correctly dated same-day inputs retain order.

## API-003 · Executable and unopened snapshots share a forecast type

- **Class and impact** — Design preference, Medium benefit. Omitting one method after loading leads to delayed runtime errors.
- **Confidence** — High. This is documented and the distinct compact live state already shows an alternate design.
- **Contract and location** — `src/account.rs:192–218`, `src/runtime.rs:534–564,1011–1020`.
- **Evidence** — [Consumer probe C](consumer/review_api_consumer.rs) manually decodes a forecast and gets an account mismatch on access until `reopen`.
- **Recommendation** — Add a distinct forecast snapshot DTO and typed restore path. Continue supporting current serde while gathering migration evidence.
- **Delivery** — Medium. Directly restricting existing serde would be breaking. Version the snapshot representation and test current JSON.
- **Acceptance test** — Public cookbook exercises a typed restore with no intermediate executable-looking account.

## API-004 · Product configuration errors often lack an editable field path

- **Class and impact** — Design preference, Medium benefit. A product owner needs rule name, field and expression or type error.
- **Confidence** — High for public representation and compilation paths.
- **Location** — `src/error.rs:27–42`, `src/expressions.rs:35–41`, `src/model.rs:533–553`, `GUIDE.md:555–581`.
- **Evidence** — Formula discovery iterates over raw source strings. Compiler failure contains the offending text but lacks the field path or transaction instance, and generic configuration categories carry messages alone.
- **Recommendation** — Carry source metadata in the product configuration validation path, with a method for structured field-level diagnostics. Start with one compile error per invalid product rather than adding an error collector prematurely.
- **Delivery** — Medium. An additive diagnostic wrapper avoids changing existing error variant payloads and JSON.
- **Acceptance test** — Invalid scheduled, triggered and rule formulas produce independently identifiable paths and retain diagnostic spans where available.
