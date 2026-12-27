//! Comprehensive integration tests for all 20 documented financial products in `PRODUCTS.md`.

use std::collections::BTreeMap;
use std::sync::Arc;

use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use transaction_rules::*;

fn d(y: i16, m: i8, day: i8) -> Date {
    Date::new(y, m, day).unwrap()
}

fn ext(tx_type: &str, amount: Decimal, value_date: Date) -> ExternalTransaction {
    ExternalTransaction {
        transaction_type: tx_type.into(),
        amount,
        value_date,
        detail: None,
    }
}

fn round_trip_live(rt: &AccountTypeRuntime, acc: &LiveAccount) -> LiveAccount {
    let state = rt.save_state(acc).unwrap();
    let json = serde_json::to_string(&state).unwrap();
    let loaded_state: AccountState = serde_json::from_str(&json).unwrap();
    rt.load_state(loaded_state).unwrap()
}

fn round_trip_forecast(rt: &AccountTypeRuntime, acc: &ForecastAccount) -> ForecastAccount {
    let json = serde_json::to_string(acc).unwrap();
    let loaded: ForecastAccount = serde_json::from_str(&json).unwrap();
    rt.reopen(loaded).unwrap()
}

fn by_type<'a>(
    rt: &AccountTypeRuntime,
    txs: &'a [Transaction],
    name: &str,
) -> Vec<&'a Transaction> {
    txs.iter()
        .filter(|t| rt.product().transaction_type_name(t.transaction_type) == Some(name))
        .collect()
}

/// Run a catalog instalment product as a live account opened on its start date: solve it as the
/// forecast account is solved, advance to `advance_to`, project past the payment cutoff on a copy,
/// round-trip the state, and run on to the cutoff. Every step matches the forecast account.
fn assert_runs_live(
    rt: &AccountTypeRuntime,
    params: OpenParams,
    fixes: &[(Date, Decimal)],
    solve_from: Option<Date>,
    advance_to: Date,
) {
    let mut f = rt.open(params.clone()).unwrap();
    let mut live = rt.open_live(params).unwrap();
    assert_eq!(rt.instalments(&live), rt.instalments(&f));
    for &(date, amount) in fixes {
        rt.fix_instalment(&mut f, date, amount).unwrap();
        rt.fix_instalment(&mut live, date, amount).unwrap();
    }
    let (expected, solved) = match solve_from {
        Some(from) => (
            rt.calculate_payment_from(&mut f, from, true).unwrap(),
            rt.calculate_payment_from(&mut live, from, true).unwrap(),
        ),
        None => (
            rt.calculate_payment(&mut f, true).unwrap(),
            rt.calculate_payment(&mut live, true).unwrap(),
        ),
    };
    assert_eq!(solved, expected);
    assert_eq!(rt.instalments(&live), rt.instalments(&f));
    let cutoff = rt.payment_cutoff(&f).unwrap().unwrap();
    assert_eq!(rt.payment_cutoff(&live).unwrap(), Some(cutoff));

    rt.advance(&mut live, advance_to).unwrap();
    rt.forecast(&mut f, advance_to).unwrap();
    assert_eq!(live.positions(), f.positions());

    let after = cutoff.tomorrow().unwrap();
    let projected = {
        let mut p = rt.projection(&live).unwrap();
        rt.forecast(&mut p, after).unwrap();
        p
    };
    assert_eq!(live.business_date(), advance_to);
    rt.forecast(&mut f, after).unwrap();
    assert_eq!(projected.positions(), f.positions());

    rt.take_postings(&mut live).unwrap();
    let mut loaded = round_trip_live(rt, &live);
    assert_eq!(rt.instalments(&loaded), rt.instalments(&f));
    rt.advance(&mut loaded, after).unwrap();
    assert_eq!(loaded.positions(), f.positions());
}

fn mortgage_json_product() -> AccountType {
    let json = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/examples/products/mortgage.json"
    ))
    .unwrap();
    serde_json::from_str(&json).unwrap()
}

// ---------------------------------------------------------------------------
// 1. Everyday Interest-Bearing Checking Account
// ---------------------------------------------------------------------------

#[test]
fn product_01_everyday_checking_account() {
    let mut us = Calendar::new("US", false);
    us.add("Memorial Day", d(2027, 5, 31)); // Monday month-end holiday

    let mut p = AccountType::new("everyday_checking");
    p.add_position_type("balance");
    p.add_position_type("accrued");
    let rate = p.add_rate_type("credit_interest");
    rate.add_tier(d(2027, 1, 1), dec!(5_000), dec!(0.0073));
    rate.add_tier(d(2027, 1, 1), dec!(1_000_000), dec!(0.0146));

    p.add_transaction_type("deposit", false)
        .credit("balance")
        .validate("transaction.amount > 0", "positive_amount");
    p.add_transaction_type("withdrawal", false).debit("balance");
    p.add_transaction_type("accrual", true).credit("accrued");
    p.add_transaction_type("capitalise", false)
        .credit("balance")
        .debit("accrued")
        .frozen();
    p.add_transaction_type("bonus_payout", false)
        .credit("balance")
        .frozen();
    p.add_transaction_type("monthly_fee", false)
        .debit("balance")
        .frozen();
    p.add_transaction_type("standing_order_out", false)
        .debit("balance");
    p.add_constraint("covered", "account.balance >= 0", "insufficient_funds");

    p.add_schedule_type(ScheduleType::new(
        "daily",
        Frequency::Daily,
        EndType::NoEnd,
        "1",
        "account.start_date",
    ));
    p.add_schedule_type(
        ScheduleType::new(
            "month_end",
            Frequency::Monthly,
            EndType::NoEnd,
            "1",
            "account.start_date",
        )
        .with_day_of_month("31")
        .with_adjustment(BusinessDayCalculation::PreviousBusinessDay),
    );
    p.add_scheduled_transaction(
        "accrual",
        "daily",
        Timing::EndOfDay,
        "accrual",
        "round(accountType.credit_interest.get_fee(value_date, 0, max(0, account.balance)) / 365, 10)",
    );
    p.add_scheduled_transaction(
        "capitalise",
        "month_end",
        Timing::EndOfDay,
        "capitalise",
        "account.accrued",
    );
    p.add_scheduled_transaction(
        "monthly_fee",
        "month_end",
        Timing::EndOfDay,
        "monthly_fee",
        "5",
    );

    let rt = AccountTypeRuntime::builder(p)
        .calendar(us)
        .default_calendars(["US"])
        .build()
        .unwrap();
    let mut acc = rt.open_live(OpenParams::new(d(2027, 1, 1))).unwrap();
    // Sun Jan 31 -> Fri Jan 29; Sun Feb 28 -> Fri Feb 26; Mon Memorial Day May 31 -> Fri May 28.
    assert!(
        !rt.is_schedule_due(&acc, "month_end", d(2027, 1, 31))
            .unwrap()
    );
    assert!(
        rt.is_schedule_due(&acc, "month_end", d(2027, 1, 29))
            .unwrap()
    );
    assert!(
        rt.is_schedule_due(&acc, "month_end", d(2027, 2, 26))
            .unwrap()
    );
    assert!(
        !rt.is_schedule_due(&acc, "month_end", d(2027, 5, 31))
            .unwrap()
    );
    assert!(
        rt.is_schedule_due(&acc, "month_end", d(2027, 5, 28))
            .unwrap()
    );

    // Reject non-positive deposit and over-balance withdrawal atomically.
    assert!(matches!(
        rt.post(&mut acc, &ext("deposit", dec!(0), d(2027, 1, 1))).unwrap(),
        PostOutcome::Rejected { ref reason, .. } if reason == "positive_amount"
    ));
    assert_eq!(
        rt.post(&mut acc, &ext("deposit", dec!(10_000), d(2027, 1, 1)))
            .unwrap(),
        PostOutcome::Posted
    );
    assert!(matches!(
        rt.post(&mut acc, &ext("withdrawal", dec!(10_001), d(2027, 1, 1))).unwrap(),
        PostOutcome::Rejected { ref reason, .. } if reason == "insufficient_funds"
    ));
    assert_eq!(rt.position(&acc, "balance").unwrap(), dec!(10_000));
    assert_eq!(rt.take_postings(&mut acc).unwrap().len(), 1);

    // Attach standing order (15th of each month) and suppress February's monthly fee.
    let so_sched = AccountRule {
        id: "so-sched".into(),
        effective_from: d(2027, 1, 15),
        effective_to: None,
        recorded_on: d(2027, 1, 1),
        action: RuleAction::Add(RuleBody::Schedule {
            definition: ScheduleType::new(
                "rent",
                Frequency::Monthly,
                EndType::NoEnd,
                "1",
                "date(2027, 1, 15)",
            ),
            evaluated: None,
        }),
    };
    let so_tx = AccountRule {
        id: "so-tx".into(),
        effective_from: d(2027, 1, 15),
        effective_to: None,
        recorded_on: d(2027, 1, 1),
        action: RuleAction::Add(RuleBody::ScheduledTransaction(ScheduledTransaction {
            name: "rent".into(),
            schedule: "account:rent".into(),
            timing: Timing::StartOfDay,
            transaction_type: "standing_order_out".into(),
            amount_expression: "min(6000, max(0, account.balance))".into(),
        })),
    };
    let feb_waiver = AccountRule {
        id: "waive-feb".into(),
        effective_from: d(2027, 2, 1),
        effective_to: Some(d(2027, 3, 1)),
        recorded_on: d(2027, 1, 1),
        action: RuleAction::Suppress {
            kind: RuleKind::ScheduledTransaction,
            name: "monthly_fee".into(),
        },
    };
    rt.apply_changes(
        &mut acc,
        &[
            AccountChange::Attach(so_sched),
            AccountChange::Attach(so_tx),
            AccountChange::Attach(feb_waiver),
        ],
        &[],
    )
    .unwrap();

    // Advance to adjusted Jan month-end (Fri Jan 29) and exercise pending/roll across capitalisation + fee.
    rt.advance(&mut acc, d(2027, 1, 29)).unwrap();
    let pend = rt.pending(&acc).unwrap();
    let orig_terms_hash = pend.terms_hash;
    rt.roll(&mut acc, &pend).unwrap();
    assert_eq!(rt.position(&acc, "balance").unwrap(), dec!(4000.40));
    rt.take_postings(&mut acc).unwrap();

    // Round-trip via save_state/load_state and advance through February (adjusted Feb 26).
    let mut loaded = round_trip_live(&rt, &acc);
    assert_eq!(rt.pending(&loaded).unwrap().terms_hash, orig_terms_hash);
    rt.advance(&mut acc, d(2027, 3, 1)).unwrap();
    rt.advance(&mut loaded, d(2027, 3, 1)).unwrap();
    assert_eq!(rt.position(&acc, "balance").unwrap(), dec!(1.28));
    assert_eq!(
        rt.take_postings(&mut acc).unwrap(),
        rt.take_postings(&mut loaded).unwrap()
    );

    // Close standing order from Mar 1 and verify March charges the un-suppressed $5 fee.
    rt.apply_changes(
        &mut loaded,
        &[AccountChange::Close {
            id: "so-tx".into(),
            effective_to: d(2027, 3, 1),
        }],
        &[],
    )
    .unwrap();
    rt.post(&mut loaded, &ext("deposit", dec!(100), d(2027, 3, 1)))
        .unwrap();
    rt.advance(&mut loaded, d(2027, 4, 1)).unwrap();
    let mar = rt.take_postings(&mut loaded).unwrap();
    assert!(by_type(&rt, &mar, "standing_order_out").is_empty());
    assert_eq!(by_type(&rt, &mar, "monthly_fee").len(), 1);
}

// ---------------------------------------------------------------------------
// 2. Tiered High-Yield Savings Account with Withholding Tax
// ---------------------------------------------------------------------------

#[test]
fn product_02_tiered_high_yield_savings_with_wht() {
    let mut gb = Calendar::new("GB", false);
    gb.add("Spring Bank Holiday", d(2027, 5, 31)); // Monday month-end UK bank holiday

    let mut p = AccountType::new("hys_tax");
    p.max_back_value_days = 15;
    for pos in ["balance", "accrued", "tax_withheld"] {
        p.add_position_type(pos);
    }
    p.add_property_type("tax_rate");
    let rate = p.add_rate_type("interest");
    rate.add_tier(d(2027, 1, 1), dec!(10_000), dec!(0.01825));
    rate.add_tier(d(2027, 1, 1), dec!(1_000_000), dec!(0.0365));

    p.add_transaction_type("deposit", false).credit("balance");
    p.add_transaction_type("accrual", true).credit("accrued");
    p.add_transaction_type("capitalise", false)
        .credit("balance")
        .debit("accrued")
        .frozen();
    p.add_transaction_type("bonus_payout", false)
        .credit("balance")
        .frozen();
    p.add_transaction_type("withholding_tax", false)
        .debit("balance")
        .credit("tax_withheld")
        .frozen();

    p.add_schedule_type(ScheduleType::new(
        "daily",
        Frequency::Daily,
        EndType::NoEnd,
        "1",
        "account.start_date",
    ));
    p.add_schedule_type(
        ScheduleType::new(
            "month_end",
            Frequency::Monthly,
            EndType::NoEnd,
            "1",
            "account.start_date",
        )
        .with_day_of_month("31")
        .with_adjustment(BusinessDayCalculation::NextBusinessDayThisMonthOrPrevious),
    );
    p.add_scheduled_transaction(
        "accrual",
        "daily",
        Timing::EndOfDay,
        "accrual",
        "round(accountType.interest.get_fee(value_date, 0, max(0, account.balance)) / 365, 10)",
    );
    p.add_scheduled_transaction(
        "capitalise",
        "month_end",
        Timing::EndOfDay,
        "capitalise",
        "account.accrued",
    );
    p.add_trigger_transaction(
        "wht",
        "capitalise",
        "withholding_tax",
        "transaction.amount * account.tax_rate",
    );

    let rt = AccountTypeRuntime::builder(p).calendar(gb).build().unwrap();
    let mut acc = rt
        .open_live(
            OpenParams::new(d(2027, 1, 1))
                .with_property(
                    "tax_rate",
                    PropertyValue::dated([(d(2027, 1, 1), dec!(0.20))]),
                )
                .with_calendars(["GB"]),
        )
        .unwrap();
    assert!(
        rt.is_schedule_due(&acc, "month_end", d(2027, 1, 29))
            .unwrap()
    );
    assert!(
        !rt.is_schedule_due(&acc, "month_end", d(2027, 1, 31))
            .unwrap()
    );
    assert!(
        rt.is_schedule_due(&acc, "month_end", d(2027, 5, 28))
            .unwrap()
    );
    assert!(
        !rt.is_schedule_due(&acc, "month_end", d(2027, 5, 31))
            .unwrap()
    );

    rt.post(&mut acc, &ext("deposit", dec!(10_000), d(2027, 1, 1)))
        .unwrap();
    rt.advance(&mut acc, d(2027, 1, 4)).unwrap(); // 3 days * $0.50/day = $1.50
    let stored = rt.take_postings(&mut acc).unwrap();
    assert_eq!(rt.position(&acc, "accrued").unwrap(), dec!(1.5));

    // Back-dated deposit on Jan 2 enters 3.65% tier (+1.00/day for Jan 2 & Jan 3).
    rt.post_back_valued(
        &mut acc,
        &ext("deposit", dec!(10_000), d(2027, 1, 2)),
        &stored[2..],
    )
    .unwrap();
    let back_out = rt.take_postings(&mut acc).unwrap();
    let adjs: Vec<_> = back_out
        .iter()
        .filter(|t| t.adjustment)
        .map(|t| t.amount)
        .collect();
    assert_eq!(adjs, vec![dec!(1.0), dec!(1.0)]);

    // Too-far-back deposit (> max_back_value_days) fails cleanly without mutating account.
    rt.advance(&mut acc, d(2027, 2, 1)).unwrap();
    // Modified Following capitalises on Fri Jan 29: Jan 1 (0.50) + Jan 2..29 (28d * 1.50 = 42.00) = 42.50; 20% WHT = 8.50.
    assert_eq!(rt.position(&acc, "tax_withheld").unwrap(), dec!(8.50));
    assert_eq!(rt.position(&acc, "balance").unwrap(), dec!(20034.00));
    let jan_end_postings = rt.take_postings(&mut acc).unwrap();
    assert_eq!(
        by_type(&rt, &jan_end_postings, "capitalise")[0].value_date,
        d(2027, 1, 29)
    );

    let too_old = rt.post_back_valued(&mut acc, &ext("deposit", dec!(500), d(2027, 1, 10)), &[]);
    assert!(too_old.is_err());
    assert_eq!(rt.position(&acc, "balance").unwrap(), dec!(20034.00));

    // Value-dated tax_rate change to 25% effective Feb 1 affects Feb WHT (Fri Feb 26) while frozen Jan WHT stays 8.50.
    let mut loaded = round_trip_live(&rt, &acc);
    rt.apply_changes(
        &mut loaded,
        &[AccountChange::Property {
            name: "tax_rate".into(),
            from: d(2027, 2, 1),
            value: dec!(0.25),
        }],
        &[],
    )
    .unwrap();
    rt.advance(&mut loaded, d(2027, 3, 1)).unwrap();
    let feb_postings = rt.take_postings(&mut loaded).unwrap();
    let feb_cap = by_type(&rt, &feb_postings, "capitalise")[0];
    let feb_wht = by_type(&rt, &feb_postings, "withholding_tax")[0];
    assert_eq!(feb_cap.value_date, d(2027, 2, 26));
    assert_eq!(feb_wht.amount, (feb_cap.amount * dec!(0.25)).round_dp(2));
    assert_eq!(
        by_type(&rt, &jan_end_postings, "withholding_tax")[0].amount,
        dec!(8.50)
    );
}

// ---------------------------------------------------------------------------
// 3. Term Deposit / CD with Early Withdrawal Penalty & Rollover
// ---------------------------------------------------------------------------

#[test]
fn product_03_term_deposit_cd_penalty_and_rollover() {
    let mut us = Calendar::new("US", false);
    us.add("MLK Day", d(2027, 1, 18)); // Monday holiday; Jan 16 is Saturday, Jan 17 is Sunday

    let mut p = AccountType::new("term_deposit_cd");
    for pos in ["principal", "accrued", "payouts", "penalties"] {
        p.add_position_type(pos);
    }
    p.add_date_type("maturity");
    p.add_rate_type("cd_rate")
        .add_tier(d(2027, 1, 1), dec!(10_000_000), dec!(0.0365));
    p.add_rate_type("early_penalty")
        .add_tier(d(2027, 1, 1), dec!(10_000_000), dec!(0.02));

    p.add_transaction_type("fund", false).credit("principal");
    p.add_transaction_type("early_withdrawal", false)
        .debit("principal")
        .validate("value_date < account.maturity", "use_maturity_payout")
        .validate(
            "transaction.amount <= account.principal",
            "exceeds_principal",
        );
    p.add_transaction_type("penalty", false)
        .debit("principal")
        .credit("penalties");
    p.add_transaction_type("accrual", true).credit("accrued");
    p.add_transaction_type("maturity_principal", false)
        .credit("payouts")
        .debit("principal");
    p.add_transaction_type("maturity_interest", false)
        .credit("payouts")
        .debit("accrued");

    p.add_schedule_type(ScheduleType::new(
        "daily",
        Frequency::Daily,
        EndType::NoEnd,
        "1",
        "account.start_date",
    ));
    p.add_schedule_type(
        ScheduleType::new(
            "maturity_sched",
            Frequency::Daily,
            EndType::EndDate,
            "1",
            "account.maturity",
        )
        .with_end_date("account.maturity")
        .with_adjustment(BusinessDayCalculation::NextBusinessDay)
        .with_calendars(["US"]),
    );

    p.add_scheduled_transaction(
        "accrual",
        "daily",
        Timing::StartOfDay,
        "accrual",
        "account.principal * accountType.cd_rate.get_rate(value_date, account.principal) / 365",
    );
    p.add_scheduled_transaction(
        "maturity_principal",
        "maturity_sched",
        Timing::EndOfDay,
        "maturity_principal",
        "account.principal",
    );
    p.add_scheduled_transaction(
        "maturity_interest",
        "maturity_sched",
        Timing::EndOfDay,
        "maturity_interest",
        "round(account.accrued, 2)",
    );
    p.add_trigger_transaction(
        "early_pen",
        "early_withdrawal",
        "penalty",
        "accountType.early_penalty.get_fee(value_date, 0, transaction.amount)",
    );

    let rt = AccountTypeRuntime::builder(p).calendar(us).build().unwrap();
    let mut acc = rt
        .open_live(OpenParams::new(d(2027, 1, 1)).with_date("maturity", d(2027, 1, 11)))
        .unwrap();
    rt.post(&mut acc, &ext("fund", dec!(10_000), d(2027, 1, 1)))
        .unwrap();
    rt.advance(&mut acc, d(2027, 1, 6)).unwrap();

    // Over-principal early withdrawal is rejected.
    assert!(matches!(
        rt.post(&mut acc, &ext("early_withdrawal", dec!(10_001), d(2027, 1, 6))).unwrap(),
        PostOutcome::Rejected { ref reason, .. } if reason == "exceeds_principal"
    ));

    // $1,000 early withdrawal on Jan 6 -> 2% penalty ($20) -> principal 8,980.
    assert_eq!(
        rt.post(
            &mut acc,
            &ext("early_withdrawal", dec!(1000), d(2027, 1, 6))
        )
        .unwrap(),
        PostOutcome::Posted
    );
    assert_eq!(rt.position(&acc, "penalties").unwrap(), dec!(20));
    assert_eq!(rt.position(&acc, "principal").unwrap(), dec!(8980));
    rt.take_postings(&mut acc).unwrap();

    // Rollover maturity from Jan 11 -> Sat Jan 16 (shifts past Sun + Mon MLK Day to Tue Jan 19) and round-trip state.
    rt.apply_changes(
        &mut acc,
        &[AccountChange::Date {
            name: "maturity".into(),
            from: d(2027, 1, 6),
            value: d(2027, 1, 16),
        }],
        &[],
    )
    .unwrap();
    let mut acc = round_trip_live(&rt, &acc);
    assert!(
        !rt.is_schedule_due(&acc, "maturity_sched", d(2027, 1, 16))
            .unwrap()
    );
    assert!(
        !rt.is_schedule_due(&acc, "maturity_sched", d(2027, 1, 18))
            .unwrap()
    );
    assert!(
        rt.is_schedule_due(&acc, "maturity_sched", d(2027, 1, 19))
            .unwrap()
    );

    // Old maturity date Jan 11 does not pay out.
    rt.advance(&mut acc, d(2027, 1, 12)).unwrap();
    assert_eq!(rt.position(&acc, "payouts").unwrap(), dec!(0));

    // Early withdrawal on nominal maturity date Jan 16 is rejected ("use_maturity_payout").
    rt.advance(&mut acc, d(2027, 1, 16)).unwrap();
    assert!(matches!(
        rt.post(&mut acc, &ext("early_withdrawal", dec!(100), d(2027, 1, 16))).unwrap(),
        PostOutcome::Rejected { ref reason, .. } if reason == "use_maturity_payout"
    ));

    // Tue Jan 19 EOD pays out: principal 8980 + 5d * 1.00 + 13d * 0.898 = 8996.67.
    rt.advance(&mut acc, d(2027, 1, 20)).unwrap();
    assert_eq!(rt.position(&acc, "payouts").unwrap(), dec!(8996.67));
    assert_eq!(rt.position(&acc, "principal").unwrap(), dec!(0));
}

// ---------------------------------------------------------------------------
// 4. Bonus / Goal Saver with Conditional Bonus Interest
// ---------------------------------------------------------------------------

#[test]
fn product_04_bonus_goal_saver_conditional_bonus() {
    #[derive(Debug)]
    struct CustomerTier {
        loyalty_boost: Decimal,
    }

    let mut ca = Calendar::new("CA", false);
    ca.add("National Day for Truth and Reconciliation", d(2027, 9, 30)); // Thursday month-end statutory holiday

    let mut p = AccountType::new("goal_saver");
    for pos in ["balance", "accrued", "withdrew_this_month"] {
        p.add_position_type(pos);
    }
    p.add_rate_type("base_rate")
        .add_tier(d(2027, 1, 1), dec!(1_000_000), dec!(0.01825));
    p.add_rate_type("bonus_rate")
        .add_tier(d(2027, 1, 1), dec!(1_000_000), dec!(0.01825));

    p.add_transaction_type("deposit", false).credit("balance");
    p.add_transaction_type("withdrawal", false).debit("balance");
    p.add_transaction_type("mark_withdrawal", true)
        .set("withdrew_this_month")
        .internal();
    p.add_transaction_type("reset_flag", true)
        .set("withdrew_this_month")
        .internal();
    p.add_transaction_type("accrual", true).credit("accrued");
    p.add_transaction_type("capitalise", false)
        .credit("balance")
        .debit("accrued")
        .frozen();
    p.add_transaction_type("bonus_payout", false)
        .credit("balance")
        .frozen();

    p.add_schedule_type(ScheduleType::new(
        "daily",
        Frequency::Daily,
        EndType::NoEnd,
        "1",
        "account.start_date",
    ));
    p.add_schedule_type(
        ScheduleType::new(
            "month_end",
            Frequency::Monthly,
            EndType::NoEnd,
            "1",
            "account.start_date",
        )
        .with_day_of_month("31")
        .with_adjustment(BusinessDayCalculation::PreviousBusinessDay)
        .with_calendars(["CA"]),
    );

    p.add_trigger_transaction("flag_wd", "withdrawal", "mark_withdrawal", "1");
    p.add_scheduled_transaction(
        "base_accrual",
        "daily",
        Timing::EndOfDay,
        "accrual",
        "account.balance * (accountType.base_rate.get_rate(value_date, account.balance) + customer.loyalty_boost) / 365",
    );
    p.add_scheduled_transaction(
        "capitalise",
        "month_end",
        Timing::EndOfDay,
        "capitalise",
        "account.accrued",
    );
    p.add_scheduled_transaction(
        "bonus_payout",
        "month_end",
        Timing::EndOfDay,
        "bonus_payout",
        "account.withdrew_this_month == 0 ? round(account.balance * accountType.bonus_rate.get_rate(value_date, account.balance) / 12, 2) : 0",
    );
    p.add_scheduled_transaction(
        "reset_flag",
        "month_end",
        Timing::EndOfDay,
        "reset_flag",
        "0",
    );

    let customer_ns = per_account::<CustomerTier>("customer")
        .field("loyalty_boost", |c: &CustomerTier| {
            Ok(Value::Num(c.loyalty_boost))
        });
    let rt = AccountTypeRuntime::builder(p)
        .calendar(ca)
        .namespace(customer_ns)
        .build()
        .unwrap();

    let mut acc = rt.open_live(OpenParams::new(d(2027, 1, 1))).unwrap();
    acc.insert_extension(CustomerTier {
        loyalty_boost: dec!(0.00365),
    });
    assert!(
        rt.is_schedule_due(&acc, "month_end", d(2027, 1, 29))
            .unwrap()
    );
    assert!(
        !rt.is_schedule_due(&acc, "month_end", d(2027, 1, 31))
            .unwrap()
    );
    assert!(
        rt.is_schedule_due(&acc, "month_end", d(2027, 9, 29))
            .unwrap()
    );
    assert!(
        !rt.is_schedule_due(&acc, "month_end", d(2027, 9, 30))
            .unwrap()
    );

    rt.post(&mut acc, &ext("deposit", dec!(10_000), d(2027, 1, 1)))
        .unwrap();
    rt.take_postings(&mut acc).unwrap();

    // Promo boost on base_rate for January: 3.65% + 0.365% = 4.015% -> $1.10/day.
    let promo = AccountRule {
        id: "promo-jan".into(),
        effective_from: d(2027, 1, 1),
        effective_to: Some(d(2027, 2, 1)),
        recorded_on: d(2027, 1, 1),
        action: RuleAction::Replace(RuleBody::Rate {
            name: "base_rate".into(),
            tiers: vec![RateTier {
                from: dec!(0),
                to: dec!(1_000_000),
                rate: dec!(0.0365),
            }],
        }),
    };
    rt.apply_changes(&mut acc, &[AccountChange::Attach(promo)], &[])
        .unwrap();
    rt.advance(&mut acc, d(2027, 2, 1)).unwrap();
    // Fri Jan 29 EOD: 29d * 1.10 = 31.90 + round(10031.90 * 0.01825 / 12, 2) = 15.26 bonus -> 10047.16;
    // Jan 30..31 (2d * 10047.16 * 0.00011 = 2.2103752) stays in `accrued` until Feb payout.
    assert_eq!(rt.position(&acc, "balance").unwrap(), dec!(10047.16));
    assert_eq!(rt.position(&acc, "accrued").unwrap(), dec!(2.2103752));
    rt.take_postings(&mut acc).unwrap();

    // Save/load state and re-attach CustomerTier extension.
    let mut acc = round_trip_live(&rt, &acc);
    acc.insert_extension(CustomerTier {
        loyalty_boost: dec!(0.00365),
    });

    // Month 2 (Feb): promo expired back to 1.825%, AND customer withdraws $47.16 on Feb 10 -> forfeits bonus!
    rt.advance(&mut acc, d(2027, 2, 10)).unwrap();
    rt.post(&mut acc, &ext("withdrawal", dec!(47.16), d(2027, 2, 10)))
        .unwrap();
    assert_eq!(rt.position(&acc, "withdrew_this_month").unwrap(), dec!(1));
    let wd_postings = rt.take_postings(&mut acc).unwrap();
    // Internal postings must never leak into take_postings.
    assert!(by_type(&rt, &wd_postings, "mark_withdrawal").is_empty());

    rt.advance(&mut acc, d(2027, 3, 1)).unwrap();
    // Base+loyalty rate = 2.19% = 0.00006/day:
    // Carryover Jan 30..31 (2.2103752) + Feb 1..9 (9d on 10047.16 = 5.4254664) + Feb 10..26 (17d on 10000 = 10.20) = 17.84 rounded, 0 bonus.
    let feb_postings = rt.take_postings(&mut acc).unwrap();
    let feb_cap = by_type(&rt, &feb_postings, "capitalise")[0];
    assert_eq!(feb_cap.value_date, d(2027, 2, 26));
    assert_eq!(feb_cap.amount, dec!(17.84));
    assert!(by_type(&rt, &feb_postings, "bonus_payout").is_empty());
    assert_eq!(rt.position(&acc, "withdrew_this_month").unwrap(), dec!(0));

    // Month 3 (Mar): no withdrawal -> bonus interest is earned again on Mar 31!
    rt.advance(&mut acc, d(2027, 4, 1)).unwrap();
    let mar_postings = rt.take_postings(&mut acc).unwrap();
    let mar_cap = by_type(&rt, &mar_postings, "capitalise")[0].amount;
    assert_eq!(by_type(&rt, &mar_postings, "bonus_payout").len(), 1);
    assert!(mar_cap > dec!(18));
}

// ---------------------------------------------------------------------------
// 5. 30-Year Fixed-Rate Amortising Mortgage
// ---------------------------------------------------------------------------

#[test]
fn product_05_30yr_fixed_rate_mortgage() {
    let mut us = Calendar::new("US", false);
    us.add("Presidents' Day", d(2025, 2, 17)); // Sat Feb 15 + Sun + Mon Presidents' Day -> Tue Feb 18
    us.add("MLK Day", d(2057, 1, 15)); // Mon holiday on extended maturity -> Tue Jan 16

    let mut product = mortgage_json_product();
    product
        .schedule_types
        .iter_mut()
        .find(|s| s.name == "redemption")
        .unwrap()
        .business_day_adjustment = BusinessDayCalculation::NextBusinessDay;

    let rt = AccountTypeRuntime::builder(product)
        .calendar(us)
        .default_calendars(["US"])
        .build()
        .unwrap();

    let mut acc = rt
        .open(
            OpenParams::new(d(2025, 1, 15))
                .with_property("advance", dec!(500_000))
                .with_property("payment", dec!(0))
                .with_date("end_date", d(2055, 1, 15)),
        )
        .unwrap();
    let solved = rt.calculate_payment(&mut acc, true).unwrap();
    assert_eq!(solved.balance, dec!(0));
    assert_eq!(rt.instalments(&acc)[0].0, d(2025, 2, 18));
    assert_eq!(rt.payment_cutoff(&acc).unwrap(), Some(d(2055, 1, 15)));

    // Fix adjusted first payment at 3,000, take a 3-month payment holiday in 2026, and extend maturity to MLK Day 2057.
    rt.fix_instalment(&mut acc, d(2025, 2, 18), dec!(3000))
        .unwrap();
    let holiday = AccountRule {
        id: "hol-2026".into(),
        effective_from: d(2026, 1, 15),
        effective_to: Some(d(2026, 4, 15)),
        recorded_on: d(2025, 12, 1),
        action: RuleAction::Suppress {
            kind: RuleKind::Schedule,
            name: "redemption".into(),
        },
    };
    let applied = rt
        .apply_changes(
            &mut acc,
            &[
                AccountChange::Attach(holiday),
                AccountChange::Date {
                    name: "end_date".into(),
                    from: d(2026, 1, 15),
                    value: d(2057, 1, 15),
                },
            ],
            &[],
        )
        .unwrap();
    assert!(applied.solved.is_some());
    assert_eq!(rt.instalments(&acc)[0], (d(2025, 2, 18), dec!(3000)));
    assert!(
        !rt.instalments(&acc)
            .iter()
            .any(|(dt, _)| *dt >= d(2026, 1, 15) && *dt < d(2026, 4, 15))
    );

    // JSON round-trip + reopen preserves fixed slot, calendar binding, rules, and shifted payment_cutoff (2057-01-16).
    let mut reopened = round_trip_forecast(&rt, &acc);
    let exact = rt
        .calculate_payment_from(&mut reopened, d(2026, 4, 15), true)
        .unwrap();
    assert_eq!(exact.balance, dec!(0));
    let cutoff = rt.payment_cutoff(&reopened).unwrap().unwrap();
    assert_eq!(cutoff, d(2057, 1, 16));
    rt.forecast(&mut reopened, cutoff).unwrap();
    assert_eq!(rt.position(&reopened, "principal").unwrap(), dec!(0));

    // Unfixing the first instalment lets it re-solve uniformly again.
    rt.unfix_instalment(&mut reopened, d(2025, 2, 18)).unwrap();
    let uniform = rt.calculate_payment(&mut reopened, true).unwrap();
    assert_eq!(rt.instalments(&reopened)[0].1, uniform.payment);

    // The catalog example as a live account.
    assert_runs_live(
        &rt,
        OpenParams::new(d(2025, 1, 15))
            .with_property("advance", dec!(500_000))
            .with_property("payment", dec!(0))
            .with_date("end_date", d(2055, 1, 15)),
        &[(d(2025, 2, 18), dec!(3000))],
        None,
        d(2026, 3, 1),
    );
}

// ---------------------------------------------------------------------------
// 6. Adjustable-Rate / Tracker Mortgage
// ---------------------------------------------------------------------------

#[test]
fn product_06_adjustable_rate_tracker_mortgage() {
    let mut gb = Calendar::new("GB", false);
    gb.add("Spring Bank Holiday", d(2027, 5, 31)); // Monday month-end UK bank holiday

    let mut product = mortgage_json_product();
    product.name = "arm_mortgage".into();
    product.add_property_type("margin");
    let red = product
        .schedule_types
        .iter_mut()
        .find(|s| s.name == "redemption")
        .unwrap();
    red.day_of_month_expression = Some("31".into());
    red.business_day_adjustment = BusinessDayCalculation::NextBusinessDayThisMonthOrPrevious;
    product
        .scheduled_transactions
        .iter_mut()
        .find(|s| s.name == "interestAccrued")
        .unwrap()
        .amount_expression =
        "account.principal * (accountType.interest.get_rate(value_date, account.principal) + account.margin) / 365".into();
    let rt = AccountTypeRuntime::builder(product)
        .calendar(gb)
        .build()
        .unwrap();

    let mut acc = rt
        .open(
            OpenParams::new(d(2025, 1, 31))
                .with_property("advance", dec!(400_000))
                .with_property("payment", dec!(0))
                .with_property("margin", PropertyValue::dated([(d(2025, 1, 31), dec!(0))]))
                .with_date("end_date", d(2055, 1, 31))
                .with_calendars(["GB"]),
        )
        .unwrap();
    let initial = rt.calculate_payment(&mut acc, false).unwrap().payment;
    // Sat May 31, 2025 -> Fri May 30; Spring Bank Holiday Mon May 31, 2027 -> Fri May 28; Sun Jan 31, 2055 -> Fri Jan 29.
    assert!(
        rt.is_schedule_due(&acc, "redemption", d(2025, 5, 30))
            .unwrap()
    );
    assert!(
        !rt.is_schedule_due(&acc, "redemption", d(2025, 5, 31))
            .unwrap()
    );
    assert!(
        rt.is_schedule_due(&acc, "redemption", d(2027, 5, 28))
            .unwrap()
    );
    assert!(
        !rt.is_schedule_due(&acc, "redemption", d(2027, 5, 31))
            .unwrap()
    );
    assert_eq!(rt.instalments(&acc).last().unwrap().0, d(2055, 1, 29));

    // Rate reset on 2028-01-31 adds +1.00% margin; earlier 35 monthly slots stay at `initial`.
    let applied = rt
        .apply_changes(
            &mut acc,
            &[AccountChange::Property {
                name: "margin".into(),
                from: d(2028, 1, 31),
                value: dec!(0.01),
            }],
            &[],
        )
        .unwrap();
    let reset_payment = applied.solved.unwrap().payment;
    assert!(reset_payment > initial);
    let slots = rt.instalments(&acc);
    assert_eq!(slots[0].1, initial);
    assert_eq!(slots[34].1, initial);
    assert_eq!(slots[35].1, reset_payment);

    // Second step-down reset on 2035-01-31 lowers margin to +0.50%, then adjust final slot via reopen.
    let applied2 = rt
        .apply_changes(
            &mut acc,
            &[AccountChange::Property {
                name: "margin".into(),
                from: d(2035, 1, 31),
                value: dec!(0.005),
            }],
            &[],
        )
        .unwrap();
    let step_down = applied2.solved.unwrap().payment;
    assert!(step_down < reset_payment);

    let mut reopened = round_trip_forecast(&rt, &acc);
    let exact = rt
        .calculate_payment_from(&mut reopened, d(2035, 1, 31), true)
        .unwrap();
    assert_eq!(exact.balance, dec!(0));
    rt.forecast(&mut reopened, d(2055, 1, 31)).unwrap();
    assert_eq!(rt.position(&reopened, "principal").unwrap(), dec!(0));

    assert_runs_live(
        &rt,
        OpenParams::new(d(2025, 1, 31))
            .with_property("advance", dec!(400_000))
            .with_property("payment", dec!(0))
            .with_property("margin", PropertyValue::dated([(d(2025, 1, 31), dec!(0))]))
            .with_date("end_date", d(2055, 1, 31))
            .with_calendars(["GB"]),
        &[],
        None,
        d(2027, 6, 1),
    );
}

// ---------------------------------------------------------------------------
// 7. Interest-Only-Then-Amortising Mortgage
// ---------------------------------------------------------------------------

#[test]
fn product_07_io_then_amortising_mortgage() {
    let mut ca = Calendar::new("CA", false);
    ca.add("Family Day", d(2025, 2, 17)); // Sat Feb 15, 2025 -> Tue Feb 18
    ca.add("Family Day", d(2026, 2, 16)); // Sun Feb 15, 2026 -> Tue Feb 17

    let mut p = AccountType::new("io_then_amort_mortgage");
    for pos in ["principal", "accrued", "io_paid", "interest_capitalized"] {
        p.add_position_type(pos);
    }
    p.add_property_type("advance");
    p.add_date_type("io_end");
    p.add_date_type("end_date");
    p.add_rate_type("interest")
        .add_tier(d(2020, 1, 1), Decimal::MAX, dec!(0.05));

    p.add_transaction_type("advance", false).credit("principal");
    p.add_transaction_type("accrual", true).credit("accrued");
    p.add_transaction_type("io_payout", false)
        .debit("accrued")
        .credit("io_paid");
    p.add_transaction_type("cap", false)
        .credit("interest_capitalized")
        .debit("accrued")
        .credit("principal");
    p.add_transaction_type("redemption", false)
        .debit("principal");

    p.add_schedule_type(
        ScheduleType::new(
            "advance",
            Frequency::Daily,
            EndType::EndDate,
            "1",
            "account.start_date",
        )
        .with_end_date("account.start_date"),
    );
    p.add_schedule_type(ScheduleType::new(
        "daily",
        Frequency::Daily,
        EndType::NoEnd,
        "1",
        "account.start_date",
    ));
    p.add_schedule_type(
        ScheduleType::new(
            "io_sched",
            Frequency::Monthly,
            EndType::EndDate,
            "1",
            "account.start_date + months(1)",
        )
        .with_end_date("account.io_end")
        .with_adjustment(BusinessDayCalculation::NextBusinessDay)
        .with_calendars(["CA"]),
    );
    p.add_schedule_type(
        ScheduleType::new(
            "amort_sched",
            Frequency::Monthly,
            EndType::EndDate,
            "1",
            "account.io_end + months(1)",
        )
        .with_end_date("account.end_date")
        .with_adjustment(BusinessDayCalculation::NextBusinessDay)
        .with_calendars(["CA"]),
    );
    p.add_schedule_type(
        ScheduleType::new(
            "redemption",
            Frequency::Monthly,
            EndType::EndDate,
            "1",
            "account.start_date + months(1)",
        )
        .with_end_date("account.end_date")
        .with_adjustment(BusinessDayCalculation::NextBusinessDay)
        .with_calendars(["CA"]),
    );

    p.add_scheduled_transaction(
        "advance",
        "advance",
        Timing::StartOfDay,
        "advance",
        "account.advance",
    );
    p.add_scheduled_transaction(
        "accrual",
        "daily",
        Timing::EndOfDay,
        "accrual",
        "account.principal * accountType.interest.get_rate(value_date, account.principal) / 365",
    );
    p.add_scheduled_transaction(
        "io_payout",
        "io_sched",
        Timing::EndOfDay,
        "io_payout",
        "account.accrued",
    );
    p.add_scheduled_transaction(
        "cap",
        "amort_sched",
        Timing::EndOfDay,
        "cap",
        "account.accrued",
    );
    p.add_instalment_type(InstalmentType {
        timing: Timing::StartOfDay,
        schedule: "redemption".into(),
        transaction_type: "redemption".into(),
        solve_for_zero: "principal".into(),
        solve_for_date: "end_date".into(),
    });

    let rt = AccountTypeRuntime::builder(p).calendar(ca).build().unwrap();
    let io_suppress = AccountRule {
        id: "io-phase".into(),
        effective_from: d(2025, 1, 15),
        effective_to: Some(d(2026, 1, 16)),
        recorded_on: d(2025, 1, 15),
        action: RuleAction::Suppress {
            kind: RuleKind::Schedule,
            name: "redemption".into(),
        },
    };
    let mut acc = rt
        .open(
            OpenParams::new(d(2025, 1, 15))
                .with_property("advance", dec!(300_000))
                .with_date("io_end", d(2026, 1, 15))
                .with_date("end_date", d(2035, 1, 15))
                .with_rule(io_suppress.clone()),
        )
        .unwrap();
    assert!(
        !rt.is_schedule_due(&acc, "io_sched", d(2025, 2, 15))
            .unwrap()
    );
    assert!(
        !rt.is_schedule_due(&acc, "io_sched", d(2025, 2, 17))
            .unwrap()
    );
    assert!(
        rt.is_schedule_due(&acc, "io_sched", d(2025, 2, 18))
            .unwrap()
    );

    let solved = rt
        .calculate_payment_from(&mut acc, d(2026, 2, 17), true)
        .unwrap();
    assert_eq!(rt.instalments(&acc).len(), 108);
    assert_eq!(rt.instalments(&acc)[0].0, d(2026, 2, 17));
    assert!(solved.payment > dec!(3000));
    assert_eq!(solved.balance, dec!(0));

    let mut reopened = round_trip_forecast(&rt, &acc);
    rt.forecast(&mut reopened, d(2026, 1, 16)).unwrap();
    assert_eq!(rt.position(&reopened, "principal").unwrap(), dec!(300_000));
    assert!(rt.position(&reopened, "io_paid").unwrap() > dec!(14_000));
    assert_eq!(
        rt.position(&reopened, "interest_capitalized").unwrap(),
        dec!(0)
    );

    rt.forecast(&mut reopened, d(2035, 1, 15)).unwrap();
    assert_eq!(rt.position(&reopened, "principal").unwrap(), dec!(0));
    assert!(rt.position(&reopened, "interest_capitalized").unwrap() > dec!(70_000));

    assert_runs_live(
        &rt,
        OpenParams::new(d(2025, 1, 15))
            .with_property("advance", dec!(300_000))
            .with_date("io_end", d(2026, 1, 15))
            .with_date("end_date", d(2035, 1, 15))
            .with_rule(io_suppress),
        &[],
        Some(d(2026, 2, 17)),
        d(2026, 4, 1),
    );
}

// ---------------------------------------------------------------------------
// 8. Balloon / Residual-Value Commercial Mortgage
// ---------------------------------------------------------------------------

#[test]
fn product_08_commercial_balloon_mortgage() {
    let mut us = Calendar::new("US", false);
    us.add("Memorial Day", d(2027, 5, 31));
    let mut gb = Calendar::new("GB", false);
    gb.add("Spring Bank Holiday", d(2027, 5, 31));

    let mut p = mortgage_json_product();
    p.name = "commercial_balloon".into();
    let red = p
        .schedule_types
        .iter_mut()
        .find(|s| s.name == "redemption")
        .unwrap();
    red.day_of_month_expression = Some("31".into());
    red.business_day_adjustment = BusinessDayCalculation::NextBusinessDayThisMonthOrPrevious;

    let rt = AccountTypeRuntime::builder(p)
        .calendar(us)
        .calendar(gb)
        .build()
        .unwrap();

    let mut acc = rt
        .open(
            OpenParams::new(d(2025, 1, 31))
                .with_property("advance", dec!(500_000))
                .with_property("payment", dec!(0))
                .with_date("end_date", d(2030, 6, 30))
                .with_calendars(["US", "GB"]),
        )
        .unwrap();
    // Sun Jun 30, 2030 pulls back to Fri Jun 28 under Modified Following on joint ["US", "GB"].
    assert!(
        rt.is_schedule_due(&acc, "redemption", d(2030, 6, 28))
            .unwrap()
    );
    assert!(
        !rt.is_schedule_due(&acc, "redemption", d(2030, 6, 30))
            .unwrap()
    );

    rt.fix_instalment(&mut acc, d(2030, 6, 28), dec!(150_000))
        .unwrap();
    let solved = rt.calculate_payment(&mut acc, true).unwrap();
    assert_eq!(solved.last_payment, dec!(150_000));
    assert!(solved.payment < dec!(8000));
    assert_eq!(solved.balance, dec!(0));

    let mut reopened = round_trip_forecast(&rt, &acc);
    rt.forecast(&mut reopened, d(2030, 6, 30)).unwrap();
    assert_eq!(rt.position(&reopened, "principal").unwrap(), dec!(0));

    // Verify balloon slot itself was preserved on reopen and penultimate slot absorbed rounding.
    let slots = rt.instalments(&reopened);
    assert_eq!(slots.last().unwrap(), &(d(2030, 6, 28), dec!(150_000)));
    assert_eq!(slots.len(), 65);

    assert_runs_live(
        &rt,
        OpenParams::new(d(2025, 1, 31))
            .with_property("advance", dec!(500_000))
            .with_property("payment", dec!(0))
            .with_date("end_date", d(2030, 6, 30))
            .with_calendars(["US", "GB"]),
        &[(d(2030, 6, 28), dec!(150_000))],
        None,
        d(2026, 2, 1),
    );
}

// ---------------------------------------------------------------------------
// 9. Personal Instalment Loan with Origination Fee & Payment Holiday
// ---------------------------------------------------------------------------

#[test]
fn product_09_personal_instalment_loan_with_origination_and_holiday() {
    let mut us = Calendar::new("US", false);
    us.add("MLK Day", d(2028, 1, 17)); // Mon holiday; Sat Jan 15, 2028 maturity -> Tue Jan 18

    let mut p = AccountType::new("personal_loan");
    for pos in ["principal", "accrued", "origination_fees"] {
        p.add_position_type(pos);
    }
    p.add_property_type("advance");
    p.add_property_type("fee_rate");
    p.add_date_type("maturity");
    p.add_rate_type("interest")
        .add_tier(d(2020, 1, 1), Decimal::MAX, dec!(0.09));

    p.add_transaction_type("disburse", false)
        .credit("principal");
    p.add_transaction_type("origination_fee", false)
        .credit("principal")
        .credit("origination_fees");
    p.add_transaction_type("accrual", true).credit("accrued");
    p.add_transaction_type("cap", false)
        .credit("principal")
        .debit("accrued");
    p.add_transaction_type("repay", false).debit("principal");

    p.add_schedule_type(
        ScheduleType::new(
            "init",
            Frequency::Daily,
            EndType::EndDate,
            "1",
            "account.start_date",
        )
        .with_end_date("account.start_date"),
    );
    p.add_schedule_type(ScheduleType::new(
        "daily",
        Frequency::Daily,
        EndType::NoEnd,
        "1",
        "account.start_date",
    ));
    p.add_schedule_type(
        ScheduleType::new(
            "repay",
            Frequency::Monthly,
            EndType::EndDate,
            "1",
            "account.start_date + months(1)",
        )
        .with_end_date("account.maturity")
        .with_adjustment(BusinessDayCalculation::NextBusinessDay),
    );

    p.add_scheduled_transaction(
        "disburse",
        "init",
        Timing::StartOfDay,
        "disburse",
        "account.advance",
    );
    p.add_scheduled_transaction(
        "accrual",
        "daily",
        Timing::EndOfDay,
        "accrual",
        "account.principal * accountType.interest.get_rate(value_date, account.principal) / 365",
    );
    p.add_scheduled_transaction("cap", "repay", Timing::EndOfDay, "cap", "account.accrued");
    p.add_trigger_transaction(
        "orig_fee",
        "disburse",
        "origination_fee",
        "transaction.amount * account.fee_rate",
    );
    p.add_instalment_type(InstalmentType {
        timing: Timing::EndOfDay,
        schedule: "repay".into(),
        transaction_type: "repay".into(),
        solve_for_zero: "principal".into(),
        solve_for_date: "maturity".into(),
    });

    let rt = AccountTypeRuntime::builder(p)
        .calendar(us)
        .default_calendars(["US"])
        .build()
        .unwrap();
    let mut acc = rt
        .open(
            OpenParams::new(d(2027, 1, 15))
                .with_property("advance", dec!(10_000))
                .with_property("fee_rate", dec!(0.03))
                .with_date("maturity", d(2028, 1, 15)),
        )
        .unwrap();
    let base = rt.calculate_payment(&mut acc, true).unwrap();
    assert_eq!(base.balance, dec!(0));
    let cutoff = rt.payment_cutoff(&acc).unwrap().unwrap();
    assert_eq!(cutoff, d(2028, 1, 18));

    // Grant 2-month payment holiday (Apr & May 2027) -> remaining 10 slots re-solve higher.
    let holiday = AccountRule {
        id: "hol-2m".into(),
        effective_from: d(2027, 4, 15),
        effective_to: Some(d(2027, 6, 15)),
        recorded_on: d(2027, 3, 20),
        action: RuleAction::Suppress {
            kind: RuleKind::Schedule,
            name: "repay".into(),
        },
    };
    let after = rt
        .apply_changes(&mut acc, &[AccountChange::Attach(holiday)], &[])
        .unwrap()
        .solved
        .unwrap();
    assert!(after.payment > base.payment);
    assert_eq!(rt.instalments(&acc).len(), 10);

    let exact = rt
        .calculate_payment_from(&mut acc, d(2027, 4, 15), true)
        .unwrap();
    assert_eq!(exact.balance, dec!(0));

    let mut reopened = round_trip_forecast(&rt, &acc);
    assert_eq!(rt.payment_cutoff(&reopened).unwrap(), Some(d(2028, 1, 18)));
    // Start of shifted cutoff (before EOD maturity instalment) still has the final instalment outstanding.
    rt.forecast(&mut reopened, cutoff).unwrap();
    assert!(rt.position(&reopened, "principal").unwrap() > dec!(0));

    // 1 day past adjusted EOD cutoff (Tue Jan 18) shows exact closing zero and $300 origination fee.
    rt.forecast(&mut reopened, cutoff.tomorrow().unwrap())
        .unwrap();
    assert_eq!(rt.position(&reopened, "principal").unwrap(), dec!(0));
    assert_eq!(
        rt.position(&reopened, "origination_fees").unwrap(),
        dec!(300.00)
    );

    assert_runs_live(
        &rt,
        OpenParams::new(d(2027, 1, 15))
            .with_property("advance", dec!(10_000))
            .with_property("fee_rate", dec!(0.03))
            .with_date("maturity", d(2028, 1, 15)),
        &[],
        None,
        d(2027, 5, 1),
    );
}

// ---------------------------------------------------------------------------
// 10. Auto / Equipment Finance Lease with Residual Buyout
// ---------------------------------------------------------------------------

#[test]
fn product_10_auto_equipment_lease_with_residual() {
    let mut de = Calendar::new("DE", false);
    for yr in [2027, 2028, 2029, 2030] {
        de.add("Neujahr", d(yr, 1, 1));
    }
    de.add("Tag der Arbeit", d(2027, 5, 1));

    let mut p = AccountType::new("equipment_lease");
    for pos in ["lease_receivable", "accrued", "fees_billed"] {
        p.add_position_type(pos);
    }
    p.add_property_type("capex");
    p.add_property_type("down_payment");
    p.add_property_type("monthly_admin_fee");
    p.add_date_type("maturity");
    p.add_rate_type("lease_rate")
        .add_tier(d(2020, 1, 1), Decimal::MAX, dec!(0.06));

    p.add_transaction_type("fund_lease", false)
        .credit("lease_receivable");
    p.add_transaction_type("accrual", true).credit("accrued");
    p.add_transaction_type("cap", false)
        .credit("lease_receivable")
        .debit("accrued");
    p.add_transaction_type("admin_fee", false)
        .credit("lease_receivable")
        .credit("fees_billed");
    p.add_transaction_type("rental", false)
        .debit("lease_receivable");

    p.add_schedule_type(
        ScheduleType::new(
            "init",
            Frequency::Daily,
            EndType::EndDate,
            "1",
            "account.start_date",
        )
        .with_end_date("account.start_date"),
    );
    p.add_schedule_type(ScheduleType::new(
        "daily",
        Frequency::Daily,
        EndType::NoEnd,
        "1",
        "account.start_date",
    ));
    p.add_schedule_type(
        ScheduleType::new(
            "monthly",
            Frequency::Monthly,
            EndType::EndDate,
            "1",
            "account.start_date + months(1)",
        )
        .with_end_date("account.maturity")
        .with_adjustment(BusinessDayCalculation::NextBusinessDayThisMonthOrPrevious)
        .with_calendars(["DE"]),
    );

    p.add_scheduled_transaction(
        "fund",
        "init",
        Timing::StartOfDay,
        "fund_lease",
        "account.capex - account.down_payment",
    );
    p.add_scheduled_transaction(
        "accrual",
        "daily",
        Timing::EndOfDay,
        "accrual",
        "account.lease_receivable * accountType.lease_rate.get_rate(value_date, account.lease_receivable) / 365",
    );
    p.add_scheduled_transaction("cap", "monthly", Timing::EndOfDay, "cap", "account.accrued");
    p.add_scheduled_transaction(
        "admin_fee",
        "monthly",
        Timing::StartOfDay,
        "admin_fee",
        "account.monthly_admin_fee",
    );
    p.add_instalment_type(InstalmentType {
        timing: Timing::StartOfDay,
        schedule: "monthly".into(),
        transaction_type: "rental".into(),
        solve_for_zero: "lease_receivable".into(),
        solve_for_date: "maturity".into(),
    });

    let rt = AccountTypeRuntime::builder(p).calendar(de).build().unwrap();
    let mut acc = rt
        .open(
            OpenParams::new(d(2027, 1, 1))
                .with_property("capex", dec!(50_000))
                .with_property("down_payment", dec!(5_000))
                .with_property("monthly_admin_fee", dec!(15))
                .with_date("maturity", d(2030, 1, 1)),
        )
        .unwrap();
    assert!(!rt.is_schedule_due(&acc, "monthly", d(2027, 5, 1)).unwrap());
    assert!(rt.is_schedule_due(&acc, "monthly", d(2027, 5, 3)).unwrap());
    let cutoff = rt.payment_cutoff(&acc).unwrap().unwrap();
    assert_eq!(cutoff, d(2030, 1, 2)); // Tue Neujahr 2030-01-01 -> Wed 2030-01-02

    rt.fix_instalment(&mut acc, d(2030, 1, 2), dec!(15_000))
        .unwrap();
    let solved = rt.calculate_payment(&mut acc, true).unwrap();
    assert_eq!(solved.last_payment, dec!(15_000));
    assert!(solved.payment > dec!(1000) && solved.payment < dec!(1150));

    let mut reopened = round_trip_forecast(&rt, &acc);
    rt.forecast(&mut reopened, cutoff).unwrap();
    assert_eq!(rt.position(&reopened, "lease_receivable").unwrap(), dec!(0));
    assert_eq!(rt.position(&reopened, "fees_billed").unwrap(), dec!(540));

    // Verify an unscheduled mid-lease external curtailment reduces balance below zero by adjusted maturity.
    let mut extra = BTreeMap::new();
    extra.insert(
        d(2028, 6, 15),
        vec![ext("rental", dec!(5000), d(2028, 6, 15))],
    );
    rt.forecast_with_external(&mut reopened, cutoff, &extra)
        .unwrap();
    assert!(rt.position(&reopened, "lease_receivable").unwrap() < dec!(-5000));

    assert_runs_live(
        &rt,
        OpenParams::new(d(2027, 1, 1))
            .with_property("capex", dec!(50_000))
            .with_property("down_payment", dec!(5_000))
            .with_property("monthly_admin_fee", dec!(15))
            .with_date("maturity", d(2030, 1, 1)),
        &[(d(2030, 1, 2), dec!(15_000))],
        None,
        d(2028, 1, 1),
    );
}

// ---------------------------------------------------------------------------
// 11. Deferred-Interest Promotional Retail Financing
// ---------------------------------------------------------------------------

#[test]
fn product_11_deferred_interest_promo_financing() {
    let mut us = Calendar::new("US", false);
    us.add("Independence Day (Observed)", d(2027, 7, 5)); // Sun Jul 4 + Mon Jul 5 -> Tue Jul 6
    us.add("New Year's Day", d(2028, 1, 1)); // Sat Jan 1 + Sun Jan 2 -> Mon Jan 3

    let mut p = AccountType::new("deferred_interest_promo");
    for pos in [
        "principal",
        "deferred_interest",
        "interest_charged",
        "interest_waived",
    ] {
        p.add_position_type(pos);
    }
    p.add_property_type("purchase_amount");
    p.add_date_type("promo_end");
    p.add_date_type("maturity");
    p.add_rate_type("promo_apr")
        .add_tier(d(2027, 1, 1), Decimal::MAX, dec!(0.219));

    p.add_transaction_type("purchase", false)
        .credit("principal");
    p.add_transaction_type("accrual", true)
        .credit("deferred_interest");
    p.add_transaction_type("cap_deferred", false)
        .credit("principal")
        .credit("interest_charged")
        .debit("deferred_interest");
    p.add_transaction_type("waive_deferred", false)
        .credit("interest_waived")
        .debit("deferred_interest");
    p.add_transaction_type("repay", false).debit("principal");

    p.add_schedule_type(
        ScheduleType::new(
            "init",
            Frequency::Daily,
            EndType::EndDate,
            "1",
            "account.start_date",
        )
        .with_end_date("account.start_date"),
    );
    p.add_schedule_type(ScheduleType::new(
        "daily",
        Frequency::Daily,
        EndType::NoEnd,
        "1",
        "account.start_date",
    ));
    p.add_schedule_type(
        ScheduleType::new(
            "promo_check",
            Frequency::Daily,
            EndType::EndDate,
            "1",
            "account.promo_end",
        )
        .with_end_date("account.promo_end")
        .with_adjustment(BusinessDayCalculation::NextBusinessDay),
    );
    p.add_schedule_type(
        ScheduleType::new(
            "monthly",
            Frequency::Monthly,
            EndType::EndDate,
            "1",
            "account.start_date + months(1)",
        )
        .with_end_date("account.maturity")
        .with_adjustment(BusinessDayCalculation::NextBusinessDay),
    );

    p.add_scheduled_transaction(
        "purchase",
        "init",
        Timing::StartOfDay,
        "purchase",
        "account.purchase_amount",
    );
    p.add_scheduled_transaction(
        "accrual",
        "daily",
        Timing::EndOfDay,
        "accrual",
        "max(0, account.principal) * accountType.promo_apr.get_rate(value_date, account.principal) / 365",
    );
    p.add_scheduled_transaction(
        "cap_def",
        "promo_check",
        Timing::EndOfDay,
        "cap_deferred",
        "account.principal > 0 ? account.deferred_interest : 0",
    );
    p.add_scheduled_transaction(
        "waive_def",
        "promo_check",
        Timing::EndOfDay,
        "waive_deferred",
        "account.principal <= 0 ? account.deferred_interest : 0",
    );
    p.add_scheduled_transaction(
        "post_promo_cap",
        "monthly",
        Timing::EndOfDay,
        "cap_deferred",
        "value_date > account.promo_end ? account.deferred_interest : 0",
    );
    p.add_instalment_type(InstalmentType {
        timing: Timing::StartOfDay,
        schedule: "monthly".into(),
        transaction_type: "repay".into(),
        solve_for_zero: "principal".into(),
        solve_for_date: "maturity".into(),
    });

    let rt = AccountTypeRuntime::builder(p)
        .calendar(us)
        .default_calendars(["US"])
        .build()
        .unwrap();
    let promo_dates = [
        d(2027, 2, 1),
        d(2027, 3, 1),
        d(2027, 4, 1),
        d(2027, 5, 3), // Sat May 1 -> Mon May 3
        d(2027, 6, 1),
        d(2027, 7, 1),
    ];

    // Scenario A: Paid in full by promo_end (Sun Jul 4 -> Tue Jul 6 after Independence Day observed) -> waived!
    let mut acc_waived = rt
        .open(
            OpenParams::new(d(2027, 1, 1))
                .with_property("purchase_amount", dec!(1200))
                .with_date("promo_end", d(2027, 7, 4))
                .with_date("maturity", d(2028, 1, 1)),
        )
        .unwrap();
    assert!(
        !rt.is_schedule_due(&acc_waived, "promo_check", d(2027, 7, 5))
            .unwrap()
    );
    assert!(
        rt.is_schedule_due(&acc_waived, "promo_check", d(2027, 7, 6))
            .unwrap()
    );
    for dt in promo_dates {
        rt.fix_instalment(&mut acc_waived, dt, dec!(200)).unwrap();
    }
    rt.forecast(&mut acc_waived, d(2027, 7, 7)).unwrap();
    assert_eq!(rt.position(&acc_waived, "principal").unwrap(), dec!(0));
    assert_eq!(
        rt.position(&acc_waived, "interest_charged").unwrap(),
        dec!(0)
    );
    assert_eq!(
        rt.position(&acc_waived, "deferred_interest").unwrap(),
        dec!(0)
    );
    assert!(rt.position(&acc_waived, "interest_waived").unwrap() > dec!(70));

    // Scenario B: Smaller $100/mo payments leave $600 on Jul 6 promo_check -> deferred interest capitalises.
    let mut acc_cap = rt
        .open(
            OpenParams::new(d(2027, 1, 1))
                .with_property("purchase_amount", dec!(1200))
                .with_date("promo_end", d(2027, 7, 4))
                .with_date("maturity", d(2028, 1, 1)),
        )
        .unwrap();
    for dt in promo_dates {
        rt.fix_instalment(&mut acc_cap, dt, dec!(100)).unwrap();
    }
    let solved = rt
        .calculate_payment_from(&mut acc_cap, d(2027, 8, 2), true)
        .unwrap();
    assert!(solved.payment > dec!(120));
    assert_eq!(solved.balance, dec!(0));

    let mut reopened = round_trip_forecast(&rt, &acc_cap);
    let cutoff = rt.payment_cutoff(&reopened).unwrap().unwrap();
    assert_eq!(cutoff, d(2028, 1, 3)); // Sat New Year's Day 2028-01-01 -> Mon 2028-01-03
    rt.forecast(&mut reopened, cutoff).unwrap();
    assert_eq!(rt.position(&reopened, "principal").unwrap(), dec!(0));
    assert_eq!(rt.position(&reopened, "interest_waived").unwrap(), dec!(0));
    assert!(rt.position(&reopened, "interest_charged").unwrap() > dec!(100));

    let fixes: Vec<(Date, Decimal)> = promo_dates.iter().map(|&dt| (dt, dec!(100))).collect();
    assert_runs_live(
        &rt,
        OpenParams::new(d(2027, 1, 1))
            .with_property("purchase_amount", dec!(1200))
            .with_date("promo_end", d(2027, 7, 4))
            .with_date("maturity", d(2028, 1, 1)),
        &fixes,
        Some(d(2027, 8, 2)),
        d(2027, 9, 1),
    );
}

// ---------------------------------------------------------------------------
// 12. Student Loan with Grace Period & Capitalised In-School Interest
// ---------------------------------------------------------------------------

#[test]
fn product_12_student_loan_grace_and_capitalisation() {
    let mut us = Calendar::new("US", false);
    us.add("Labor Day", d(2029, 9, 3)); // Sat Sep 1, 2029 maturity + Sun + Mon Labor Day -> Tue Sep 4

    let mut p = AccountType::new("student_loan");
    for pos in ["principal", "accrued", "capitalised"] {
        p.add_position_type(pos);
    }
    p.add_property_type("advance");
    p.add_date_type("repayment_start");
    p.add_date_type("maturity");
    p.add_rate_type("interest")
        .add_tier(d(2020, 1, 1), Decimal::MAX, dec!(0.05475));

    p.add_transaction_type("disburse", false)
        .credit("principal");
    p.add_transaction_type("accrual", true).credit("accrued");
    p.add_transaction_type("cap", false)
        .credit("principal")
        .credit("capitalised")
        .debit("accrued");
    p.add_transaction_type("repay", false).debit("principal");

    p.add_schedule_type(
        ScheduleType::new(
            "init",
            Frequency::Daily,
            EndType::EndDate,
            "1",
            "account.start_date",
        )
        .with_end_date("account.start_date"),
    );
    p.add_schedule_type(ScheduleType::new(
        "daily",
        Frequency::Daily,
        EndType::NoEnd,
        "1",
        "account.start_date",
    ));
    p.add_schedule_type(
        ScheduleType::new(
            "grace_cap",
            Frequency::Daily,
            EndType::EndDate,
            "1",
            "account.repayment_start",
        )
        .with_end_date("account.repayment_start")
        .with_adjustment(BusinessDayCalculation::NextBusinessDay),
    );
    p.add_schedule_type(
        ScheduleType::new(
            "repay",
            Frequency::Monthly,
            EndType::EndDate,
            "1",
            "account.repayment_start + months(1)",
        )
        .with_end_date("account.maturity")
        .with_adjustment(BusinessDayCalculation::NextBusinessDay),
    );

    p.add_scheduled_transaction(
        "disburse",
        "init",
        Timing::StartOfDay,
        "disburse",
        "account.advance",
    );
    p.add_scheduled_transaction(
        "accrual",
        "daily",
        Timing::EndOfDay,
        "accrual",
        "account.principal * accountType.interest.get_rate(value_date, account.principal) / 365",
    );
    p.add_scheduled_transaction(
        "grace_cap",
        "grace_cap",
        Timing::StartOfDay,
        "cap",
        "account.accrued",
    );
    p.add_scheduled_transaction(
        "repay_cap",
        "repay",
        Timing::EndOfDay,
        "cap",
        "account.accrued",
    );
    p.add_instalment_type(InstalmentType {
        timing: Timing::StartOfDay,
        schedule: "repay".into(),
        transaction_type: "repay".into(),
        solve_for_zero: "principal".into(),
        solve_for_date: "maturity".into(),
    });

    let rt = AccountTypeRuntime::builder(p)
        .calendar(us)
        .default_calendars(["US"])
        .build()
        .unwrap();
    let mut acc = rt
        .open(
            OpenParams::new(d(2025, 9, 1))
                .with_property("advance", dec!(20_000))
                .with_date("repayment_start", d(2026, 3, 1))
                .with_date("maturity", d(2029, 9, 1)),
        )
        .unwrap();
    assert!(
        !rt.is_schedule_due(&acc, "grace_cap", d(2026, 3, 1))
            .unwrap()
    );
    assert!(
        rt.is_schedule_due(&acc, "grace_cap", d(2026, 3, 2))
            .unwrap()
    );
    let initial = rt.calculate_payment(&mut acc, true).unwrap();
    assert_eq!(rt.payment_cutoff(&acc).unwrap(), Some(d(2029, 9, 4)));

    // Extend grace period by 3 months (effective 2025-12-01) -> grace_cap & repay shift together.
    let ext = rt
        .apply_changes(
            &mut acc,
            &[AccountChange::Date {
                name: "repayment_start".into(),
                from: d(2025, 12, 1),
                value: d(2026, 6, 1),
            }],
            &[],
        )
        .unwrap();
    let extended = ext.solved.unwrap();
    assert!(extended.payment > initial.payment);
    assert_eq!(rt.instalments(&acc)[0].0, d(2026, 7, 1));

    let exact = rt
        .calculate_payment_from(&mut acc, d(2025, 12, 1), true)
        .unwrap();
    assert_eq!(exact.balance, dec!(0));

    let mut reopened = round_trip_forecast(&rt, &acc);
    // Check grace capitalisation happens right on extended repayment_start (2026-06-01 StartOfDay).
    rt.forecast(&mut reopened, d(2026, 6, 1)).unwrap();
    // 273 days (Sep 1..May 31) * $3/day = $819.00 grace interest capitalised.
    assert_eq!(rt.position(&reopened, "capitalised").unwrap(), dec!(819.00));
    assert_eq!(
        rt.position(&reopened, "principal").unwrap(),
        dec!(20_819.00)
    );

    let cutoff = rt.payment_cutoff(&reopened).unwrap().unwrap();
    assert_eq!(cutoff, d(2029, 9, 4));
    rt.forecast(&mut reopened, cutoff).unwrap();
    assert_eq!(rt.position(&reopened, "principal").unwrap(), dec!(0));

    assert_runs_live(
        &rt,
        OpenParams::new(d(2025, 9, 1))
            .with_property("advance", dec!(20_000))
            .with_date("repayment_start", d(2026, 3, 1))
            .with_date("maturity", d(2029, 9, 1)),
        &[],
        None,
        d(2026, 6, 1),
    );
}

// ---------------------------------------------------------------------------
// 13. Overdraft Facility with Credit Limit Constraint & Tiered Usage Fee
// ---------------------------------------------------------------------------

#[test]
fn product_13_overdraft_facility_constraint_and_tiered_fee() {
    let mut gb = Calendar::new("GB", false);
    gb.add("Spring Bank Holiday", d(2027, 5, 31)); // Monday month-end UK bank holiday

    let mut p = AccountType::new("overdraft_facility");
    for pos in ["balance", "debit_interest", "fees"] {
        p.add_position_type(pos);
    }
    p.add_property_type("overdraft_limit");
    p.add_rate_type("overdraft_apr")
        .add_tier(d(2027, 1, 1), dec!(1_000_000), dec!(0.146));
    let ufee = p.add_rate_type("usage_fee");
    ufee.add_tier(d(2027, 1, 1), dec!(500), dec!(0));
    ufee.add_tier(d(2027, 1, 1), dec!(50_000), dec!(0.01));

    p.add_transaction_type("deposit", false).credit("balance");
    p.add_transaction_type("withdrawal", false).debit("balance");
    p.add_transaction_type("od_interest", true)
        .credit("debit_interest");
    p.add_transaction_type("cap_od_interest", false)
        .debit("balance")
        .debit("debit_interest")
        .frozen();
    p.add_transaction_type("draw_fee", false)
        .debit("balance")
        .credit("fees");
    p.add_constraint(
        "within_limit",
        "account.balance >= -account.overdraft_limit",
        "overdraft_limit_exceeded",
    );

    p.add_schedule_type(ScheduleType::new(
        "daily",
        Frequency::Daily,
        EndType::NoEnd,
        "1",
        "account.start_date",
    ));
    p.add_schedule_type(
        ScheduleType::new(
            "month_end",
            Frequency::Monthly,
            EndType::NoEnd,
            "1",
            "account.start_date",
        )
        .with_day_of_month("31")
        .with_adjustment(BusinessDayCalculation::PreviousBusinessDay)
        .with_calendars(["GB"]),
    );
    p.add_scheduled_transaction(
        "od_accrual",
        "daily",
        Timing::EndOfDay,
        "od_interest",
        "max(0, -account.balance) * accountType.overdraft_apr.get_rate(value_date, max(0, -account.balance)) / 365",
    );
    p.add_scheduled_transaction(
        "cap_od",
        "month_end",
        Timing::EndOfDay,
        "cap_od_interest",
        "account.debit_interest",
    );
    p.add_trigger_transaction(
        "usage_fee_trig",
        "withdrawal",
        "draw_fee",
        "accountType.usage_fee.get_fee(value_date, 0, transaction.amount)",
    );

    let rt = AccountTypeRuntime::builder(p).calendar(gb).build().unwrap();
    let mut acc = rt
        .open_live(OpenParams::new(d(2027, 1, 1)).with_property(
            "overdraft_limit",
            PropertyValue::dated([(d(2027, 1, 1), dec!(1000))]),
        ))
        .unwrap();
    assert!(
        rt.is_schedule_due(&acc, "month_end", d(2027, 1, 29))
            .unwrap()
    );
    assert!(
        !rt.is_schedule_due(&acc, "month_end", d(2027, 1, 31))
            .unwrap()
    );
    assert!(
        rt.is_schedule_due(&acc, "month_end", d(2027, 5, 28))
            .unwrap()
    );
    assert!(
        !rt.is_schedule_due(&acc, "month_end", d(2027, 5, 31))
            .unwrap()
    );

    // $400 draw falls in 0% fee tier; repay back to 0.
    assert_eq!(
        rt.post(&mut acc, &ext("withdrawal", dec!(400), d(2027, 1, 1)))
            .unwrap(),
        PostOutcome::Posted
    );
    assert_eq!(rt.position(&acc, "fees").unwrap(), dec!(0));
    assert_eq!(rt.position(&acc, "balance").unwrap(), dec!(-400));
    rt.post(&mut acc, &ext("deposit", dec!(400), d(2027, 1, 1)))
        .unwrap();
    rt.take_postings(&mut acc).unwrap();

    // $1,000 draw triggers $5 fee -> -1,005 < -1,000 -> rolled back atomically!
    assert!(matches!(
        rt.post(&mut acc, &ext("withdrawal", dec!(1000), d(2027, 1, 1))).unwrap(),
        PostOutcome::Rejected { ref reason, .. } if reason == "overdraft_limit_exceeded"
    ));
    assert_eq!(rt.position(&acc, "balance").unwrap(), dec!(0));
    assert_eq!(rt.position(&acc, "fees").unwrap(), dec!(0));

    // Temporary limit increase to $2,000 allows $1,000 draw + $5 fee.
    rt.apply_changes(
        &mut acc,
        &[AccountChange::Property {
            name: "overdraft_limit".into(),
            from: d(2027, 1, 1),
            value: dec!(2000),
        }],
        &[],
    )
    .unwrap();
    assert_eq!(
        rt.post(&mut acc, &ext("withdrawal", dec!(1000), d(2027, 1, 1)))
            .unwrap(),
        PostOutcome::Posted
    );
    assert_eq!(rt.position(&acc, "balance").unwrap(), dec!(-1005));
    assert_eq!(rt.position(&acc, "fees").unwrap(), dec!(5));

    // 10 days * 1005 * 0.146 / 365 = 4.02.
    rt.advance(&mut acc, d(2027, 1, 11)).unwrap();
    assert_eq!(rt.position(&acc, "debit_interest").unwrap(), dec!(4.02));
    rt.take_postings(&mut acc).unwrap();

    // Save/load state and advance through adjusted Jan month-end (Fri Jan 29) to Feb 1.
    let mut loaded = round_trip_live(&rt, &acc);
    rt.advance(&mut loaded, d(2027, 2, 1)).unwrap();
    let cap_postings = rt.take_postings(&mut loaded).unwrap();
    let cap = by_type(&rt, &cap_postings, "cap_od_interest")[0];
    // 29 days (Jan 1..29) * 1005 * 0.0004 = 11.658 -> 11.66 capitalised on Fri Jan 29 (-1016.66 balance);
    // -0.002 rounding residual + Jan 30..31 (2d * 1016.66 * 0.0004 = 0.813328) = 0.811328 in debit_interest.
    assert_eq!(cap.value_date, d(2027, 1, 29));
    assert_eq!(cap.amount, dec!(11.66));
    assert_eq!(rt.position(&loaded, "balance").unwrap(), dec!(-1016.66));
    assert_eq!(
        rt.position(&loaded, "debit_interest").unwrap(),
        dec!(0.811328)
    );
}

// ---------------------------------------------------------------------------
// 14. TSYS-Style Revolving Credit Card (7 Multi-Scenario Tests)
// ---------------------------------------------------------------------------

fn tsys_credit_card_product(max_back_value_days: u32) -> AccountType {
    let mut p = AccountType::new("tsys_credit_card");
    p.max_back_value_days = max_back_value_days;
    for pos in [
        "purchases",
        "cash_advances",
        "balance_transfers",
        "billed_interest",
        "fees",
        "payment_clearing",
        "accrued_purchase_interest",
        "accrued_cash_interest",
        "accrued_bt_interest",
        "statement_balance",
        "cycle_payments",
    ] {
        p.add_position_type(pos);
    }
    p.add_property_type("credit_limit");
    p.add_property_type("min_due_floor");
    p.add_rate_type("purchase_apr")
        .add_tier(d(2027, 1, 1), dec!(1_000_000), dec!(0.1825)); // 0.05%/day
    p.add_rate_type("cash_apr")
        .add_tier(d(2027, 1, 1), dec!(1_000_000), dec!(0.2555)); // 0.07%/day
    p.add_rate_type("bt_apr")
        .add_tier(d(2027, 1, 1), dec!(1_000_000), dec!(0.1460)); // 0.04%/day
    p.add_rate_type("cash_advance_fee")
        .add_tier(d(2027, 1, 1), dec!(1_000_000), dec!(0.03));

    p.add_transaction_type("purchase", false)
        .credit("purchases")
        .validate("transaction.amount > 0", "positive_amount");
    p.add_transaction_type("cash_advance", false)
        .credit("cash_advances")
        .validate("transaction.amount > 0", "positive_amount");
    p.add_transaction_type("balance_transfer", false)
        .credit("balance_transfers")
        .validate("transaction.amount > 0", "positive_amount");
    p.add_transaction_type("cash_adv_fee", false).credit("fees");
    p.add_transaction_type("late_fee", false)
        .credit("fees")
        .frozen();
    p.add_transaction_type("payment", false)
        .credit("payment_clearing")
        .credit("cycle_payments")
        .validate("transaction.amount > 0", "positive_amount");

    p.add_transaction_type("pay_billed_interest", false)
        .debit("billed_interest")
        .debit("payment_clearing");
    p.add_transaction_type("pay_fees", false)
        .debit("fees")
        .debit("payment_clearing");
    p.add_transaction_type("pay_cash", false)
        .debit("cash_advances")
        .debit("payment_clearing");
    p.add_transaction_type("pay_purchases", false)
        .debit("purchases")
        .debit("payment_clearing");
    p.add_transaction_type("pay_bt", false)
        .debit("balance_transfers")
        .debit("payment_clearing");

    p.add_transaction_type("accrue_purch", true)
        .credit("accrued_purchase_interest");
    p.add_transaction_type("accrue_cash", true)
        .credit("accrued_cash_interest");
    p.add_transaction_type("accrue_bt", true)
        .credit("accrued_bt_interest");
    p.add_transaction_type("cap_purch_int", false)
        .credit("billed_interest")
        .debit("accrued_purchase_interest")
        .frozen();
    p.add_transaction_type("waive_purch_int", true)
        .debit("accrued_purchase_interest")
        .internal();
    p.add_transaction_type("cap_cash_int", false)
        .credit("billed_interest")
        .debit("accrued_cash_interest")
        .frozen();
    p.add_transaction_type("cap_bt_int", false)
        .credit("billed_interest")
        .debit("accrued_bt_interest")
        .frozen();
    p.add_transaction_type("snapshot_stmt", false)
        .set("statement_balance")
        .internal();
    p.add_transaction_type("reset_cycle_pmt", false)
        .set("cycle_payments")
        .internal();

    p.add_constraint(
        "credit_limit",
        "account.purchases + account.cash_advances + account.balance_transfers + account.fees + account.billed_interest <= account.credit_limit",
        "credit_limit_exceeded",
    );

    p.add_trigger_transaction(
        "cash_fee",
        "cash_advance",
        "cash_adv_fee",
        "max(10, accountType.cash_advance_fee.get_fee(value_date, 0, transaction.amount))",
    );
    p.add_trigger_transaction(
        "alloc_1_int",
        "payment",
        "pay_billed_interest",
        "min(account.payment_clearing, max(0, account.billed_interest))",
    );
    p.add_trigger_transaction(
        "alloc_2_fee",
        "payment",
        "pay_fees",
        "min(account.payment_clearing, max(0, account.fees))",
    );
    p.add_trigger_transaction(
        "alloc_3_cash",
        "payment",
        "pay_cash",
        "min(account.payment_clearing, max(0, account.cash_advances))",
    );
    p.add_trigger_transaction(
        "alloc_4_purch",
        "payment",
        "pay_purchases",
        "min(account.payment_clearing, max(0, account.purchases))",
    );
    p.add_trigger_transaction(
        "alloc_5_bt",
        "payment",
        "pay_bt",
        "min(account.payment_clearing, max(0, account.balance_transfers))",
    );

    p.add_schedule_type(ScheduleType::new(
        "daily",
        Frequency::Daily,
        EndType::NoEnd,
        "1",
        "account.start_date",
    ));
    p.add_schedule_type(
        ScheduleType::new(
            "cycle_cut",
            Frequency::Monthly,
            EndType::NoEnd,
            "1",
            "account.start_date",
        )
        .with_day_of_month("31"),
    );
    p.add_schedule_type(
        ScheduleType::new(
            "due_date",
            Frequency::Monthly,
            EndType::NoEnd,
            "1",
            "account.start_date + months(1) + days(14)",
        )
        .with_adjustment(BusinessDayCalculation::NextBusinessDay),
    );

    p.add_scheduled_transaction(
        "accrue_purch",
        "daily",
        Timing::EndOfDay,
        "accrue_purch",
        "account.purchases * accountType.purchase_apr.get_rate(value_date, account.purchases) / 365",
    );
    p.add_scheduled_transaction(
        "accrue_cash",
        "daily",
        Timing::EndOfDay,
        "accrue_cash",
        "account.cash_advances * accountType.cash_apr.get_rate(value_date, account.cash_advances) / 365",
    );
    p.add_scheduled_transaction(
        "accrue_bt",
        "daily",
        Timing::EndOfDay,
        "accrue_bt",
        "account.balance_transfers * accountType.bt_apr.get_rate(value_date, account.balance_transfers) / 365",
    );
    p.add_scheduled_transaction(
        "cap_purch",
        "cycle_cut",
        Timing::EndOfDay,
        "cap_purch_int",
        "account.cycle_payments < account.statement_balance ? account.accrued_purchase_interest : 0",
    );
    p.add_scheduled_transaction(
        "waive_purch",
        "cycle_cut",
        Timing::EndOfDay,
        "waive_purch_int",
        "account.cycle_payments >= account.statement_balance ? account.accrued_purchase_interest : 0",
    );
    p.add_scheduled_transaction(
        "cap_cash",
        "cycle_cut",
        Timing::EndOfDay,
        "cap_cash_int",
        "account.accrued_cash_interest",
    );
    p.add_scheduled_transaction(
        "cap_bt",
        "cycle_cut",
        Timing::EndOfDay,
        "cap_bt_int",
        "account.accrued_bt_interest",
    );
    p.add_scheduled_transaction(
        "snap_stmt",
        "cycle_cut",
        Timing::EndOfDay,
        "snapshot_stmt",
        "account.purchases + account.cash_advances + account.balance_transfers + account.fees + account.billed_interest",
    );
    p.add_scheduled_transaction(
        "reset_pmt",
        "cycle_cut",
        Timing::EndOfDay,
        "reset_cycle_pmt",
        "0",
    );
    p.add_scheduled_transaction(
        "late_fee",
        "due_date",
        Timing::EndOfDay,
        "late_fee",
        "account.statement_balance > 0 && account.cycle_payments < min(account.statement_balance, max(account.min_due_floor, round(account.statement_balance * 0.03, 2))) ? 35 : 0",
    );
    p
}

fn tsys_runtime(max_back_value_days: u32) -> AccountTypeRuntime {
    let mut us = Calendar::new("US", false);
    us.add("Presidents' Day", d(2027, 2, 15)); // Mon holiday -> Feb 15 due date shifts to Tue Feb 16
    AccountTypeRuntime::builder(tsys_credit_card_product(max_back_value_days))
        .calendar(us)
        .default_calendars(["US"])
        .build()
        .unwrap()
}

fn open_tsys(rt: &AccountTypeRuntime, credit_limit: Decimal) -> LiveAccount {
    rt.open_live(
        OpenParams::new(d(2027, 1, 1))
            .with_property(
                "credit_limit",
                PropertyValue::dated([(d(2027, 1, 1), credit_limit)]),
            )
            .with_property("min_due_floor", dec!(25)),
    )
    .unwrap()
}

#[test]
fn product_14_tsys_paid_in_full_grace_period() {
    let rt = tsys_runtime(0);
    let mut acc = open_tsys(&rt, dec!(2500));

    // Cycle 1: $1,000 purchase -> Jan 31 cycle cut waives purchase interest, statement_balance = 1,000.
    rt.post(&mut acc, &ext("purchase", dec!(1000), d(2027, 1, 1)))
        .unwrap();
    rt.advance(&mut acc, d(2027, 2, 1)).unwrap();
    assert_eq!(rt.position(&acc, "billed_interest").unwrap(), dec!(0));
    assert_eq!(
        rt.position(&acc, "accrued_purchase_interest").unwrap(),
        dec!(0)
    );
    assert_eq!(rt.position(&acc, "statement_balance").unwrap(), dec!(1000));

    // Cycle 2: $500 new purchase on Feb 5, customer pays $1,000 (full Cycle 1 statement) on Feb 15.
    rt.advance(&mut acc, d(2027, 2, 5)).unwrap();
    rt.post(&mut acc, &ext("purchase", dec!(500), d(2027, 2, 5)))
        .unwrap();
    rt.advance(&mut acc, d(2027, 2, 15)).unwrap();
    rt.post(&mut acc, &ext("payment", dec!(1000), d(2027, 2, 15)))
        .unwrap();

    // Feb 28 cycle cut: cycle_payments (1000) >= statement_balance (1000) -> grace preserved, $0 billed interest!
    rt.advance(&mut acc, d(2027, 3, 1)).unwrap();
    assert_eq!(rt.position(&acc, "billed_interest").unwrap(), dec!(0));
    assert_eq!(
        rt.position(&acc, "accrued_purchase_interest").unwrap(),
        dec!(0)
    );
    assert_eq!(rt.position(&acc, "purchases").unwrap(), dec!(500));
    assert_eq!(rt.position(&acc, "statement_balance").unwrap(), dec!(500));
    assert_eq!(rt.position(&acc, "fees").unwrap(), dec!(0));
}

#[test]
fn product_14_tsys_revolving_cycle_loses_grace() {
    let rt = tsys_runtime(0);
    let mut acc = open_tsys(&rt, dec!(2500));

    // Cycle 1: $1,000 purchase -> statement_balance = 1,000.
    rt.post(&mut acc, &ext("purchase", dec!(1000), d(2027, 1, 1)))
        .unwrap();
    rt.advance(&mut acc, d(2027, 2, 1)).unwrap();
    assert_eq!(rt.position(&acc, "statement_balance").unwrap(), dec!(1000));

    // Cycle 2: Partial $200 payment on Feb 10 (< $1,000 statement_balance, >= $30 min due).
    rt.advance(&mut acc, d(2027, 2, 10)).unwrap();
    rt.post(&mut acc, &ext("payment", dec!(200), d(2027, 2, 10)))
        .unwrap();
    assert_eq!(rt.position(&acc, "purchases").unwrap(), dec!(800));

    // Feb 28 cycle cut: 9d * 1000 * 0.0005 (4.50) + 19d * 800 * 0.0005 (7.60) = 12.10 capitalised.
    rt.advance(&mut acc, d(2027, 3, 1)).unwrap();
    assert_eq!(rt.position(&acc, "billed_interest").unwrap(), dec!(12.10));
    assert_eq!(
        rt.position(&acc, "accrued_purchase_interest").unwrap(),
        dec!(0)
    );
    assert_eq!(
        rt.position(&acc, "statement_balance").unwrap(),
        dec!(812.10)
    );
    assert_eq!(rt.position(&acc, "fees").unwrap(), dec!(0));

    // Cycle 3: Paying the full Cycle 2 statement ($812.10) clears interest & purchases and restores grace!
    rt.advance(&mut acc, d(2027, 3, 5)).unwrap();
    rt.post(&mut acc, &ext("payment", dec!(812.10), d(2027, 3, 5)))
        .unwrap();
    rt.advance(&mut acc, d(2027, 4, 1)).unwrap();
    assert_eq!(rt.position(&acc, "billed_interest").unwrap(), dec!(0));
    assert_eq!(rt.position(&acc, "purchases").unwrap(), dec!(0));
    assert_eq!(rt.position(&acc, "statement_balance").unwrap(), dec!(0));
}

#[test]
fn product_14_tsys_cash_advance_immediate_accrual_and_fee() {
    let rt = tsys_runtime(0);
    let mut acc = open_tsys(&rt, dec!(2500));

    // Skip Jan, start Cycle 2 with $0 statement_balance; cash advances STILL have no grace period.
    rt.advance(&mut acc, d(2027, 2, 1)).unwrap();
    rt.post(&mut acc, &ext("cash_advance", dec!(500), d(2027, 2, 1)))
        .unwrap();
    // 3% of 500 = $15 > $10 min fee.
    assert_eq!(rt.position(&acc, "fees").unwrap(), dec!(15));

    rt.advance(&mut acc, d(2027, 2, 15)).unwrap();
    rt.post(&mut acc, &ext("cash_advance", dec!(100), d(2027, 2, 15)))
        .unwrap();
    // 3% of 100 = $3 -> floored at $10 min fee -> total fees $25.
    assert_eq!(rt.position(&acc, "fees").unwrap(), dec!(25));

    // Feb 28 cycle cut: 14d * 500 * 0.0007 (4.90) + 14d * 600 * 0.0007 (5.88) = 10.78.
    rt.advance(&mut acc, d(2027, 3, 1)).unwrap();
    assert_eq!(rt.position(&acc, "billed_interest").unwrap(), dec!(10.78));
    assert_eq!(rt.position(&acc, "cash_advances").unwrap(), dec!(600));
}

#[test]
fn product_14_tsys_5_stage_payment_waterfall() {
    let rt = tsys_runtime(0);
    let mut acc = open_tsys(&rt, dec!(5000));

    // Cycle 1: $200 cash advance ($10 fee), $300 purchase, $400 balance transfer on Jan 1.
    rt.post(&mut acc, &ext("cash_advance", dec!(200), d(2027, 1, 1)))
        .unwrap();
    rt.post(&mut acc, &ext("purchase", dec!(300), d(2027, 1, 1)))
        .unwrap();
    rt.post(&mut acc, &ext("balance_transfer", dec!(400), d(2027, 1, 1)))
        .unwrap();

    // Jan 31 cycle cut: cash interest = 31*200*0.0007 = 4.34; BT interest = 31*400*0.0004 = 4.96 -> 9.30 billed_interest.
    rt.advance(&mut acc, d(2027, 2, 1)).unwrap();
    assert_eq!(rt.position(&acc, "billed_interest").unwrap(), dec!(9.30));
    assert_eq!(rt.position(&acc, "fees").unwrap(), dec!(10));
    assert_eq!(rt.position(&acc, "cash_advances").unwrap(), dec!(200));
    assert_eq!(rt.position(&acc, "purchases").unwrap(), dec!(300));
    assert_eq!(rt.position(&acc, "balance_transfers").unwrap(), dec!(400));

    // Non-positive payment is rejected cleanly.
    assert!(matches!(
        rt.post(&mut acc, &ext("payment", dec!(0), d(2027, 2, 1))).unwrap(),
        PostOutcome::Rejected { ref reason, .. } if reason == "positive_amount"
    ));

    // Stage 1 -> 2: Pay $15.00 -> clears $9.30 billed_interest, $5.70 toward fees (leaving $4.30 fees).
    rt.post(&mut acc, &ext("payment", dec!(15.00), d(2027, 2, 1)))
        .unwrap();
    assert_eq!(rt.position(&acc, "billed_interest").unwrap(), dec!(0));
    assert_eq!(rt.position(&acc, "fees").unwrap(), dec!(4.30));
    assert_eq!(rt.position(&acc, "cash_advances").unwrap(), dec!(200));
    assert_eq!(rt.position(&acc, "payment_clearing").unwrap(), dec!(0));

    // Stage 2 -> 3: Pay $104.30 -> clears remaining $4.30 fees, $100 toward cash_advances.
    rt.post(&mut acc, &ext("payment", dec!(104.30), d(2027, 2, 1)))
        .unwrap();
    assert_eq!(rt.position(&acc, "fees").unwrap(), dec!(0));
    assert_eq!(rt.position(&acc, "cash_advances").unwrap(), dec!(100));
    assert_eq!(rt.position(&acc, "purchases").unwrap(), dec!(300));

    // Stage 3 -> 4: Pay $250.00 -> clears remaining $100 cash_advances, $150 toward purchases.
    rt.post(&mut acc, &ext("payment", dec!(250.00), d(2027, 2, 1)))
        .unwrap();
    assert_eq!(rt.position(&acc, "cash_advances").unwrap(), dec!(0));
    assert_eq!(rt.position(&acc, "purchases").unwrap(), dec!(150));
    assert_eq!(rt.position(&acc, "balance_transfers").unwrap(), dec!(400));

    // Stage 4 -> 5 + Excess credit: Pay $600.00 -> clears $150 purchases, $400 BT, leaves $50.00 on payment_clearing.
    rt.post(&mut acc, &ext("payment", dec!(600.00), d(2027, 2, 1)))
        .unwrap();
    assert_eq!(rt.position(&acc, "purchases").unwrap(), dec!(0));
    assert_eq!(rt.position(&acc, "balance_transfers").unwrap(), dec!(0));
    assert_eq!(rt.position(&acc, "payment_clearing").unwrap(), dec!(50.00));
}

#[test]
fn product_14_tsys_zero_pct_bt_promo_auto_expiry() {
    let rt = tsys_runtime(0);
    let mut acc = open_tsys(&rt, dec!(5000));

    let bt_promo = AccountRule {
        id: "bt-0pct".into(),
        effective_from: d(2027, 2, 1),
        effective_to: Some(d(2027, 3, 1)),
        recorded_on: d(2027, 2, 1),
        action: RuleAction::Replace(RuleBody::Rate {
            name: "bt_apr".into(),
            tiers: vec![RateTier {
                from: dec!(0),
                to: dec!(1_000_000),
                rate: dec!(0),
            }],
        }),
    };
    rt.apply_changes(&mut acc, &[AccountChange::Attach(bt_promo)], &[])
        .unwrap();

    rt.advance(&mut acc, d(2027, 2, 1)).unwrap();
    rt.post(
        &mut acc,
        &ext("balance_transfer", dec!(1000), d(2027, 2, 1)),
    )
    .unwrap();

    // All of February is at 0% -> $0 BT interest billed on Feb 28.
    rt.advance(&mut acc, d(2027, 3, 1)).unwrap();
    assert_eq!(rt.position(&acc, "billed_interest").unwrap(), dec!(0));
    assert_eq!(rt.position(&acc, "accrued_bt_interest").unwrap(), dec!(0));

    // March 1 onwards automatically reverts to standard 14.60% BT APR (0.04%/day * 31d = $12.40).
    rt.advance(&mut acc, d(2027, 4, 1)).unwrap();
    assert_eq!(rt.position(&acc, "billed_interest").unwrap(), dec!(12.40));
}

#[test]
fn product_14_tsys_credit_limit_property_increase_and_save_load() {
    let rt = tsys_runtime(0);
    let mut acc = open_tsys(&rt, dec!(2500));

    assert_eq!(
        rt.post(&mut acc, &ext("purchase", dec!(2000), d(2027, 1, 1)))
            .unwrap(),
        PostOutcome::Posted
    );

    // Over-limit purchase fails atomically without altering purchases.
    assert!(matches!(
        rt.post(&mut acc, &ext("purchase", dec!(600), d(2027, 1, 1))).unwrap(),
        PostOutcome::Rejected { ref reason, .. } if reason == "credit_limit_exceeded"
    ));
    assert_eq!(rt.position(&acc, "purchases").unwrap(), dec!(2000));

    // Cash advance whose triggered $15 fee pushes total over 2,500 (2,000 + 500 + 15 = 2,515) is also rejected.
    assert!(matches!(
        rt.post(&mut acc, &ext("cash_advance", dec!(500), d(2027, 1, 1))).unwrap(),
        PostOutcome::Rejected { ref reason, .. } if reason == "credit_limit_exceeded"
    ));
    assert_eq!(rt.position(&acc, "cash_advances").unwrap(), dec!(0));
    assert_eq!(rt.position(&acc, "fees").unwrap(), dec!(0));

    // Advance to Jan 5, increase credit_limit to 5,000 via AccountChange::Property.
    rt.advance(&mut acc, d(2027, 1, 5)).unwrap();
    rt.take_postings(&mut acc).unwrap();
    rt.apply_changes(
        &mut acc,
        &[AccountChange::Property {
            name: "credit_limit".into(),
            from: d(2027, 1, 5),
            value: dec!(5000),
        }],
        &[],
    )
    .unwrap();
    let hash_after_limit = rt.pending(&acc).unwrap().terms_hash;

    assert_eq!(
        rt.post(&mut acc, &ext("purchase", dec!(600), d(2027, 1, 5)))
            .unwrap(),
        PostOutcome::Posted
    );
    assert_eq!(rt.position(&acc, "purchases").unwrap(), dec!(2600));
    rt.take_postings(&mut acc).unwrap();

    // Save/load state round-trip preserves balances and terms_hash, and advances identically.
    let mut loaded = round_trip_live(&rt, &acc);
    assert_eq!(rt.position(&loaded, "purchases").unwrap(), dec!(2600));
    assert_eq!(rt.pending(&loaded).unwrap().terms_hash, hash_after_limit);

    rt.advance(&mut acc, d(2027, 2, 1)).unwrap();
    rt.advance(&mut loaded, d(2027, 2, 1)).unwrap();
    assert_eq!(acc.positions(), loaded.positions());
    assert_eq!(
        rt.take_postings(&mut acc).unwrap(),
        rt.take_postings(&mut loaded).unwrap()
    );
}

#[test]
fn product_14_tsys_delinquency_late_fee_and_hardship_waiver() {
    let rt = tsys_runtime(15);
    let mut acc = open_tsys(&rt, dec!(2500));

    // Presidents' Day (Mon Feb 15) shifts due_date to Tue Feb 16; Sat May 15 -> Mon May 17.
    assert!(
        !rt.is_schedule_due(&acc, "due_date", d(2027, 2, 15))
            .unwrap()
    );
    assert!(
        rt.is_schedule_due(&acc, "due_date", d(2027, 2, 16))
            .unwrap()
    );
    assert!(
        rt.is_schedule_due(&acc, "due_date", d(2027, 5, 17))
            .unwrap()
    );

    // Cycle 1: $1,000 purchase -> Jan 31 statement_balance = 1,000 (min due = max(25, 30) = $30).
    rt.post(&mut acc, &ext("purchase", dec!(1000), d(2027, 1, 1)))
        .unwrap();
    rt.advance(&mut acc, d(2027, 2, 10)).unwrap();

    // Underpay $20 (< $30 min due) and advance to Feb 16 (before EOD): no late fee yet on shifted due date!
    rt.post(&mut acc, &ext("payment", dec!(20), d(2027, 2, 10)))
        .unwrap();
    rt.advance(&mut acc, d(2027, 2, 16)).unwrap();
    assert_eq!(rt.position(&acc, "fees").unwrap(), dec!(0));

    // Advance past shifted due_date EOD (Feb 16 -> Feb 17): late fee of $35 posts with value_date 2027-02-16!
    rt.advance(&mut acc, d(2027, 2, 17)).unwrap();
    assert_eq!(rt.position(&acc, "fees").unwrap(), dec!(35));
    let stored = rt.take_postings(&mut acc).unwrap();
    assert_eq!(by_type(&rt, &stored, "late_fee").len(), 1);
    assert_eq!(
        by_type(&rt, &stored, "late_fee")[0].value_date,
        d(2027, 2, 16)
    );

    // Back-valued hardship late-fee waiver effective Feb 10 leaves already-posted frozen Feb 16 late fee intact!
    let history: Vec<_> = stored
        .into_iter()
        .filter(|t| t.value_date >= d(2027, 2, 10))
        .collect();
    let hardship = AccountRule {
        id: "hardship-waiver".into(),
        effective_from: d(2027, 2, 10),
        effective_to: None,
        recorded_on: d(2027, 2, 17),
        action: RuleAction::Suppress {
            kind: RuleKind::ScheduledTransaction,
            name: "late_fee".into(),
        },
    };
    rt.apply_changes(&mut acc, &[AccountChange::Attach(hardship)], &history)
        .unwrap();
    assert!(rt.take_postings(&mut acc).unwrap().is_empty());
    assert_eq!(rt.position(&acc, "fees").unwrap(), dec!(35));

    // Future due date (Mar 15) generates NO late fee even with zero payment in Cycle 3!
    rt.advance(&mut acc, d(2027, 3, 20)).unwrap();
    let mar_postings = rt.take_postings(&mut acc).unwrap();
    assert!(by_type(&rt, &mar_postings, "late_fee").is_empty());
    assert_eq!(rt.position(&acc, "fees").unwrap(), dec!(35));
}

// ---------------------------------------------------------------------------
// 15. Revolving Credit Facility (RCF) with Undrawn Commitment Fee
// ---------------------------------------------------------------------------

#[test]
fn product_15_corporate_rcf_with_undrawn_commitment() {
    let mut us = Calendar::new("US", false);
    us.add("Memorial Day", d(2027, 5, 31));
    let mut gb = Calendar::new("GB", false);
    gb.add("Spring Bank Holiday", d(2027, 5, 31));

    let mut p = AccountType::new("corporate_rcf");
    for pos in [
        "drawn",
        "accrued_interest",
        "accrued_commitment",
        "billed_interest",
        "billed_commitment",
    ] {
        p.add_position_type(pos);
    }
    p.add_property_type("facility_limit");
    p.add_rate_type("drawn_rate")
        .add_tier(d(2027, 1, 1), dec!(100_000_000), dec!(0.073));
    p.add_rate_type("commitment_rate")
        .add_tier(d(2027, 1, 1), dec!(100_000_000), dec!(0.0073));

    p.add_transaction_type("draw", false).credit("drawn");
    p.add_transaction_type("repay", false).debit("drawn");
    p.add_transaction_type("accrue_int", true)
        .credit("accrued_interest");
    p.add_transaction_type("accrue_comm", true)
        .credit("accrued_commitment");
    p.add_transaction_type("bill_int", false)
        .credit("billed_interest")
        .debit("accrued_interest")
        .frozen();
    p.add_transaction_type("bill_comm", false)
        .credit("billed_commitment")
        .debit("accrued_commitment")
        .frozen();
    p.add_constraint(
        "within_limit",
        "account.drawn >= 0 && account.drawn <= account.facility_limit",
        "facility_breach",
    );

    p.add_schedule_type(ScheduleType::new(
        "daily",
        Frequency::Daily,
        EndType::NoEnd,
        "1",
        "account.start_date",
    ));
    p.add_schedule_type(
        ScheduleType::new(
            "quarterly_bill",
            Frequency::Monthly,
            EndType::NoEnd,
            "3",
            "date(2027, 2, 28)",
        )
        .with_day_of_month("31")
        .with_adjustment(BusinessDayCalculation::NextBusinessDayThisMonthOrPrevious),
    );
    p.add_scheduled_transaction(
        "drawn_int",
        "daily",
        Timing::EndOfDay,
        "accrue_int",
        "account.drawn * accountType.drawn_rate.get_rate(value_date, account.drawn) / 365",
    );
    p.add_scheduled_transaction(
        "undrawn_comm",
        "daily",
        Timing::EndOfDay,
        "accrue_comm",
        "max(0, account.facility_limit - account.drawn) * accountType.commitment_rate.get_rate(value_date, account.facility_limit) / 365",
    );
    p.add_scheduled_transaction(
        "bill_int",
        "quarterly_bill",
        Timing::StartOfDay,
        "bill_int",
        "account.accrued_interest",
    );
    p.add_scheduled_transaction(
        "bill_comm",
        "quarterly_bill",
        Timing::StartOfDay,
        "bill_comm",
        "account.accrued_commitment",
    );

    let rt = AccountTypeRuntime::builder(p)
        .calendar(us)
        .calendar(gb)
        .build()
        .unwrap();
    let mut acc = rt
        .open_live(
            OpenParams::new(d(2027, 1, 1))
                .with_property("facility_limit", dec!(1_000_000))
                .with_calendars(["US", "GB"]),
        )
        .unwrap();
    assert!(
        rt.is_schedule_due(&acc, "quarterly_bill", d(2027, 2, 26))
            .unwrap()
    );
    assert!(
        !rt.is_schedule_due(&acc, "quarterly_bill", d(2027, 2, 28))
            .unwrap()
    );
    assert!(
        rt.is_schedule_due(&acc, "quarterly_bill", d(2027, 5, 28))
            .unwrap()
    );
    assert!(
        !rt.is_schedule_due(&acc, "quarterly_bill", d(2027, 5, 31))
            .unwrap()
    );

    // Reject over-limit draw and negative repayment.
    assert!(matches!(
        rt.post(&mut acc, &ext("draw", dec!(1_000_001), d(2027, 1, 1))).unwrap(),
        PostOutcome::Rejected { ref reason, .. } if reason == "facility_breach"
    ));
    assert_eq!(
        rt.post(&mut acc, &ext("draw", dec!(400_000), d(2027, 1, 1)))
            .unwrap(),
        PostOutcome::Posted
    );
    assert!(matches!(
        rt.post(&mut acc, &ext("repay", dec!(400_001), d(2027, 1, 1))).unwrap(),
        PostOutcome::Rejected { ref reason, .. } if reason == "facility_breach"
    ));
    rt.take_postings(&mut acc).unwrap();

    // Negotiated drawn rate override (3.65%) + account-local utilization surcharge table via accountRate.
    let neg_drawn = AccountRule {
        id: "neg-drawn".into(),
        effective_from: d(2027, 1, 2),
        effective_to: None,
        recorded_on: d(2027, 1, 1),
        action: RuleAction::Replace(RuleBody::Rate {
            name: "drawn_rate".into(),
            tiers: vec![RateTier {
                from: dec!(0),
                to: dec!(100_000_000),
                rate: dec!(0.0365),
            }],
        }),
    };
    let util_tbl = AccountRule {
        id: "util-tbl".into(),
        effective_from: d(2027, 1, 2),
        effective_to: None,
        recorded_on: d(2027, 1, 1),
        action: RuleAction::Add(RuleBody::Rate {
            name: "util_fee".into(),
            tiers: vec![RateTier {
                from: dec!(0),
                to: dec!(100_000_000),
                rate: dec!(0.00365),
            }],
        }),
    };
    let util_tx = AccountRule {
        id: "util-tx".into(),
        effective_from: d(2027, 1, 2),
        effective_to: None,
        recorded_on: d(2027, 1, 1),
        action: RuleAction::Add(RuleBody::ScheduledTransaction(ScheduledTransaction {
            name: "util_surcharge".into(),
            schedule: "daily".into(),
            timing: Timing::EndOfDay,
            transaction_type: "accrue_int".into(),
            amount_expression:
                "account.drawn * accountRate.util_fee.get_rate(value_date, account.drawn) / 365"
                    .into(),
        })),
    };
    rt.apply_changes(
        &mut acc,
        &[
            AccountChange::Attach(neg_drawn),
            AccountChange::Attach(util_tbl),
            AccountChange::Attach(util_tx),
        ],
        &[],
    )
    .unwrap();

    rt.advance(&mut acc, d(2027, 1, 3)).unwrap();
    // Jan 1: 400k * 7.3%/365 = 80; Jan 2: 400k * (3.65%+0.365%)/365 = 44 -> 124 interest;
    // Undrawn 600k * 0.73%/365 = 12/day * 2 days = 24 commitment fee.
    assert_eq!(rt.position(&acc, "accrued_interest").unwrap(), dec!(124));
    assert_eq!(rt.position(&acc, "accrued_commitment").unwrap(), dec!(24));
    rt.take_postings(&mut acc).unwrap();

    // Closing util-tbl without closing util-tx fails validation cleanly!
    let err = rt
        .apply_changes(
            &mut acc,
            &[AccountChange::Close {
                id: "util-tbl".into(),
                effective_to: d(2027, 1, 3),
            }],
            &[],
        )
        .unwrap_err();
    assert!(matches!(err, Error::InvalidRule(_)), "got {err:?}");

    // Closing both together succeeds and removes surcharge from Jan 3 onward.
    let mut loaded = round_trip_live(&rt, &acc);
    rt.apply_changes(
        &mut loaded,
        &[
            AccountChange::Close {
                id: "util-tbl".into(),
                effective_to: d(2027, 1, 3),
            },
            AccountChange::Close {
                id: "util-tx".into(),
                effective_to: d(2027, 1, 3),
            },
        ],
        &[],
    )
    .unwrap();
    rt.advance(&mut loaded, d(2027, 1, 4)).unwrap();
    // Jan 3 earns 400k * 3.65% / 365 = 40 (no surcharge) -> 164 total.
    assert_eq!(rt.position(&loaded, "accrued_interest").unwrap(), dec!(164));

    // Advance across adjusted Q1 billing (Fri Feb 26 StartOfDay -> 56 days Jan 1..Feb 25):
    // Interest: Jan 1 (80) + Jan 2 (44) + Jan 3..Feb 25 (54d * 40 = 2160) = 2284; Commitment: 56d * 12 = 672.
    rt.advance(&mut loaded, d(2027, 3, 1)).unwrap();
    assert_eq!(rt.position(&loaded, "billed_interest").unwrap(), dec!(2284));
    assert_eq!(
        rt.position(&loaded, "billed_commitment").unwrap(),
        dec!(672)
    );
}

// ---------------------------------------------------------------------------
// 16. Trade Finance / Invoice Factoring Advance
// ---------------------------------------------------------------------------

#[test]
fn product_16_trade_finance_invoice_factoring() {
    let mut us = Calendar::new("US", false);
    us.add("Presidents' Day", d(2027, 2, 15));
    let il = Calendar::new("IL", false).with_weekends(WeekendMask::FRIDAY_SATURDAY);

    let mut p = AccountType::new("invoice_factoring");
    for pos in [
        "advance",
        "reserve",
        "reserve_released",
        "commission_earned",
        "discount_accrued",
    ] {
        p.add_position_type(pos);
    }
    p.add_property_type("advance_rate");
    p.add_property_type("commission_rate");
    p.add_date_type("settlement_date");
    p.add_rate_type("discount_rate")
        .add_tier(d(2027, 1, 1), dec!(10_000_000), dec!(0.073));

    p.add_transaction_type("fund_invoice", false)
        .credit("advance");
    p.add_transaction_type("hold_reserve", false)
        .credit("reserve");
    p.add_transaction_type("commission", false)
        .debit("reserve")
        .credit("commission_earned");
    p.add_transaction_type("discount_accrual", true)
        .credit("discount_accrued");
    p.add_transaction_type("settle_invoice", false)
        .debit("advance");
    p.add_transaction_type("release_reserve", false)
        .debit("reserve")
        .credit("reserve_released");

    p.add_schedule_type(ScheduleType::new(
        "daily",
        Frequency::Daily,
        EndType::NoEnd,
        "1",
        "account.start_date",
    ));
    p.add_schedule_type(
        ScheduleType::new(
            "settlement",
            Frequency::Daily,
            EndType::EndDate,
            "1",
            "account.settlement_date",
        )
        .with_end_date("account.settlement_date")
        .with_adjustment(BusinessDayCalculation::NextBusinessDay)
        .with_calendars(["US", "IL"]),
    );
    p.add_scheduled_transaction(
        "discount",
        "daily",
        Timing::EndOfDay,
        "discount_accrual",
        "max(0, account.advance) * accountType.discount_rate.get_rate(value_date, account.advance) / 365",
    );
    p.add_scheduled_transaction(
        "release",
        "settlement",
        Timing::StartOfDay,
        "release_reserve",
        "account.reserve",
    );
    p.add_trigger_transaction(
        "reserve_trig",
        "fund_invoice",
        "hold_reserve",
        "transaction.amount * (1 - account.advance_rate) / account.advance_rate",
    );
    p.add_trigger_transaction(
        "comm_trig",
        "fund_invoice",
        "commission",
        "(transaction.amount / account.advance_rate) * account.commission_rate",
    );

    let rt = AccountTypeRuntime::builder(p)
        .calendar(us)
        .calendar(il)
        .build()
        .unwrap();
    let mut acc = rt
        .open_live(
            OpenParams::new(d(2027, 2, 1))
                .with_property("advance_rate", dec!(0.80))
                .with_property("commission_rate", dec!(0.015))
                .with_date("settlement_date", d(2027, 2, 12)),
        )
        .unwrap();
    // Fri Feb 12 (IL weekend) + Sat + Sun (US weekend) + Mon Presidents' Day -> Tue Feb 16.
    for closed in [
        d(2027, 2, 12),
        d(2027, 2, 13),
        d(2027, 2, 14),
        d(2027, 2, 15),
    ] {
        assert!(!rt.is_schedule_due(&acc, "settlement", closed).unwrap());
    }
    assert!(
        rt.is_schedule_due(&acc, "settlement", d(2027, 2, 16))
            .unwrap()
    );

    // Advance 80k on 100k invoice -> reserve 20k, commission 1,500 -> net reserve 18,500.
    rt.post(&mut acc, &ext("fund_invoice", dec!(80_000), d(2027, 2, 1)))
        .unwrap();
    assert_eq!(rt.position(&acc, "advance").unwrap(), dec!(80_000));
    assert_eq!(rt.position(&acc, "commission_earned").unwrap(), dec!(1500));
    assert_eq!(rt.position(&acc, "reserve").unwrap(), dec!(18_500));

    let init_postings = rt.take_postings(&mut acc).unwrap();
    let parent_seq = init_postings[0].sequence;
    assert_eq!(init_postings[1].parent, Some(parent_seq));
    assert_eq!(init_postings[2].parent, Some(parent_seq));

    rt.advance(&mut acc, d(2027, 2, 11)).unwrap(); // 10d * 80,000 * 0.0002 = 160
    assert_eq!(rt.position(&acc, "discount_accrued").unwrap(), dec!(160));
    rt.take_postings(&mut acc).unwrap();

    let mut loaded = round_trip_live(&rt, &acc);
    rt.post(
        &mut loaded,
        &ext("settle_invoice", dec!(80_000), d(2027, 2, 11)),
    )
    .unwrap();
    assert_eq!(rt.position(&loaded, "advance").unwrap(), dec!(0));

    // Once settled, advancing to Tue Feb 16 accrues $0 additional discount fee and releases net reserve on the joint Mon-Thu business day.
    rt.advance(&mut loaded, d(2027, 2, 16)).unwrap();
    assert_eq!(rt.position(&loaded, "discount_accrued").unwrap(), dec!(160));
    assert_eq!(rt.position(&loaded, "reserve").unwrap(), dec!(0));
    assert_eq!(
        rt.position(&loaded, "reserve_released").unwrap(),
        dec!(18_500)
    );
}

// ---------------------------------------------------------------------------
// 17. Interest-Bearing Escrow / Trust Account with Joint Holiday Calendar
// ---------------------------------------------------------------------------

#[test]
fn product_17_escrow_trust_holiday_calendar() {
    let make_runtime = || {
        let mut us = Calendar::new("US", false);
        us.add("Memorial Day", d(2027, 5, 31));
        let mut ca = Calendar::new("CA", false);
        ca.add("Victoria Day", d(2027, 5, 24));

        let mut p = AccountType::new("escrow_trust");
        for pos in ["escrow_balance", "accrued", "disbursed", "custody_fees"] {
            p.add_position_type(pos);
        }
        p.add_date_type("release_date");
        p.add_rate_type("escrow_yield")
            .add_tier(d(2027, 1, 1), dec!(100_000_000), dec!(0.0365));

        p.add_transaction_type("deposit", false)
            .credit("escrow_balance");
        p.add_transaction_type("accrual", true).credit("accrued");
        p.add_transaction_type("capitalise", false)
            .credit("escrow_balance")
            .debit("accrued")
            .frozen();
        p.add_transaction_type("custody_fee", false)
            .debit("escrow_balance")
            .credit("custody_fees")
            .frozen();
        p.add_transaction_type("release", false)
            .debit("escrow_balance")
            .credit("disbursed");

        p.add_schedule_type(ScheduleType::new(
            "daily",
            Frequency::Daily,
            EndType::NoEnd,
            "1",
            "account.start_date",
        ));
        p.add_schedule_type(
            ScheduleType::new(
                "month_end",
                Frequency::Monthly,
                EndType::NoEnd,
                "1",
                "account.start_date",
            )
            .with_day_of_month("31"),
        );
        p.add_schedule_type(
            ScheduleType::new(
                "release",
                Frequency::Daily,
                EndType::EndDate,
                "1",
                "account.release_date",
            )
            .with_end_date("account.release_date")
            .with_adjustment(BusinessDayCalculation::NextBusinessDay)
            .with_calendars(["US", "CA"]),
        );

        p.add_scheduled_transaction(
            "accrual",
            "daily",
            Timing::EndOfDay,
            "accrual",
            "account.escrow_balance * accountType.escrow_yield.get_rate(value_date, account.escrow_balance) / 365",
        );
        p.add_scheduled_transaction(
            "capitalise",
            "month_end",
            Timing::EndOfDay,
            "capitalise",
            "account.accrued",
        );
        p.add_scheduled_transaction(
            "custody_fee",
            "month_end",
            Timing::EndOfDay,
            "custody_fee",
            "25",
        );
        p.add_scheduled_transaction(
            "release",
            "release",
            Timing::StartOfDay,
            "release",
            "account.escrow_balance",
        );

        let joint_calc = Arc::new(
            CalendarIndex::from_calculators(vec![Arc::new(us.clone()), Arc::new(ca.clone())])
                .unwrap(),
        );
        AccountTypeRuntime::builder(p)
            .calendar(us)
            .calendar(ca)
            .namespace(calendar_namespace("joint_cal", joint_calc))
            .build()
            .unwrap()
    };

    let rt = make_runtime();
    let mut acc = rt
        .open_live(OpenParams::new(d(2027, 5, 1)).with_date("release_date", d(2027, 5, 29)))
        .unwrap();
    assert_eq!(
        rt.evaluate(
            &acc,
            "joint_cal.next_business_day(date(2027, 5, 22))",
            d(2027, 5, 1)
        )
        .unwrap(),
        Value::Date(d(2027, 5, 25))
    );
    assert!(!rt.is_schedule_due(&acc, "release", d(2027, 5, 29)).unwrap());
    assert!(!rt.is_schedule_due(&acc, "release", d(2027, 5, 31)).unwrap());
    assert!(rt.is_schedule_due(&acc, "release", d(2027, 6, 1)).unwrap());

    rt.post(&mut acc, &ext("deposit", dec!(100_000), d(2027, 5, 1)))
        .unwrap();

    // Advance to May 31 -> weekend + US Memorial Day pushes release to Tue June 1 StartOfDay.
    rt.advance(&mut acc, d(2027, 5, 31)).unwrap();
    assert_eq!(rt.position(&acc, "escrow_balance").unwrap(), dec!(100_000));
    rt.take_postings(&mut acc).unwrap();

    // Load state into a fresh runtime sharing the same joint calendars, then advance across May 31 EOD + Jun 1 SOD.
    let rt2 = make_runtime();
    let mut loaded = rt2.load_state(rt.save_state(&acc).unwrap()).unwrap();
    rt2.advance(&mut loaded, d(2027, 6, 1)).unwrap();
    assert_eq!(rt2.position(&loaded, "custody_fees").unwrap(), dec!(25));
    assert_eq!(rt2.position(&loaded, "escrow_balance").unwrap(), dec!(0));
    assert_eq!(rt2.position(&loaded, "disbursed").unwrap(), dec!(100_285));
}

// ---------------------------------------------------------------------------
// 18. Fixed-Coupon Treasury Bond
// ---------------------------------------------------------------------------

#[test]
fn product_18_fixed_coupon_treasury_bond() {
    let mut us = Calendar::new("US", false);
    us.add("MLK Day", d(2028, 1, 17)); // Mon holiday; Jan 15, 2028 is Saturday
    let mut ca = Calendar::new("CA", false);
    ca.add("Canada Day", d(2027, 7, 1));

    let mut p = AccountType::new("treasury_bond");
    for pos in [
        "face_value",
        "accrued_coupon",
        "coupons_paid",
        "redemption_paid",
    ] {
        p.add_position_type(pos);
    }
    p.add_property_type("par");
    p.add_property_type("coupon_rate");
    p.add_date_type("maturity");

    p.add_transaction_type("issue", false).credit("face_value");
    p.add_transaction_type("accrual", true)
        .credit("accrued_coupon");
    p.add_transaction_type("coupon_payout", false)
        .credit("coupons_paid");
    p.add_transaction_type("reset_coupon", true)
        .set("accrued_coupon")
        .internal();
    p.add_transaction_type("redeem", false)
        .debit("face_value")
        .credit("redemption_paid");

    p.add_schedule_type(
        ScheduleType::new(
            "issue",
            Frequency::Daily,
            EndType::EndDate,
            "1",
            "account.start_date",
        )
        .with_end_date("account.start_date"),
    );
    p.add_schedule_type(ScheduleType::new(
        "daily",
        Frequency::Daily,
        EndType::NoEnd,
        "1",
        "account.start_date",
    ));
    p.add_schedule_type(
        ScheduleType::new(
            "coupon_dates",
            Frequency::Monthly,
            EndType::EndDate,
            "6",
            "account.start_date + months(6)",
        )
        .with_end_date("account.maturity")
        .with_adjustment(BusinessDayCalculation::NextBusinessDayThisMonthOrPrevious),
    );
    p.add_schedule_type(
        ScheduleType::new(
            "maturity",
            Frequency::Daily,
            EndType::EndDate,
            "1",
            "account.maturity",
        )
        .with_end_date("account.maturity")
        .with_adjustment(BusinessDayCalculation::NextBusinessDay),
    );

    p.add_scheduled_transaction("issue", "issue", Timing::StartOfDay, "issue", "account.par");
    p.add_scheduled_transaction(
        "accrual",
        "daily",
        Timing::StartOfDay,
        "accrual",
        "account.face_value * account.coupon_rate / 365",
    );
    p.add_scheduled_transaction(
        "coupon",
        "coupon_dates",
        Timing::EndOfDay,
        "coupon_payout",
        "round(account.face_value * account.coupon_rate / 2, 2)",
    );
    p.add_scheduled_transaction(
        "reset_coupon",
        "coupon_dates",
        Timing::EndOfDay,
        "reset_coupon",
        "0",
    );
    p.add_scheduled_transaction(
        "redeem",
        "maturity",
        Timing::EndOfDay,
        "redeem",
        "account.face_value",
    );

    let rt = AccountTypeRuntime::builder(p)
        .calendar(us)
        .calendar(ca)
        .build()
        .unwrap();
    let mut acc = rt
        .open_live(
            OpenParams::new(d(2027, 1, 15))
                .with_property("par", dec!(100_000))
                .with_property("coupon_rate", dec!(0.05))
                .with_date("maturity", d(2028, 1, 15))
                .with_calendars(["US", "CA"]),
        )
        .unwrap();

    // Dirty price on Jan 25 (after 11 StartOfDay accruals Jan 15..=25): 100,150.68.
    rt.advance(&mut acc, d(2027, 1, 25)).unwrap();
    let dirty = rt
        .evaluate(
            &acc,
            "round(account.face_value + account.accrued_coupon, 2)",
            d(2027, 1, 25),
        )
        .unwrap();
    assert_eq!(dirty, Value::Num(dec!(100150.68)));
    rt.take_postings(&mut acc).unwrap();

    // Rollover bond maturity by 6 months to Sat 2028-07-15 via AccountChange::Date.
    rt.apply_changes(
        &mut acc,
        &[AccountChange::Date {
            name: "maturity".into(),
            from: d(2027, 1, 25),
            value: d(2028, 7, 15),
        }],
        &[],
    )
    .unwrap();

    // Coupon 2 (nominal Sat Jan 15) skips Mon MLK Day and pays Tue Jan 18 EOD.
    assert!(
        !rt.is_schedule_due(&acc, "coupon_dates", d(2028, 1, 17))
            .unwrap()
    );
    assert!(
        rt.is_schedule_due(&acc, "coupon_dates", d(2028, 1, 18))
            .unwrap()
    );
    rt.advance(&mut acc, d(2028, 1, 18)).unwrap();
    assert_eq!(rt.position(&acc, "coupons_paid").unwrap(), dec!(2500.00));

    rt.advance(&mut acc, d(2028, 1, 19)).unwrap();
    assert_eq!(rt.position(&acc, "coupons_paid").unwrap(), dec!(5000.00));
    assert_eq!(rt.position(&acc, "face_value").unwrap(), dec!(100_000));
    assert_eq!(
        rt.position(&acc, "accrued_coupon").unwrap(),
        dec!(100_000) * dec!(0.05) / Decimal::from(365)
    );
    rt.take_postings(&mut acc).unwrap();

    let mut loaded = round_trip_live(&rt, &acc);
    assert!(
        rt.is_schedule_due(&loaded, "maturity", d(2028, 7, 17))
            .unwrap()
    );
    rt.advance(&mut loaded, d(2028, 7, 18)).unwrap();
    assert_eq!(rt.position(&loaded, "coupons_paid").unwrap(), dec!(7500.00));
    assert_eq!(
        rt.position(&loaded, "redemption_paid").unwrap(),
        dec!(100_000.00)
    );
    assert_eq!(rt.position(&loaded, "face_value").unwrap(), dec!(0));
    assert_eq!(rt.position(&loaded, "accrued_coupon").unwrap(), dec!(0));
}

// ---------------------------------------------------------------------------
// 19. Brokerage Margin Account with Tiered Margin Interest & Custody Fee
// ---------------------------------------------------------------------------

#[test]
fn product_19_brokerage_margin_account() {
    let mut us = Calendar::new("US", false);
    us.add("Memorial Day", d(2027, 5, 31));
    let mut jp = Calendar::new("JP", false);
    jp.add("Constitution Memorial Day", d(2027, 5, 3));

    let mut p = AccountType::new("brokerage_margin");
    p.max_back_value_days = 31;
    for pos in [
        "cash",
        "margin_loan",
        "accrued_margin_interest",
        "accrued_custody_fee",
        "settled_margin_interest",
        "settled_custody_fee",
    ] {
        p.add_position_type(pos);
    }
    p.add_property_type("custody_units");
    p.add_rate_type("margin_rate")
        .add_tier(d(2027, 1, 1), dec!(10_000_000), dec!(0.073));
    let custody = p.add_rate_type("custody_fee");
    custody.add_tier(d(2027, 1, 1), dec!(10), dec!(28));
    custody.add_tier(d(2027, 1, 1), dec!(1000), dec!(14));

    p.add_transaction_type("deposit_cash", false).credit("cash");
    p.add_transaction_type("margin_borrow", false)
        .credit("margin_loan")
        .credit("cash");
    p.add_transaction_type("margin_repay", false)
        .debit("margin_loan")
        .debit("cash");
    p.add_transaction_type("margin_accrual", true)
        .credit("accrued_margin_interest");
    p.add_transaction_type("custody_accrual", true)
        .credit("accrued_custody_fee");
    p.add_transaction_type("settle_margin", false)
        .credit("settled_margin_interest")
        .debit("accrued_margin_interest")
        .frozen();
    p.add_transaction_type("settle_custody", false)
        .credit("settled_custody_fee")
        .debit("accrued_custody_fee")
        .frozen();

    p.add_schedule_type(ScheduleType::new(
        "daily",
        Frequency::Daily,
        EndType::NoEnd,
        "1",
        "account.start_date",
    ));
    p.add_schedule_type(
        ScheduleType::new(
            "monthly_settle",
            Frequency::Monthly,
            EndType::NoEnd,
            "1",
            "account.start_date",
        )
        .with_day_of_month("31")
        .with_adjustment(BusinessDayCalculation::ClosestBusinessDayOrNext)
        .with_calendars(["US", "JP"]),
    );
    p.add_scheduled_transaction(
        "margin_int",
        "daily",
        Timing::EndOfDay,
        "margin_accrual",
        "max(0, account.margin_loan) * accountType.margin_rate.get_rate(value_date, account.margin_loan) / 365",
    );
    p.add_scheduled_transaction(
        "custody_fee",
        "daily",
        Timing::EndOfDay,
        "custody_accrual",
        "accountType.custody_fee.get_daily_fee(account.custody_units, value_date)",
    );
    p.add_scheduled_transaction(
        "settle_margin",
        "monthly_settle",
        Timing::StartOfDay,
        "settle_margin",
        "account.accrued_margin_interest",
    );
    p.add_scheduled_transaction(
        "settle_custody",
        "monthly_settle",
        Timing::StartOfDay,
        "settle_custody",
        "account.accrued_custody_fee",
    );

    let rt = AccountTypeRuntime::builder(p)
        .calendar(us)
        .calendar(jp)
        .build()
        .unwrap();
    let rebate_tbl = AccountRule {
        id: "vip-rebate-tbl".into(),
        effective_from: d(2027, 2, 1),
        effective_to: None,
        recorded_on: d(2027, 2, 1),
        action: RuleAction::Add(RuleBody::Rate {
            name: "vip_rebate".into(),
            tiers: vec![RateTier {
                from: dec!(0),
                to: dec!(10_000_000),
                rate: dec!(-0.0365),
            }],
        }),
    };
    let rebate_tx = AccountRule {
        id: "vip-rebate-tx".into(),
        effective_from: d(2027, 2, 1),
        effective_to: None,
        recorded_on: d(2027, 2, 1),
        action: RuleAction::Add(RuleBody::ScheduledTransaction(ScheduledTransaction {
            name: "vip_margin_rebate".into(),
            schedule: "daily".into(),
            timing: Timing::EndOfDay,
            transaction_type: "margin_accrual".into(),
            amount_expression:
                "max(0, account.margin_loan) * accountRate.vip_rebate.get_rate(value_date, account.margin_loan) / 365"
                    .into(),
        })),
    };

    let mut acc = rt
        .open_live(
            OpenParams::new(d(2027, 2, 1))
                .with_property(
                    "custody_units",
                    PropertyValue::dated([(d(2027, 2, 1), dec!(10))]),
                )
                .with_rule(rebate_tbl)
                .with_rule(rebate_tx),
        )
        .unwrap();
    // ClosestBusinessDayOrNext on ["US", "JP"]: Sun Feb 28 -> Mon Mar 1; Mon Memorial Day May 31 -> Tue Jun 1; Sat Jul 31 -> Fri Jul 30.
    assert!(
        !rt.is_schedule_due(&acc, "monthly_settle", d(2027, 2, 28))
            .unwrap()
    );
    assert!(
        rt.is_schedule_due(&acc, "monthly_settle", d(2027, 3, 1))
            .unwrap()
    );
    assert!(
        rt.is_schedule_due(&acc, "monthly_settle", d(2027, 6, 1))
            .unwrap()
    );
    assert!(
        rt.is_schedule_due(&acc, "monthly_settle", d(2027, 7, 30))
            .unwrap()
    );

    rt.post(&mut acc, &ext("margin_borrow", dec!(50_000), d(2027, 2, 1)))
        .unwrap();

    // Feb 2027 (28d): 10 units * $28 = $280/mo ($10/day); net margin 50k*(7.3%-3.65%)/365 = $5/day.
    rt.advance(&mut acc, d(2027, 2, 15)).unwrap();
    let stored = rt.take_postings(&mut acc).unwrap();
    assert_eq!(
        rt.position(&acc, "accrued_margin_interest").unwrap(),
        dec!(70)
    );
    assert_eq!(rt.position(&acc, "accrued_custody_fee").unwrap(), dec!(140));

    // Back-dated AUM increase to 20 units from Feb 11 (10*28 + 10*14 = $420/mo = $15/day -> +$5/day * 4d).
    let history: Vec<_> = stored
        .into_iter()
        .filter(|t| t.value_date >= d(2027, 2, 11))
        .collect();
    rt.apply_changes(
        &mut acc,
        &[AccountChange::Property {
            name: "custody_units".into(),
            from: d(2027, 2, 11),
            value: dec!(20),
        }],
        &history,
    )
    .unwrap();
    let adj = rt.take_postings(&mut acc).unwrap();
    assert_eq!(adj.len(), 4);
    assert_eq!(rt.position(&acc, "accrued_custody_fee").unwrap(), dec!(160));

    // Save/load state round-trip, settle Feb on Mon Mar 1 StartOfDay (ClosestBusinessDayOrNext), and verify leap-year Feb 2028 = exact $420.00.
    let mut loaded = round_trip_live(&rt, &acc);
    rt.advance(&mut loaded, d(2027, 3, 2)).unwrap();
    assert_eq!(
        rt.position(&loaded, "settled_custody_fee").unwrap(),
        dec!(370)
    );
    assert_eq!(
        rt.position(&loaded, "settled_margin_interest").unwrap(),
        dec!(140)
    );
    rt.post(
        &mut loaded,
        &ext("margin_repay", dec!(50_000), d(2027, 3, 2)),
    )
    .unwrap();
    rt.advance(&mut loaded, d(2028, 2, 1)).unwrap();
    let before_leap_feb = rt.position(&loaded, "settled_custody_fee").unwrap()
        + rt.position(&loaded, "accrued_custody_fee").unwrap();
    rt.advance(&mut loaded, d(2028, 3, 1)).unwrap();
    // Full leap-year February (29 days) of $420/mo = exact $420.00!
    let after_leap_feb = rt.position(&loaded, "settled_custody_fee").unwrap()
        + rt.position(&loaded, "accrued_custody_fee").unwrap();
    assert_eq!((after_leap_feb - before_leap_feb).round_dp(2), dec!(420.00));
}

// ---------------------------------------------------------------------------
// 20. Treasury Target-Balance Sweeping Account
// ---------------------------------------------------------------------------

#[test]
fn product_20_treasury_target_balance_sweeping() {
    let mut us = Calendar::new("US", false);
    us.add("New Year's Day", d(2027, 1, 1));
    us.add("MLK Day", d(2027, 1, 18));
    let mut de = Calendar::new("DE", false);
    de.add("Neujahr", d(2027, 1, 1));

    let mut p = AccountType::new("treasury_zba_sweep");
    for pos in ["operating", "sweep_reserve", "accrued"] {
        p.add_position_type(pos);
    }
    p.add_property_type("target_balance");
    p.add_rate_type("reserve_yield")
        .add_tier(d(2027, 1, 1), dec!(100_000_000), dec!(0.0365));

    p.add_transaction_type("cash_in", false).credit("operating");
    p.add_transaction_type("cash_out", false).debit("operating");
    p.add_transaction_type("sweep_out", false)
        .debit("operating")
        .credit("sweep_reserve");
    p.add_transaction_type("sweep_in", false)
        .debit("sweep_reserve")
        .credit("operating");
    p.add_transaction_type("accrual", true).credit("accrued");

    p.add_schedule_type(ScheduleType::new(
        "daily",
        Frequency::Daily,
        EndType::NoEnd,
        "1",
        "account.start_date",
    ));
    p.add_schedule_type(
        ScheduleType::new(
            "business_day",
            Frequency::Daily,
            EndType::NoEnd,
            "1",
            "account.start_date",
        )
        .with_adjustment(BusinessDayCalculation::NextBusinessDay),
    );
    p.add_scheduled_transaction(
        "sweep_excess",
        "business_day",
        Timing::EndOfDay,
        "sweep_out",
        "max(0, account.operating - account.target_balance)",
    );
    p.add_scheduled_transaction(
        "pull_shortfall",
        "business_day",
        Timing::EndOfDay,
        "sweep_in",
        "min(account.sweep_reserve, max(0, account.target_balance - account.operating))",
    );
    p.add_scheduled_transaction(
        "accrual",
        "daily",
        Timing::EndOfDay,
        "accrual",
        "account.sweep_reserve * accountType.reserve_yield.get_rate(value_date, account.sweep_reserve) / 365",
    );

    let rt = AccountTypeRuntime::builder(p)
        .calendar(us)
        .calendar(de)
        .default_calendars(["US", "DE"])
        .build()
        .unwrap();
    let bonus_tbl = AccountRule {
        id: "bonus-tbl".into(),
        effective_from: d(2027, 1, 1),
        effective_to: None,
        recorded_on: d(2027, 1, 1),
        action: RuleAction::Add(RuleBody::Rate {
            name: "sweep_bonus".into(),
            tiers: vec![RateTier {
                from: dec!(0),
                to: dec!(100_000_000),
                rate: dec!(0.0365),
            }],
        }),
    };
    let bonus_tx = AccountRule {
        id: "bonus-accr".into(),
        effective_from: d(2027, 1, 1),
        effective_to: None,
        recorded_on: d(2027, 1, 1),
        action: RuleAction::Add(RuleBody::ScheduledTransaction(ScheduledTransaction {
            name: "bonus_accrual".into(),
            schedule: "daily".into(),
            timing: Timing::EndOfDay,
            transaction_type: "accrual".into(),
            amount_expression:
                "account.sweep_reserve * accountRate.sweep_bonus.get_rate(value_date, account.sweep_reserve) / 365"
                    .into(),
        })),
    };
    let mut acc = rt
        .open_live(
            OpenParams::new(d(2027, 1, 1))
                .with_property(
                    "target_balance",
                    PropertyValue::dated([(d(2027, 1, 1), dec!(10_000))]),
                )
                .with_rule(bonus_tbl)
                .with_rule(bonus_tx),
        )
        .unwrap();

    // Fri Jan 1 (New Year's Day in US & DE) + Sat Jan 2 + Sun Jan 3: no sweep occurs until Mon Jan 4 EOD!
    rt.post(&mut acc, &ext("cash_in", dec!(60_000), d(2027, 1, 1)))
        .unwrap();
    rt.advance(&mut acc, d(2027, 1, 4)).unwrap();
    assert_eq!(rt.position(&acc, "operating").unwrap(), dec!(60_000));
    assert_eq!(rt.position(&acc, "sweep_reserve").unwrap(), dec!(0));
    assert_eq!(rt.position(&acc, "accrued").unwrap(), dec!(0));

    // EOD Mon Jan 4: $50,000 swept to reserve (operating = 10,000); 7.30% combined -> $10.00 accrued.
    rt.advance(&mut acc, d(2027, 1, 5)).unwrap();
    assert_eq!(rt.position(&acc, "operating").unwrap(), dec!(10_000));
    assert_eq!(rt.position(&acc, "sweep_reserve").unwrap(), dec!(50_000));
    assert_eq!(rt.position(&acc, "accrued").unwrap(), dec!(10));

    // Tue Jan 5 wire out $8,000 -> EOD pulls $8,000 back from sweep_reserve -> reserve 42k -> +$8.40.
    rt.post(&mut acc, &ext("cash_out", dec!(8_000), d(2027, 1, 5)))
        .unwrap();
    rt.advance(&mut acc, d(2027, 1, 6)).unwrap();
    assert_eq!(rt.position(&acc, "operating").unwrap(), dec!(10_000));
    assert_eq!(rt.position(&acc, "sweep_reserve").unwrap(), dec!(42_000));
    assert_eq!(rt.position(&acc, "accrued").unwrap(), dec!(18.4));
    rt.take_postings(&mut acc).unwrap();

    // Switch to true Zero-Balance Account (target_balance = 0) effective Jan 6 + round-trip state.
    let mut loaded = round_trip_live(&rt, &acc);
    rt.apply_changes(
        &mut loaded,
        &[AccountChange::Property {
            name: "target_balance".into(),
            from: d(2027, 1, 6),
            value: dec!(0),
        }],
        &[],
    )
    .unwrap();
    rt.advance(&mut loaded, d(2027, 1, 7)).unwrap();
    assert_eq!(rt.position(&loaded, "operating").unwrap(), dec!(0));
    assert_eq!(rt.position(&loaded, "sweep_reserve").unwrap(), dec!(52_000));
    // 52,000 * 7.3% / 365 = 10.40 -> total accrued = 28.80.
    assert_eq!(rt.position(&loaded, "accrued").unwrap(), dec!(28.80));

    // Across Sat Jan 16, Sun Jan 17, and Mon Jan 18 (US-only MLK Day), no sweep runs, while daily accrual (`AnyDay`)
    // continues earning $10.40/day; on Tue Jan 19 EOD the $10,000 deposit sweeps into reserve.
    rt.advance(&mut loaded, d(2027, 1, 16)).unwrap(); // 9 days (Jan 7..15) * 10.40 = 93.60 -> 122.40
    rt.post(&mut loaded, &ext("cash_in", dec!(10_000), d(2027, 1, 16)))
        .unwrap();
    rt.advance(&mut loaded, d(2027, 1, 19)).unwrap(); // +3 non-business days * 10.40 = 31.20 -> 153.60; operating still 10k!
    assert_eq!(rt.position(&loaded, "operating").unwrap(), dec!(10_000));
    assert_eq!(rt.position(&loaded, "sweep_reserve").unwrap(), dec!(52_000));
    assert_eq!(rt.position(&loaded, "accrued").unwrap(), dec!(153.60));

    rt.advance(&mut loaded, d(2027, 1, 20)).unwrap(); // Tue Jan 19 EOD sweeps 10k -> 62k reserve (+12.40 -> 166.00).
    assert_eq!(rt.position(&loaded, "operating").unwrap(), dec!(0));
    assert_eq!(rt.position(&loaded, "sweep_reserve").unwrap(), dec!(62_000));
    assert_eq!(rt.position(&loaded, "accrued").unwrap(), dec!(166.00));
}

#[test]
fn scheduled_op_set_zero_executes_on_forecast_account() {
    let mut p = AccountType::new("forecast-set-zero");
    p.add_position_type("counter");
    p.add_transaction_type("bump", false).credit("counter");
    p.add_transaction_type("reset", false)
        .set("counter")
        .internal();
    p.add_schedule_type(
        ScheduleType::new(
            "bump_day",
            Frequency::Daily,
            EndType::EndDate,
            "1",
            "date(2027, 1, 1)",
        )
        .with_end_date("date(2027, 1, 1)"),
    );
    p.add_schedule_type(
        ScheduleType::new(
            "reset_day",
            Frequency::Daily,
            EndType::EndDate,
            "1",
            "date(2027, 1, 2)",
        )
        .with_end_date("date(2027, 1, 2)"),
    );
    p.add_scheduled_transaction("bump", "bump_day", Timing::EndOfDay, "bump", "5");
    p.add_scheduled_transaction("reset", "reset_day", Timing::EndOfDay, "reset", "0");

    let rt = AccountTypeRuntime::new(p).unwrap();
    let mut acc = rt.open(OpenParams::new(d(2027, 1, 1))).unwrap();
    rt.forecast(&mut acc, d(2027, 1, 2)).unwrap();
    assert_eq!(rt.position(&acc, "counter").unwrap(), dec!(5));
    rt.forecast(&mut acc, d(2027, 1, 3)).unwrap();
    assert_eq!(rt.position(&acc, "counter").unwrap(), dec!(0));
}
