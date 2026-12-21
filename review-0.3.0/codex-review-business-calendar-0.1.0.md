# Business-calendar 0.1.0 independent review

**Local review passed** at `17cc550`. Repository creation and release checks remain in Phase 3.

## Findings

- Fixed a Rust 1.85 build failure in `src/calculation.rs`. The checkout at `3293e69` used let chains in Modified Following. The replacement compares both year and month and keeps the lookup for a preceding day lazy. Rust 1.85 checks passed with both feature sets.
- `Calendar::is_business_day` now scans the holiday list as requested. For repeated queries, `Calendar::to_index` normalizes the holidays and uses binary search. Dynamic indexes still scan dates when looking for an open neighbor. A predicate with no open dates can require traversing the civil-date range. The disjoint-calendar integration tests exercise the resulting checked errors.
- Dynamic indexes fingerprint opaque calculators by count. Two different predicates with the same number of opaque members therefore have the same fingerprint. Tests cover the distinction between known fingerprints and opaque members. The transaction-rules guide explains that custom calculators must supply a definition fingerprint to detect configuration changes on restore.
- Direct Serde derives preserve the JSON shape, including the omitted default weekend and validation of explicit masks. The existing Serde tests passed unchanged.

## Verification

- Formatting, Clippy for default and all features, warnings-as-errors rustdoc, default and all-features tests, and standalone doctests passed. The all-features suite passed 42 unit and integration tests and 3 doctests.
- All-features line coverage was **98.22%**. Dependency checks passed. Cargo Deny reported an unused `Zlib` allowance.
- Full all-features mutation testing reported **183 caught, 21 unviable, 0 missed, 0 timed out**.
- An independent executable probe enumerated all 256 mask values and verified construction and Serde rejection of invalid masks. It ran **255,270** checks comparing concrete calendars with weekly and dynamic indexes and **254,282** inverse-range checks across the date limits, year zero, and century leap years. It also checked inverse-range membership across a continuous 12-year closure.
- The 38-country fixtures exercised holiday intersections and calendar conventions. They are test data for the reference scenarios.
