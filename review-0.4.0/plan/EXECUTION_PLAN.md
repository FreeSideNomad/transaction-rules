# Independent review of transaction-rules 0.4.0

Read the [original review prompt](REVIEW_PROMPT.md) for the full scope and scoring criteria.

**Goal** — Give the maintainer an evidence-based decision about which uses are ready today, what to fix first, and what should change before 1.0. Evaluate the library only. Leave implementation for a separate decision.

**Baseline** — Review commit `31fad1824c6033aa7c62bbf10bf4cf89acdb03b7` (v0.4.0). All paths below are relative to `review-0.4.0/` unless they refer to the Rust repository. This plan describes future work. It contains no review results.

## 1. Assign three reviewers and one coordinator

Use three independent reviewer sessions, A, B and C. The coordinator owns the baseline, shared checks, decisions and final publication. Each reviewer produces a separate evidence package per assignment. Reuse the same three sessions for follow-ups. No reviewer needs to spawn another agent.

| Stage | A · Financial behaviour | B · Design and usability | C · Operations and reliability | Coordinator |
|---|---|---|---|---|
| 0 · Prepare | | | | Pin source, create workspaces and inventory, run shared checks |
| 1 · Independent analysis | FIN · Money and solver | ARCH · Architecture | LIVE · Live execution | Record check results and map source coverage |
| 2 · Deeper analysis | CAL · Dates and ordering | API · Consumer experience | STATE · Persistence and recovery | Identify uncovered modules, tests and examples |
| 3 · Breadth | PROD · Product catalogue | COMP · Alternatives and strategy | TEST · Test quality | Check package completeness and prepare verification queue |
| 4 · Measurements | Prepare small hand-calculated cases | Check sources and migration examples | PERF · Benchmarks on a quiet machine | Pause other builds and record machine load |
| 5 · Independent verification | Verify C's packages | Verify A's packages | Verify B's packages | Merge candidates, arbitrate conflicts and rerun disputed cases |
| 6 · Publication | Check financial claims | Check API and citations | Check commands and reproducibility | Publish the eleven reports and final decisions |

Stages 1–3 are parallel work queues. Start the next assignment in a lane as soon as its package is saved. Keep other lanes' conclusions private until all independent drafts are frozen. Only stage 4 requires exclusive use of the benchmark machine. A and B may do reading and writing during timing. Resume builds after timing finishes. If C finishes early, it can prepare the benchmark scripts while the other lanes finish.

## 2. Prepare the baseline once

1. Verify that the tag resolves to the pinned commit. Record the SHA, working tree status, Cargo.lock digest, toolchain, OS, CPU, memory and UTC time in `baseline/ENVIRONMENT.md`. Report any difference between the checkout and the pinned release.
2. Create independent disposable source copies from the pinned commit, for example with `git archive <sha> | tar -x -C <existing-empty-directory>`. Keep them outside the user's working tree. Use a separate Cargo target directory per lane. Limit concurrent build jobs to available resources. Never clean, reset or overwrite the user's checkout.
3. Withhold `reports/`, `review-0.3.0/`, previous review conclusions, handovers and design proposals from the independent passes. Keep regression tests available. Give reviewers the repository documentation, including the changelog. Use prior reports only after verification to identify omissions and potential regressions. Recheck old claims against this release.
4. Build `baseline/COVERAGE.md` from the tracked file inventory. Assign a primary reader to each source module, integration test group, example and relevant configuration file. Record what was read, executed, sampled or skipped. ARCH owns unassigned source and manifest files, TEST owns unassigned tests and CI, PROD owns unassigned examples. Each reviewer reads the README, relevant guide sections and changelog.
5. Run the following once on a clean copy. Save each command, exit code, duration and full output separately under `baseline/logs/`. Continue independent checks after a failure. Distinguish environment failures from library failures. Use the CI warning settings where applicable. Do not update dependencies to obtain a pass.

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked --all-targets
cargo test --locked --doc
RUSTDOCFLAGS="-D warnings" cargo doc --locked --no-deps
cargo +1.85 check --locked
```

If the minimum toolchain or optional coverage tools are unavailable, record the gap. PERF owns the release benchmark commands. Reviewers run focused tests in their own copies. They can add isolated test files there and must export those files and replay instructions to their packages.

## 3. Dispatch the work

Use [the reviewer brief](REVIEWER_BRIEF.md) plus the assignment below. Give each reviewer its own absolute source and output paths. For independent sessions, send only the relevant assignments. A package lives at `work/<ID>/`. Its `REPORT.md` is a draft for the named final report. Copy [the package template](PACKAGE_TEMPLATE.md) into the package and follow its evidence format.

### A · Financial behaviour

**FIN → FINANCIAL_CORRECTNESS.md**  
Trace money from expression evaluation through postings, rounding and balance updates. Inspect `src/solver.rs`, `forecast.rs`, `expressions.rs`, `model.rs`, mortgage fixtures and payment studies. Check precision, midpoint ties for both signs, rate tiers, accrual versus capitalisation, negative rates, overpayments, early repayments, fixed slots, maturity and final adjustments. Identify the assumptions needed for a smallest-cent guarantee. Compare the solver with an independent bounded cent enumeration on small cases, including discontinuities and non-monotonic rules. Check the returned cent, the cent below, the full bounded range where feasible, and final adjustment separately. Record bounds and distinguish unsupported products from violated promises. Deliver `oracle/` with inputs, expected cash flows, calculations and replay instructions.

**CAL → FINANCIAL_CORRECTNESS.md, dates section**  
Trace `src/calendars.rs`, `dates.rs`, `plan.rs` and execution order in `forecast.rs` and `live.rs`. Check leap years, month ends, day-count assumptions, joint calendars, calendar precedence, adjusted dates crossing account boundaries, colliding due dates, horizon behaviour, dated rate changes and trigger order. Compare scheduled, effective and actual posting dates. Deliver `date-cases.csv` with hand-derived expected dates, observed dates, ordering and references. Separate business-calendar semantics from integration errors.

**PROD → PRODUCT_CAPABILITIES.md**  
Read every product blueprint in PRODUCTS.md and map it to executable examples. Cover deposits, current accounts, mortgages, loans, leases, revolving credit, cards, overdrafts, balloons, payment holidays, arrears, penalties, fees, restructuring, multi-currency and bonds. Add rows for requested categories absent from the catalogue. Deliver `products.csv` with use case, capability tested, evidence, missing behaviour, workaround and support level. Use fully supported, awkward configuration, custom extension, partial, unsupported or unverified. Explain what each example proves. Propose the smallest general-purpose additions that address several concrete gaps.

### B · Design and usability

**ARCH → ARCHITECTURE.md**  
Map the flow from AccountType to AccountTypeRuntime, account opening, compiled formulas, effective-dated rules, plans, execution and persistence. Read `src/lib.rs`, `runtime.rs`, `account.rs`, `rules.rs`, `namespaces.rs` and related modules. Inspect ownership, cloning, duplication, invalid states, dependency boundaries and error paths. Deliver `flow.md` with a diagram and a source-backed responsibility map. Compare the current design with a simpler alternative, what should remain unchanged, migration cost and evidence that would justify a rewrite. Leave quantitative performance claims to PERF.

**API → API_DESIGN.md**  
Use the library as an external Rust consumer. Provide current and proposed examples for opening savings, solving a mortgage, posting live, early repayment and recalculation, rate changes, attaching a rule, projection, and save/restore. Deliver `consumer/` with compile-checked current examples and run instructions. Label hypothetical signatures clearly. Review discoverability, naming, boilerplate, JSON ergonomics, errors, documentation, extension hooks, the unified 0.4 API and migration from 0.3. Identify operations where shared signatures hide different behaviour.

**COMP → COMPETITIVE_ANALYSIS.md**  
Choose at least three relevant open-source comparators spanning calculation, lending and broader banking systems. Explain why each is comparable and where its scope differs. Verify capabilities using primary documentation or source, with version, date, direct URL and specific claim in `sources.csv`. Mark unknowns explicitly. Compare concrete end-to-end tasks, integration burden, auditability and extension mechanisms. Recommend a scope for the crate, ideas worth borrowing and features to keep outside it. If research access fails, record which claims remain unverified.

### C · Operations and reliability

**LIVE → PRODUCTION_READINESS.md, execution section**  
Inspect `src/live.rs`, `diff.rs`, `forecast.rs` and live, pending, instalment and back-valuation tests. Exercise the same dated inputs by direct forecast, daily live progression and projection from an intermediate day. Align processing cutoffs before comparing. Include rejected changes, frozen history, back-valued corrections, stale pending work, duplicate submissions and a retry after failure. Deliver `traces/` with dated inputs, position and posting comparisons, expected differences and the first unexplained divergence. Separate engine obligations from those of callers and the ledger.

**STATE → PRODUCTION_READINESS.md, persistence section**  
Trace `src/state.rs`, account serialization, rule versions, calendar and product compatibility, pending operations and recovery. Compare uninterrupted execution with save/reopen at significant boundaries using full and compact state. Check documented 0.3 migration behaviour, invalid snapshots, changed terms, untaken postings, replay and failure atomicity. Deliver `recovery.csv` with checkpoints, inputs, expected acceptance or rejection, observed results and evidence. Include an integration responsibility table covering durable commits, concurrency, idempotency and audit records.

**TEST → TESTING.md**  
Inspect the test inventory, fixtures, CI gates, property tests, mutation configuration and shared logs. Map financial guarantees to independent assertions. Identify shared assumptions, weak reference data, missing failure paths, invalid configurations, precision extremes and resource limits. Deliver `invariants.csv` with existing coverage, independence, blind spots and proposed regression cases. Supply executable focused probes for the highest-risk gaps. Do not infer actual coverage from the CI threshold.

**PERF → PERFORMANCE.md**  
Run the existing release examples `bench_mortgage`, `bench_live` and `bench_schedule` with `cargo run --locked --release --example <name>`. Warm builds first. Document workload sizes, internal iterations, repeated samples, median and spread. Preserve `samples.csv`, raw logs and any small harnesses. Vary horizon, history size or account count where feasible. Examine solving, repeated projections, rule compilation, allocations, cloning and back-valuation. Verify equivalent outputs before comparing timings. Distinguish measured costs from hypotheses. Evaluate event-driven execution, cached schedules and incremental calculation against financial semantics. Avoid projecting portfolio throughput from a single mortgage timing.

## 4. Verify and reconcile

Freeze each original package before sharing it. Reviewers write to `verification/<package-ID>.md` and leave the original evidence intact.

- A checks LIVE, STATE, TEST and PERF. B checks FIN, CAL and PROD. C checks ARCH, API and COMP.
- For every proposed Critical or High defect, reproduce the failure on the pinned clean source with the supplied probe. Check the expected result against the contract or an independent calculation. For other packages, independently check at least the most consequential claim and one counterexample or limitation.
- Record each checked ID, command or source, result, competing explanation, verdict and evidence path. Use confirmed, contradicted, inconclusive or out of scope. Include failed reproduction attempts.
- The coordinator maintains `FINDINGS.md` as the canonical register. Group by root cause, assign stable IDs such as TR-001 and retain all originating IDs. Preserve related symptoms and distinct financial consequences. Keep severity separate from confidence. Never turn a disputed claim into a confirmed defect by vote.
- Resolve conflicts with a minimal discriminating test or a precise contract reference. If still unresolved, state the open question, consequence, and test needed to decide. Publish unsupported concerns only as hypotheses. Check earlier reviews for missed issues at this point.
- Keep a trace from each material recommendation through its finding or opportunity ID to source, evidence, verification and acceptance test. A clean result is valid. No finding quotas.

## 5. Assemble the eleven deliverables

The coordinator edits the drafts into one consistent set of reports. Write the executive summary last. Store all eleven files at the review root and use relative links to evidence so the directory is portable.

| Final file | Primary input | Editorial decision |
|---|---|---|
| FINANCIAL_CORRECTNESS.md | FIN + CAL, checked against LIVE | State which guarantees hold and under what assumptions |
| ARCHITECTURE.md | ARCH + measured PERF results | Identify useful boundaries and simplifications |
| API_DESIGN.md | API + STATE migration evidence | Separate compatible changes from breaking ones |
| PRODUCT_CAPABILITIES.md | PROD + FIN limitations | State tested scope for each product |
| PRODUCTION_READINESS.md | LIVE + STATE + FIN | Give use-specific readiness and host responsibilities |
| PERFORMANCE.md | PERF + baseline environment | Present reproducible measurements and limits |
| TESTING.md | TEST + baseline + exported probes | Identify independent evidence and remaining gaps |
| COMPETITIVE_ANALYSIS.md | COMP + PROD + API | Recommend scope with attributable comparisons |
| FINDINGS.md | All ten packages + verification | Maintain one entry per underlying issue or opportunity |
| ROADMAP.md | Canonical register + dependencies | Prioritise by impact, effort, risk and compatibility |
| EXECUTIVE_SUMMARY.md | All ten other reports | Make the adoption decision and rank the top five actions |

### Scoring and release decisions

Score each dimension from 1 to 10. FIN owns financial correctness and mathematical robustness. ARCH owns architecture, Rust idiomaticity, extensibility and maintainability. API owns public API design, developer experience and documentation. PROD owns domain modelling and product modelling flexibility. LIVE owns live account processing. STATE owns persistence and compatibility. TEST owns reliability and error handling, and testing quality. PERF owns performance. The coordinator owns production readiness and overall quality. CAL and COMP supply supporting evidence. Give every score an explanation, evidence links and confidence. Use unassessed if evidence is inadequate. Do not let a numerical average hide a material financial defect.

Organise ROADMAP.md into 0.4.x fixes, 0.5.0 design and API work, subsequent product capabilities and explicit 1.0 acceptance criteria. Include effort, dependencies, compatibility, risk, acceptance tests and a list of things to simplify, remove or avoid. Link each item to evidence.

Answer all ten questions in EXECUTIVE_SUMMARY.md.

1. For which uses would you adopt it at a financial institution, and under what conditions?
2. What is the most serious defect or risk?
3. What is the biggest architectural weakness?
4. Which existing decision is most valuable?
5. Which five improvements have the highest value, in order?
6. What should be simplified or removed?
7. What would change without backward compatibility constraints?
8. What would make the library exceptional?
9. What prevents 1.0?
10. What should the maintainer do next?

### Publication checks

Confirm all ten packages and their verification notes exist or explicitly account for gaps. Check the eleven report paths, eighteen score rows including overall, evidence links, source line references, eight API scenarios, matrix coverage, replay instructions and raw benchmark data. Reconcile numbers and severity labels across reports. Confirm no production source or user files changed. Disclose skipped checks, unverified claims and unresolved disagreements.
