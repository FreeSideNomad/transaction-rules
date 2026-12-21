# Architecture

**Coordinator note.** [Verification](verification/ARCH.md) confirms ARCH-001 and ARCH-002 by replay, and confirms the source structure behind ARCH-003 and ARCH-004. Register mapping: ARCH-001 and ARCH-002 → [TR-006](FINDINGS.md#tr-006), ARCH-003 → [TR-105](FINDINGS.md#tr-105), ARCH-004 → [TR-106](FINDINGS.md#tr-106). The primary contract for ARCH-001 is the field documentation for `validations` and `constraints` (`src/model.rs:197,420`), not the weaker guide sentence. Forecast output is serialised, so internal postings are also "stored", contrary to `src/model.rs:194`.

The [measured performance](PERFORMANCE.md) shows no case where the duplicated forecast and live loops cost noticeable time. Merging them is justified by correctness and drift, not speed.

[ARCH evidence](work/ARCH/REPORT.md) · [Canonical findings](FINDINGS.md)

Reviewed transaction-rules 0.4.0 at `31fad1824c6033aa7c62bbf10bf4cf89acdb03b7`. The review followed product configuration, compilation, effective-dated rules, runtime ownership, execution, expressions, projection, solving and persistence. See the [source map](work/ARCH/flow.md) and [replay notes](work/ARCH/evidence/REPLAY.md).

## Preserve the compiler and account boundaries

A product is editable data. Runtime construction validates role names, trigger graphs, kinds and calendar registrations, and compiles formulas before creating an indexed plan. The runtime shares its product plan via `Arc` when accounts have no rule or dated-date variants. These boundaries let a maintainer inspect and verify a product separately from live state. Keep indexed execution internally and preserve the distinct forecast and live values at the public API. The forecast type avoids exposing replay and day-end controls, while live-only APIs can enforce posting and date requirements. The common solver consumes a projection and copies back slot changes on success, preserving a single payment algorithm. See `src/runtime.rs:374–405`, `src/plan.rs:368–377`, and `src/runtime.rs:100–117`.

The main simplification is to centralise economic posting decisions and make each execution mode's input and output policy explicit. `forecast.rs` and `live.rs` share position updates, rounding and compiled plan entries. Each implements trigger traversal, scheduled execution, instalment placement and external-input handling separately. Replay's frozen-history substitution, audit metadata and rollback are legitimate live responsibilities. A second implementation of ordinary trigger and posting decisions creates work whenever semantics change.

| Claim | Expected behaviour and basis | Observed behaviour | Evidence | Confidence | Finding |
|---|---|---|---|---|---|
| Forecast input assumes acceptance | The guide promises matching outcomes with equivalent external inputs and separately describes validation for live posts | A withdrawal of 1 from zero is rejected live and changes the forecast balance to −1. Existing equivalence tests feed only accepted inputs | `GUIDE.md:653–659`, `tests/live_equivalence.rs:59–63`, [probe](work/ARCH/evidence/review_arch_behavior.rs) | High for behaviour and test scope | ARCH-001 |
| Internal posting output differs | Transaction type describes internal postings as never returned | A scheduled internal flag is visible through forecast transactions. Live queue is empty and balances agree | `src/model.rs:194–196`, `src/forecast.rs:70–78`, `src/live.rs:151–170`, [probe](work/ARCH/evidence/review_arch_behavior.rs) | High | ARCH-002 |
| Transaction and evaluation state are intertwined | Compiled expression context needs value date, amount and account reads | The account carries a mutable frame and tracks whether transactions were read. Custom host input changes also require caller-managed pending invalidation | `src/account.rs:179–187,375–378,430–447`, `GUIDE.md:692–697` | High | ARCH-003 |
| Product DTO permits invalid combinations | Serde and Rust callers need an editable authoring model | Independent `frozen` and `internal` flags admit an invalid combination and runtime construction catches it | `src/model.rs:183–199,715–725` | High | ARCH-004 |

To challenge the central conclusion, inspect the seeded existing equivalence test. It compares non-internal postings in date order and ending positions across accepted inputs, including low-balance and fee scenarios. That is meaningful evidence for the shared economic core. It excludes the two differences observed by the new probes by construction. Forecast use with preaccepted inputs and internal diagnostics is a plausible intended capability. Caller-facing documentation and naming should establish the policy before common implementation changes.

## An incremental redesign

1. Document the forecast admission contract. If forecasts serve both preaccepted replays and what-if applications that need live eligibility checks, provide an explicit mode and define rejection handling. Pin regression cases for raw inputs, accepted inputs and diagnostic output.
2. Extract the ordinary posting executor and day phase ordering only after documenting those differences. Give the executor a compiled posting and an explicit evaluation context. A sink controls forecast trace versus live metadata. Keep undo, snapshots, durable state, calendar policy and frozen-history replay at their existing boundaries. Use accepted-stream parity tests throughout the refactor.
3. Introduce a session-scoped expression context behind compatibility adapters. A future extension API can receive a read-only account view and immutable evaluation inputs. Preserve shared compiled formulas. Measure effect and confirm pending and replay semantics before changing publicly exposed context types.
4. Resolve typed internal slot IDs and valid posting kinds while compiling, leaving the serde authoring surface intact. Consider public typed identifiers once callers have concrete needs for migration and stable posting identities.

A wholesale rewrite would discard useful compiler checks, obscure replay guarantees and require repeating a large financial regression matrix. Consider one only if shared-executor extraction exposes incompatible state contracts or tests show the current architecture cannot provide required equivalence with explicit mode policy. Current code review does not establish such a need.

| Dimension | Score / 10 | Rationale | Confidence |
|---|---|---|---|
| Architecture | 7 | Strong product/runtime/open-state boundaries. Parallel execution logic and mode policy drift have observable effects | High |
| Rust idiomaticity | 8 | Read-only access to account state with private implementation fields, central `Result` errors, and shared immutable plans. Expression framing and snapshot typing merit cleanup | Medium-high |
| Extensibility | 7 | Functions, namespaces, rate methods and account rules cover substantial variation. Context and host dependencies affect reproducibility | High |
| Maintainability | 7 | A useful module breakdown and indexed compiled execution coexist with a large runtime facade and independently implemented transaction sequences | Medium-high |
