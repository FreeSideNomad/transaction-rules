# Live execution findings

## LIVE-001 · Frozen postings from two phases are both applied twice during replay

- **Class and impact** — Confirmed defect, High. A successful back-valuation can silently make a loan position disagree with stored postings in an accepted product.
- **Location and contract** — GUIDE.md:666–679. `src/live.rs:207–220` replays all roots for a date and transaction type. `src/live.rs:231–243,260,286–290` deduplicates within one timing invocation. `src/live.rs:488–495` loses phase and slot when grouping roots. `src/model.rs:727–738` counts scheduled transactions and allows scheduled-plus-instalment.
- **Expected and actual** — Jan 2 scheduled StartOfDay debit 7 and fixed EndOfDay instalment debit 5 both of type repay. The unchanged closed principal should stay -12 after rerunning with one unrelated credit to another position. Observed -24, successful Posted, and only the unrelated credit returned. Complete history contains both original entries.
- **Confidence and evidence** — High. The probe verifies original history, baseline principal, unrelated position and returned posting count before the invariant fails. The unrelated posting has no trigger. [Probe](evidence/review_operational_live.rs) and [log](evidence/run.log).
- **Recommendation** — Reject ambiguous products or refuse ambiguous historical replay atomically as a patch. Deduplicating the date/type alone can put the EOD amount ahead of external processing. A full fix preserves stable posting origin (schedule or instalment and phase) to replay the right rows in their original slots. Handle legacy histories through unambiguous inference or a typed refusal.
- **Delivery** — Small validation patch, medium schema and replay work. Users of the accepted combination may need a split transaction type or explicit migration.
- **Acceptance** — Run the attached probe and add a phase-sensitive external rule between the two frozen postings. Check state reconciles to stored ledger totals, and refusal is atomic if replay cannot place a posting.
