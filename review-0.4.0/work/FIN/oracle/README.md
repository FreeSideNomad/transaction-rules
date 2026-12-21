# Independent expected results

| Case | Inputs and arithmetic | Expected |
|---|---|---|
| Flat loan | `1001 − 3c` in integer cents for three payments. Enumerate cents 0 through 1001 inclusive | Total scheduled 3.34 each would exceed the advance by 0.01. Final at 3.33 leaves exact zero |
| Threshold rebate | `1000 − c − 800` cents when `200 ≤ c < 300`, otherwise `1000 − c`. Enumerate 0 through 1100 inclusive | Earliest feasible payment 2.00. A distinct feasible interval begins at 10.00 |
| Fixed residual | `10.001 − 10.00 = 0.001` with a fixed single payment | Exact mode should reject because no mutable payment can absorb the residual |
| Double debit | `10.02 − 2(2.51) − 2(2.50) = 0` | 2.51 regular and 2.50 final are representable. Changing the last amount by 0.02 changes the balance by 0.04 |
| Signed midpoints | Halfway 2.005 is closer under ties-to-even to 2.00. Halfway 2.015 chooses 2.02. Negation preserves the rule | Trigger sees the rounded amounts including negative values |
| Two rate bands | Five units at 1% plus five at 3% are 0.05 + 0.15. Previous tier owns exactly 100 under the documented model | 0.20 in fees on 95–105. New table on leap day applies −2% to a positive balance |
| Leap-day accrual | Feb 28 balance after early repayment is 32,850. Divide by 365 to get 90; multiply by 5% and −2% over two days | 4.50 then −1.80; Mar 1 capitalised principal 32,852.70 |

[Probe source](review_fin_oracle.rs) and [replay instructions](../evidence/REPLAY.md).
