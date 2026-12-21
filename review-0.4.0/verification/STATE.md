# Independent verification of STATE

Verifier A. I replayed both supplied probes on a fresh `git archive` of `31fad1824c6033aa7c62bbf10bf4cf89acdb03b7`. All tests passed: 3/3 state and 1/1 legacy config. [State output](evidence/a/review_operational_state.log) and [legacy config output](evidence/a/review_legacy_config.log).

```sh
cargo test --locked -j 3 --test review_operational_state -- --nocapture   # exit 0
cargo test --locked -j 3 --test review_legacy_config -- --nocapture       # exit 0 (fixture copied to tests/review_mortgage_032.json)
```

| ID | Independent check | Verdict and report consequence |
|---|---|---|
| STATE-001 | Reproduced: v1 state with balance 100 loads under compatible v2 with balance 0 and reserve 100. A strict v2 load is refused. In `src/state.rs:399–425`, a listed version skips both the version and the shape-hash check, leaving only length checks. `AccountState.positions` is a bare `Vec<Decimal>` with no names, so the engine cannot remap. **Contract reading:** GUIDE.md:698–704 lists *order* as part of shape and then says "a product that changed shape must list the old version in `compatible_versions`". GUIDE.md:611–614 and the `load_state` rustdoc (`src/runtime.rs:664`) never say that listed versions must keep ordinal layout. The docs therefore direct a host to do exactly what the probe does | **Confirmed. Reclassify from "potential risk / host responsibility" to a documented-contract defect.** The engine follows the docs' instructions and silently misstates balances. Severity: **Medium** as the default (precondition: a product owner reorders same-length fields *and* declares compatibility), with High impact where it occurs. Minimum fix is a doc statement that compatible versions must preserve ordinal layout. Better fix: persist field names, or refuse an equal-length reorder when names are known |
| STATE-002 | Reproduced: a state missing an in-window snapshot loads, and `post_back_valued` to that date refuses with state unchanged. `check_snapshots` (`src/state.rs:482–507`) validates length, ordering and the open-day bound only. `replay_snapshot` (`src/live.rs:561–566`) fails lazily. **Limitation found:** the failure fires only for a back-value to the *exact* missing date. The error kind is `InvalidParams`, which points to caller input rather than corrupt storage | **Confirmed, recommend Low** (was Medium). Refusal is atomic and causes no financial misstatement. The impact is an operational surprise and a misleading error kind. Suggest `AccountMismatch` or a dedicated variant, plus an optional deep check |
| Legacy config (report text) | The v0.3.2 mortgage JSON is rejected at `NoAdjustment` and compiles after rewriting it to `AnyDay` | Confirmed as stated. Saved-state migration remains unverified, as the report says |

Disagreement with the package: severity only. STATE-001 Medium (and reclassified as a doc-contract defect, not purely host-owned). STATE-002 Low.
