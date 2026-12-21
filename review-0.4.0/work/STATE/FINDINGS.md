# Persistence findings

## STATE-001 · Compatible versions can reinterpret ordinal fields

- **Class and impact** — Potential risk, High if a host lists a genuinely incompatible product version. Explicit compatibility is an administrative assertion. The engine cannot infer a correct mapping.
- **Confidence and evidence** — High. An old state with balance 100 refused on a strict version 2 load. After explicitly allowing version 1, loading the reordered positions resulted in balance 0 and reserve 100. [Probe](evidence/review_operational_state.rs) and [run](evidence/run.log).
- **Location** — `src/state.rs:394–425` bypasses shape validation for listed versions and checks widths. `src/account.rs:1050–1065` binds stored arrays without mapping. GUIDE.md:601–614 could define which ordinal semantics the caller guarantees more clearly.
- **Recommendation and effort** — Add a clear compatibility contract and a migration example in a patch. Separate permitted formula changes from structural migration. Require a mapping or validated old shape when positions, dates or transaction kinds reorder. A simple shape guard would reject some existing declared upgrades. Mapping positions, properties, transaction indices and snapshots together takes moderate effort.
- **Acceptance** — Equal-length reorder preserves named values and provenance via an explicit map, or is refused. Same-order rule revisions continue to load.

## STATE-002 · A missing snapshot defers a storage error until replay

- **Class and impact** — Potential risk, Medium. A corrupted or partially persisted checkpoint may appear to recover but fail to provide its configured back-value window.
- **Confidence and evidence** — High on behaviour. A synthetic state missing one required snapshot loaded, then returned a missing-snapshot error before mutation. [Run](evidence/run.log).
- **Location** — `src/state.rs:440,482–507` and `src/live.rs:561–566`. Current validation checks ordering, date and layout for rows present.
- **Recommendation and effort** — Document replay-window readiness. Consider an explicit deep check or strict loader option, especially for integrations that require a complete back-value window. A widened window may validly lack older snapshots, so include version migration policy. Small to moderate effort.
- **Acceptance** — Deep validation reports missing replay dates. Current supported checkpoints and same-runtime back-value recovery continue to work.
