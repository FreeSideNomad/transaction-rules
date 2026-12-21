# Architecture findings

## ARCH-001 · Equivalent raw inputs can give different live and forecast balances

- **Class and impact** — Potential risk, Medium. A forecast fed proposed payments may count funds a live account would reject. Existing preaccepted-stream use remains meaningful.
- **Confidence** — High for observation; intended meaning of the broad equivalence statement needs clarification.
- **Contract and location** — Guide lines 653–659 and model lines 197–199 and 420–422; live implements admission in `src/live.rs:411–439`, while `src/forecast.rs:132–144` applies each listed input directly.
- **Expected and actual** — Live-equivalence language suggests equal balances when started from zero with the same dated withdrawal of 1. Live rejects; forecast ends at −1. Equivalence tests put only accepted inputs into their forecast streams.
- **Evidence** — `forecast_assumes_authorized_external_inputs` in the [probe](evidence/review_arch_behavior.rs) and [test output](evidence/probe.log).
- **Recommendation** — Document a preaccepted-stream invariant and offer a validated scenario flow if needed. Changing current behaviour could break intentional hypothetical scenarios.
- **Delivery** — Documentation and tests small, opt-in API and executor work medium with no state format changes.
- **Acceptance test** — Published contract and two explicit scenarios for accepted replay and raw matching admission.

## ARCH-002 · Internal postings appear in forecast output

- **Class and impact** — Confirmed documentation/behaviour mismatch, Low. A consumer producing a forecast statement can include hidden bookkeeping entries.
- **Confidence** — High.
- **Contract and location** — `src/model.rs:194–196` describes internal types as never returned, stored or adjusted. `src/forecast.rs:61–87` always records, while `src/live.rs:151–170` filters.
- **Expected and actual** — Scheduling an internal `set_flag` leaves the same balance in both modes. Forecast returns one posting; live returns zero. An existing equivalence test explicitly filters forecast internal postings (`tests/live_equivalence.rs:79–86`), suggesting long-standing behaviour.
- **Evidence** — `forecast_returns_internal_scheduled_postings` in the [probe](evidence/review_arch_behavior.rs).
- **Recommendation** — Explain current diagnostic semantics and offer an explicit ledger-shaped output. A blanket change to existing traces can affect custom formula readers.
- **Delivery** — Small for docs; small-to-medium for additive filter and regression tests. Keep diagnostic depth and internal balance updates.
- **Acceptance test** — Example verifies internal records appear only in the documented trace view with unchanged balances and downstream trigger order.

## ARCH-003 · Expression framing ties evaluation inputs to mutable account internals

- **Class and impact** — Design preference, Medium benefit. Explicit evaluation context eases reasoning about custom functions, retries and opening/reopening.
- **Confidence** — High for structure. Improvement effort depends on how many custom callbacks use the context.
- **Location** — `src/account.rs:179–189,375–378,430–447`, `src/expressions.rs:53–80`, `src/namespaces.rs:48–69`, `GUIDE.md:692–697`.
- **Evidence** — The engine passes dates and triggering amounts by mutating `Cell<Frame>` on the shared account, and pending correctness already gives host callbacks special treatment. Current design keeps compiled closures reusable and does support bound account inputs.
- **Recommendation** — Prototype an internal context with a date, triggering amount, account view and explicit observed-input boundary. Keep public callback adapters until a planned migration.
- **Delivery** — Medium-to-large with extension ecosystem impact. Internal proof of concept can avoid public and saved format changes.
- **Acceptance test** — Legacy callback and new context produce the same cash flows, with repeated evaluate/post and pending refresh scenarios documenting context lifetime.

## ARCH-004 · Compiled slot identity and transaction kind can encode more invariants

- **Class and impact** — Design preference, Low benefit until additional slot kinds or product evolution are demanded.
- **Confidence** — High for source structure.
- **Location** — `src/model.rs:183–199,386–423,593–614,715–725`, `src/plan.rs:132–153,832–889`.
- **Evidence** — Authoring DTOs contain string names and independently set flags. Compiled plans use numeric indices in distinct vectors. Runtime construction already catches forbidden flag combinations.
- **Recommendation** — Use typed private slot IDs and a validated posting kind at the compile boundary incrementally. Retain string-based DTOs and existing persistence unless versioned migration benefits justify changes.
- **Delivery** — Medium, isolated internal changes feasible. Altering public posting identifiers needs compatibility work.
- **Acceptance test** — Compile rejects invalid combinations and maps every public transaction in a round trip to the same name and amount.
