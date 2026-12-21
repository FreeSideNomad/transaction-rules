# Possible call sites

These sketches use additive methods and helper types that are absent in v0.4.0. The checked alternatives live in [review_api_consumer.rs](review_api_consumer.rs).

```rust
// 1. Open an account from a validated config with field-level errors.
let savings = AccountTypeRuntime::from_product_json(savings_json)?;
let mut saver = savings.open_live(OpenParams::new(open_day))?;

// 2. Solve with an explicit final-payment policy.
let mut loan = mortgage.open(params.clone())?;
let solve = SolveOptions::new().final_payment(FinalPayment::AdjustToZero);
let original = mortgage.solve_payment(&mut loan, solve)?;

// 3. Treat rejection as a business outcome and pair postings with state in the host.
match savings.post(&mut saver, &deposit)? {
    PostOutcome::Posted => {
        let postings = savings.take_postings(&mut saver)?;
        store.commit(savings.save_state(&saver)?, postings)?;
    }
    PostOutcome::Rejected { rule, reason } => return reject(rule, reason),
}

// 4. Re-solve after an accepted prepayment. Host commits state and postings together.
match mortgage.post(&mut live_loan, &prepayment)? {
    PostOutcome::Posted => {
        let new_payment = mortgage.solve_payment(&mut live_loan, solve)?;
        let postings = mortgage.take_postings(&mut live_loan)?;
        store.commit(mortgage.save_state(&live_loan)?, postings)?;
        record_payment_quote(new_payment);
    }
    PostOutcome::Rejected { rule, reason } => return reject(rule, reason),
}

// 5. Write a dated one-tier rate override with named metadata.
let rate = AccountRule::replace_rate(rate_id, "interest", effective, recorded_on, tiers)?;
savings.change_live_terms(&mut saver, &[AccountChange::Attach(rate)], ChangeHistory::FutureOnly)?;

// 6. Preview disclosure and effect using an existing scheduled-rule DTO.
let addition = AccountRule::add_scheduled(rule_id, effective, recorded_on, scheduled);
savings.change_live_terms(&mut saver, &[AccountChange::Attach(addition)], ChangeHistory::FutureOnly)?;

// 7. Continue with the current projection architecture and guard historical slots.
let mut scenario = mortgage.projection(&live_loan)?;
mortgage.forecast(&mut scenario, maturity)?;

// 8. Restore compact live state or a typed forecast snapshot.
let state: AccountState = serde_json::from_slice(&saved_live)?;
let resumed = mortgage.load_state(state)?;
let snapshot: ForecastSnapshot = serde_json::from_slice(&saved_forecast)?;
let executable = mortgage.resume_forecast(snapshot)?;
```

The host `store.commit` is application code. The example assumes the application stages an in-memory account separately and discards or reconstructs it whenever solving or committing fails. Expose this failure handling in a full integration recipe. Keep the existing generic changes API during adoption. Add a checked grouped-input constructor or a transaction-slice entry point only if users benefit from avoiding duplicated dates.
