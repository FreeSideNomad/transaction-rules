# Review package template

Create the following structure under `work/<ID>/`. Substitute the actual companion artefact named in the assignment.

```text
REPORT.md
FINDINGS.md
<assignment-specific artefact>
evidence/
  REPLAY.md
  <raw logs, fixtures, source excerpts or focused probes>
```

## REPORT.md

- **Assignment, commit and scope** — List contracts, source modules, documentation, tests, examples and exclusions.
- **Decision** — Give the most important conclusion and the conditions under which it applies.
- **Evidence table** — Use one row per material claim.

| Claim | Expected behaviour and basis | Observed behaviour | Source or evidence | Confidence | Finding ID if any |
|---|---|---|---|---|---|

- **What works well** — Describe important strengths and how they were verified.
- **Limitations and alternatives** — Distinguish design trade-offs, missing functionality, confirmed defects and open questions. Include at least one attempt to disprove the main conclusion.
- **Recommendations** — Rank by impact and link to local IDs. State what to preserve or avoid.
- **Scores** — Include only assigned dimensions. Give a rationale, evidence path and confidence for each.

| Dimension | Score / 10 | Why | Evidence | Confidence and gaps |
|---|---|---|---|---|

Use 10 for reference quality, 9 for excellent with minor improvements, 8 for strong with identifiable limitations, 7 for good with meaningful gaps, 6 for competent with significant weaknesses, 5 for substantial improvement needed and below 5 for fundamental concerns. Write unassessed when necessary.

## FINDINGS.md

Repeat this block for each issue or opportunity. When none were found, say what was checked and where uncertainty remains.

### <ID>-001 · <concrete title>

- **Class** — Confirmed defect / potential risk / design preference / feature opportunity.
- **Category and impact** — Critical / High / Medium / Low, with affected users and consequence. For an opportunity, rate potential benefit separately from defect severity.
- **Confidence** — High / Medium / Low and why.
- **Contract and location** — Pinned file paths and line ranges, relevant documentation, scenario and preconditions.
- **Expected and actual** — Include specific dates, amounts or API behaviour if relevant. State how the expected result was derived.
- **Evidence** — Relative link, exact reproduction command or concrete example. Include competing explanations and negative results.
- **Recommendation and alternatives** — Explain the smallest useful change and its trade-offs.
- **Delivery** — Effort estimate and assumptions, implementation risk, dependencies, API and saved-data compatibility.
- **Acceptance test** — A measurable condition for closing the finding.

Use Critical for demonstrated severe outcomes such as silent material balance corruption in ordinary supported use, High for consequential failures in supported scenarios, Medium for bounded impact with a viable workaround, and Low for minor friction. Explain the actual impact in each case. Rate uncertainty separately.

## evidence/REPLAY.md

Record commit, prerequisites, test file placement, exact commands, working directory, seeds, expected observations, actual results, exit statuses, raw evidence paths and any skipped checks. For research, record the claim, primary source URL, version or access date, relevant section and limits of the comparison. For design analysis, show a concrete consumer scenario and trace the relevant source path.

## Handoff to coordinator

Give the package path, readiness for verification, key decision, most consequential local IDs, replay instructions, unverified claims and questions for another lane. Keep the original package unchanged after handoff.
