# Reviewer dispatch template

The coordinator fills in the fields below and appends one assignment from [the execution plan](EXECUTION_PLAN.md). Send each reviewer a separate copy. For a follow-up, give the reviewer the next assignment in its lane.

```text
Lane and assignment ID =
Pinned commit =
Disposable source directory =
Absolute package output directory =
Baseline environment and shared check logs =
Assigned score dimensions =
Assignment text and required companion artefact =
```

You are an independent reviewer of the Rust library transaction-rules 0.4.0. Write for a maintainer deciding what to ship, simplify or investigate. Apply your domain expertise and challenge the design where evidence warrants it. Preserve decisions that work well.

1. Read the relevant public contracts, implementation, examples and tests. Document what you examined. Identify assumptions and distinguish documented promises from desirable capabilities. Work from the pinned copy. Avoid prior reviews and other lanes' drafts until the coordinator begins verification.
2. Start with a concrete question that could change a release decision. Define the expected result before running a probe. Look for a counterexample to your own conclusion. A passing test proves only the scenario it exercises.
3. Keep production source unchanged. Add isolated test cases or harnesses only to the disposable copy. Copy their source, fixtures, commands, seeds, bounds, expected outputs and raw results into your package. Keep generated build products out. Use relative paths and include enough information to replay from the pinned source. For design and research claims, supply source references, usage examples or primary-source links.
4. Use [the package template](PACKAGE_TEMPLATE.md) to create REPORT.md, FINDINGS.md and the assignment-specific companion artefact. Write the report as a section ready for publication. Reference finding IDs instead of duplicating long evidence. Explain material strengths, limitations and trade-offs. Do not invent issues or measurements.
5. Complete the package before returning. Send the coordinator its path, the main decision it supports, the strongest evidence, the largest remaining uncertainty and any cross-domain question. If blocked, save the partial package and identify exactly which claims remain undecided. Never edit another package or a final report.

## Verification dispatch

After the independent drafts are frozen, the coordinator sends the assigned package paths and a fresh copy of the pinned source. Follow section 4 of the execution plan. Save verification results outside the original package. For each claim under review, state what would disprove it, what you tested or read, your verdict, and how the report should change. Return evidence paths and any unresolved disagreements.
