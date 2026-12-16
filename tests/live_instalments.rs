//! Live accounts for products with an instalment: slots are stored with the account, posted by
//! day-end processing as they fall due, frozen once on or before the open day, and re-solved
//! from the live positions for the days after it.
mod common;
use common::mortgage;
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
    }
}

fn mortgage_rt() -> AccountTypeRuntime {
    let mut p = mortgage::product();
    p.max_back_value_days = 40;
    AccountTypeRuntime::new(p).unwrap()
}

fn mortgage_params() -> OpenParams {
    OpenParams::new(mortgage::START)
        .with_property("advance", dec!(500_000))
        .with_property("payment", dec!(0))
        .with_date("end_date", mortgage::END)
}

/// Product 9 of PRODUCTS.md without its holiday calendar: end-of-day instalments.
fn personal_loan_rt() -> AccountTypeRuntime {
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
        .with_end_date("account.maturity"),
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
        solve_for_zero_position: "principal".into(),
        solve_for_date: "maturity".into(),
    });
    p.max_back_value_days = 40;
    AccountTypeRuntime::new(p).unwrap()
}

fn loan_params() -> OpenParams {
    OpenParams::new(d(2027, 1, 15))
        .with_property("advance", dec!(10_000))
        .with_property("fee_rate", dec!(0.03))
        .with_date("maturity", d(2028, 1, 15))
}

fn names<'a>(rt: &'a AccountTypeRuntime, ts: &[Transaction]) -> Vec<(Date, &'a str, Decimal)> {
    ts.iter()
        .map(|t| {
            (
                t.value_date,
                rt.product()
                    .transaction_type_name(t.transaction_type)
                    .unwrap(),
                t.amount,
            )
        })
        .collect()
}

/// A forecast account with the live account's instalment amounts, all fixed.
fn forecast_twin(
    rt: &AccountTypeRuntime,
    params: OpenParams,
    live: &LiveAccount,
) -> ForecastAccount {
    let mut f = rt.open(params).unwrap();
    for (date, amount) in rt.instalments_live(live) {
        rt.fix_instalment(&mut f, date, amount).unwrap();
    }
    f
}

#[test]
fn open_live_accepts_an_instalment_product_and_stores_its_slots() {
    let rt = mortgage_rt();
    let live = rt.open_live(mortgage_params()).unwrap();
    let slots = rt.instalments_live(&live);
    assert_eq!(slots.len(), 360);
    assert_eq!(slots[0], (d(2025, 2, 15), dec!(0)));
    assert_eq!(slots.last().unwrap().0, mortgage::END);
    assert_eq!(rt.payment_cutoff_live(&live).unwrap(), Some(mortgage::END));
    assert_eq!(rt.position(&live, "principal").unwrap(), dec!(500_000));

    // The forecast account opened with the same terms has the same slots.
    let f = rt.open(mortgage_params()).unwrap();
    assert_eq!(rt.instalments(&f), slots);
}

#[test]
fn solving_on_the_open_day_matches_the_forecast_solve() {
    for (rt, params) in [
        (mortgage_rt(), mortgage_params()),
        (personal_loan_rt(), loan_params()),
    ] {
        let mut f = rt.open(params.clone()).unwrap();
        let expected = rt.calculate_payment(&mut f, true).unwrap();
        let mut live = rt.open_live(params).unwrap();
        let solved = rt.calculate_payment_live(&mut live, true).unwrap();
        assert_eq!(solved.payment, expected.payment);
        assert_eq!(solved.last_payment, expected.last_payment);
        assert_eq!(solved.balance, dec!(0));
        assert_eq!(rt.instalments_live(&live), rt.instalments(&f));
        // Solving changes no position and posts nothing.
        assert!(
            live.transactions()
                .iter()
                .all(|t| t.value_date == live.start_date())
        );
        assert_eq!(live.open_day(), live.start_date());
    }
}

#[test]
fn advance_posts_start_of_day_instalments_on_their_dates() {
    let rt = mortgage_rt();
    let mut live = rt.open_live(mortgage_params()).unwrap();
    let payment = rt.calculate_payment_live(&mut live, false).unwrap().payment;
    rt.take_postings(&mut live).unwrap();

    rt.advance(&mut live, d(2025, 2, 15)).unwrap();
    let posted = rt.take_postings(&mut live).unwrap();
    let redemptions: Vec<_> = names(&rt, &posted)
        .into_iter()
        .filter(|(_, n, _)| *n == "redemption")
        .collect();
    assert_eq!(redemptions, vec![(d(2025, 2, 15), "redemption", payment)]);

    // Positions follow the forecast with the same instalments.
    let mut f = forecast_twin(&rt, mortgage_params(), &live);
    rt.forecast(&mut f, d(2025, 2, 15)).unwrap();
    assert_eq!(live.positions(), f.positions());

    rt.advance(&mut live, d(2026, 6, 1)).unwrap();
    rt.forecast(&mut f, d(2026, 6, 1)).unwrap();
    assert_eq!(live.positions(), f.positions());
}

#[test]
fn advance_posts_end_of_day_instalments_at_day_end() {
    let rt = personal_loan_rt();
    let mut live = rt.open_live(loan_params()).unwrap();
    let payment = rt.calculate_payment_live(&mut live, true).unwrap().payment;
    rt.take_postings(&mut live).unwrap();

    rt.advance(&mut live, d(2027, 2, 15)).unwrap();
    let before_day_end = rt.take_postings(&mut live).unwrap();
    assert!(
        names(&rt, &before_day_end)
            .iter()
            .all(|(_, n, _)| *n != "repay")
    );
    // On the open day, an end-of-day instalment not yet posted is history all the same.
    assert!(matches!(
        rt.fix_instalment_live(&mut live, d(2027, 2, 15), dec!(1)),
        Err(Error::InvalidParams(_))
    ));

    rt.advance(&mut live, d(2027, 2, 16)).unwrap();
    let posted = rt.take_postings(&mut live).unwrap();
    assert!(names(&rt, &posted).contains(&(d(2027, 2, 15), "repay", payment)));

    // Through the maturity day-end, the loan is repaid.
    rt.advance(&mut live, d(2028, 1, 16)).unwrap();
    assert_eq!(rt.position(&live, "principal").unwrap(), dec!(0));
}

#[test]
fn past_instalments_are_frozen_and_future_ones_can_change() {
    let rt = mortgage_rt();
    let mut live = rt.open_live(mortgage_params()).unwrap();
    let first = rt.calculate_payment_live(&mut live, false).unwrap().payment;
    rt.advance(&mut live, d(2025, 3, 20)).unwrap();
    rt.take_postings(&mut live).unwrap();

    let past = d(2025, 2, 15);
    for e in [
        rt.fix_instalment_live(&mut live, past, dec!(100))
            .unwrap_err(),
        rt.unfix_instalment_live(&mut live, past).unwrap_err(),
        rt.calculate_payment_from_live(&mut live, d(2025, 3, 1), false)
            .unwrap_err(),
        rt.calculate_payment_from_live(&mut live, d(2025, 3, 20), false)
            .unwrap_err(),
    ] {
        assert!(matches!(e, Error::InvalidParams(_)), "{e:?}");
    }
    assert!(
        rt.fix_instalment_live(&mut live, past, dec!(100))
            .unwrap_err()
            .message()
            .contains("on or before the open day 2025-03-20")
    );

    // Future slots can be fixed, unfixed and re-solved; past slots keep their amounts.
    rt.fix_instalment_live(&mut live, d(2025, 4, 15), dec!(10_000))
        .unwrap();
    let resolved = rt.calculate_payment_live(&mut live, false).unwrap();
    assert!(resolved.payment < first);
    let slots = rt.instalments_live(&live);
    assert_eq!(slots[0], (d(2025, 2, 15), first));
    assert_eq!(slots[1], (d(2025, 3, 15), first));
    assert_eq!(slots[2], (d(2025, 4, 15), dec!(10_000)));
    assert_eq!(slots[3], (d(2025, 5, 15), resolved.payment));
    rt.unfix_instalment_live(&mut live, d(2025, 4, 15)).unwrap();
    let level = rt
        .calculate_payment_from_live(&mut live, d(2025, 3, 21), false)
        .unwrap();
    let slots = rt.instalments_live(&live);
    assert_eq!(slots[1].1, first);
    assert_eq!(slots[2].1, level.payment);

    // A known payment applies to calculated future slots only.
    rt.apply_calculated_instalment_live(&mut live, dec!(2_900))
        .unwrap();
    let slots = rt.instalments_live(&live);
    assert_eq!(slots[1].1, first);
    assert!(slots[2..].iter().all(|(_, a)| *a == dec!(2_900)));
}

#[test]
fn solving_starts_from_the_live_positions() {
    let rt = mortgage_rt();
    let mut live = rt.open_live(mortgage_params()).unwrap();
    let first = rt.calculate_payment_live(&mut live, true).unwrap().payment;
    rt.advance(&mut live, d(2025, 3, 20)).unwrap();
    rt.take_postings(&mut live).unwrap();
    assert_eq!(
        rt.post(&mut live, &ext("redemption", dec!(50_000), d(2025, 3, 20)))
            .unwrap(),
        PostOutcome::Posted
    );
    rt.take_postings(&mut live).unwrap();
    let positions = live.positions().to_vec();

    let solved = rt.calculate_payment_live(&mut live, true).unwrap();
    assert!(solved.payment < first);
    assert_eq!(solved.balance, dec!(0));
    // Solving leaves the live positions and open day alone.
    assert_eq!(live.positions(), positions.as_slice());
    assert_eq!(live.open_day(), d(2025, 3, 20));

    // The forecast from today's positions repays exactly on the maturity.
    let end = rt.forecast_live(&live, mortgage::END).unwrap();
    assert_eq!(rt.position(&end, "principal").unwrap(), dec!(0));

    // The same answer as a forecast account given the prepayment as an external posting.
    let mut f = rt.open(mortgage_params()).unwrap();
    for (date, amount) in rt.instalments_live(&live).into_iter().take(2) {
        rt.fix_instalment(&mut f, date, amount).unwrap();
    }
    let external = group_by_date(vec![ext("redemption", dec!(50_000), d(2025, 3, 20))]);
    rt.forecast_with_external(&mut f, d(2025, 3, 20), &external)
        .unwrap();
    assert_eq!(f.positions(), positions.as_slice());
}

#[test]
fn forecast_live_projects_a_copy_and_leaves_the_account_alone() {
    let rt = mortgage_rt();
    let mut live = rt.open_live(mortgage_params()).unwrap();
    rt.calculate_payment_live(&mut live, true).unwrap();
    rt.advance(&mut live, d(2025, 3, 20)).unwrap();
    let untaken = live.transactions().len();
    let before = serde_json::to_value(&live).unwrap();

    let projected = rt.forecast_live(&live, d(2026, 1, 1)).unwrap();
    assert_eq!(serde_json::to_value(&live).unwrap(), before);
    assert_eq!(live.transactions().len(), untaken);
    assert_eq!(projected.forecast_from(), Some(d(2025, 3, 20)));

    // The projection holds only postings after today's positions, including future instalments.
    let posted = names(&rt, projected.transactions());
    assert!(posted.iter().all(|(date, _, _)| *date >= d(2025, 3, 20)));
    let redemptions: Vec<Date> = posted
        .iter()
        .filter(|(_, n, _)| *n == "redemption")
        .map(|(date, _, _)| *date)
        .collect();
    assert_eq!(redemptions.first(), Some(&d(2025, 4, 15)));
    assert_eq!(redemptions.last(), Some(&d(2025, 12, 15)));

    // It ends where the forecast account with the same instalments does.
    let mut f = forecast_twin(&rt, mortgage_params(), &live);
    rt.forecast(&mut f, d(2026, 1, 1)).unwrap();
    assert_eq!(projected.positions(), f.positions());

    // Advancing the live account gets there too.
    rt.advance(&mut live, d(2026, 1, 1)).unwrap();
    assert_eq!(live.positions(), f.positions());

    // A projection with external postings; one before today is refused.
    let external = group_by_date(vec![ext("redemption", dec!(1_000), d(2026, 2, 1))]);
    let with = rt
        .forecast_live_with_external(&live, d(2026, 2, 2), &external)
        .unwrap();
    let without = rt.forecast_live(&live, d(2026, 2, 2)).unwrap();
    assert!(rt.position(&with, "principal").unwrap() < rt.position(&without, "principal").unwrap());
    let early = group_by_date(vec![ext("redemption", dec!(1), d(2025, 12, 1))]);
    assert!(matches!(
        rt.forecast_live_with_external(&live, d(2026, 2, 2), &early),
        Err(Error::InvalidParams(_))
    ));

    // Re-forecasting the projection starts from the same live positions again.
    let mut again = without.clone();
    rt.forecast(&mut again, d(2026, 2, 2)).unwrap();
    assert_eq!(again.positions(), without.positions());
}

#[test]
fn back_valued_posting_replays_instalments_and_resolve_changes_only_future_slots() {
    let rt = mortgage_rt();
    let mut live = rt.open_live(mortgage_params()).unwrap();
    let first = rt.calculate_payment_live(&mut live, false).unwrap().payment;
    rt.take_postings(&mut live).unwrap();
    rt.advance(&mut live, d(2025, 3, 1)).unwrap();
    rt.take_postings(&mut live).unwrap();
    rt.advance(&mut live, d(2025, 3, 20)).unwrap();
    let history = rt.take_postings(&mut live).unwrap();
    assert!(names(&rt, &history).contains(&(d(2025, 3, 15), "redemption", first)));

    let prepayment = ext("redemption", dec!(20_000), d(2025, 3, 10));
    let mut replay: Vec<Transaction> = history
        .iter()
        .filter(|t| t.value_date >= prepayment.value_date)
        .cloned()
        .collect();
    replay.sort_by_key(|t| t.sequence);
    assert_eq!(
        rt.post_back_valued(&mut live, &prepayment, &replay)
            .unwrap(),
        PostOutcome::Posted
    );
    let returned = rt.take_postings(&mut live).unwrap();
    // The instalment on 2025-03-15 is not adjusted: it posts the same amount again.
    assert!(
        returned
            .iter()
            .filter(|t| t.adjustment)
            .all(|t| rt.product().transaction_type_name(t.transaction_type) != Some("redemption"))
    );

    // The account matches a forecast with the prepayment as an external posting.
    let mut f = forecast_twin(&rt, mortgage_params(), &live);
    let external = group_by_date(vec![prepayment.clone()]);
    rt.forecast_with_external(&mut f, d(2025, 3, 20), &external)
        .unwrap();
    assert_eq!(live.positions(), f.positions());

    // Re-solving now lowers the future payments only.
    let solved = rt.calculate_payment_live(&mut live, false).unwrap();
    assert!(solved.payment < first);
    let slots = rt.instalments_live(&live);
    assert_eq!(slots[0].1, first);
    assert_eq!(slots[1].1, first);
    assert_eq!(slots[2].1, solved.payment);
}

#[test]
fn apply_changes_resolves_future_instalments_only() {
    let rt = mortgage_rt();
    let mut live = rt.open_live(mortgage_params()).unwrap();
    let first = rt.calculate_payment_live(&mut live, false).unwrap().payment;
    rt.take_postings(&mut live).unwrap();
    rt.advance(&mut live, d(2025, 3, 1)).unwrap();
    rt.take_postings(&mut live).unwrap();
    rt.advance(&mut live, d(2025, 3, 20)).unwrap();
    let history = rt.take_postings(&mut live).unwrap();

    // A backdated change replays within the window; the past slots keep their amounts.
    let replay: Vec<Transaction> = history
        .iter()
        .filter(|t| t.value_date >= d(2025, 3, 5))
        .cloned()
        .collect();
    let applied = rt
        .apply_changes(
            &mut live,
            &[AccountChange::Date {
                name: "end_date".into(),
                from: d(2025, 3, 5),
                value: d(2045, 1, 15),
            }],
            &replay,
        )
        .unwrap();
    let shorter = applied.solved.unwrap().payment;
    assert!(shorter > first);
    let slots = rt.instalments_live(&live);
    assert_eq!(
        &slots[..2],
        &[(d(2025, 2, 15), first), (d(2025, 3, 15), first)]
    );
    assert_eq!(slots[2].1, shorter);
    assert_eq!(slots.last().unwrap().0, d(2045, 1, 15));
    // Replaying posts the frozen 2025-03-15 instalment again: no redemption adjustment.
    let adjustments = rt.take_postings(&mut live).unwrap();
    assert!(
        adjustments
            .iter()
            .all(|t| rt.product().transaction_type_name(t.transaction_type) != Some("redemption"))
    );
    let end = rt.forecast_live(&live, d(2045, 1, 15)).unwrap();
    assert!(rt.position(&end, "principal").unwrap() <= dec!(0));

    // A forward change: the maturity moves out; future payments fall.
    let applied = rt
        .apply_changes(
            &mut live,
            &[AccountChange::Date {
                name: "end_date".into(),
                from: d(2025, 4, 1),
                value: d(2060, 1, 15),
            }],
            &[],
        )
        .unwrap();
    let longer = applied.solved.unwrap().payment;
    assert!(longer < first);
    let slots = rt.instalments_live(&live);
    assert_eq!(slots.last().unwrap().0, d(2060, 1, 15));
    assert_eq!(
        &slots[..2],
        &[(d(2025, 2, 15), first), (d(2025, 3, 15), first)]
    );
    assert_eq!(slots[2].1, longer);
    assert_eq!(rt.payment_cutoff_live(&live).unwrap(), Some(d(2060, 1, 15)));

    // A change before the back-value window is refused, leaving the account as it was.
    let before = rt.instalments_live(&live);
    assert!(matches!(
        rt.apply_changes(
            &mut live,
            &[AccountChange::Property {
                name: "payment".into(),
                from: d(2025, 1, 20),
                value: dec!(1),
            }],
            &history,
        ),
        Err(Error::OutsideBackValueWindow { .. })
    ));
    assert_eq!(rt.instalments_live(&live), before);
}

#[test]
fn state_round_trips_with_instalments() {
    let rt = personal_loan_rt();
    let mut live = rt.open_live(loan_params()).unwrap();
    rt.calculate_payment_live(&mut live, true).unwrap();
    rt.advance(&mut live, d(2027, 4, 1)).unwrap();
    rt.fix_instalment_live(&mut live, d(2027, 6, 15), dec!(2_000))
        .unwrap();
    rt.calculate_payment_live(&mut live, true).unwrap();
    rt.take_postings(&mut live).unwrap();

    // save_state / load_state
    let state = rt.save_state(&live).unwrap();
    let json = serde_json::to_string(&state).unwrap();
    let mut loaded = rt
        .load_state(serde_json::from_str::<AccountState>(&json).unwrap())
        .unwrap();
    assert_eq!(rt.instalments_live(&loaded), rt.instalments_live(&live));
    // The fixed slot is still fixed: a re-solve keeps it.
    rt.calculate_payment_live(&mut loaded, true).unwrap();
    assert!(
        rt.instalments_live(&loaded)
            .contains(&(d(2027, 6, 15), dec!(2_000)))
    );
    assert_eq!(rt.instalments_live(&loaded), rt.instalments_live(&live));

    // serde LiveAccount / reopen_live
    let raw: LiveAccount = serde_json::from_str(&serde_json::to_string(&live).unwrap()).unwrap();
    let mut reopened = rt.reopen_live(raw).unwrap();
    assert_eq!(rt.instalments_live(&reopened), rt.instalments_live(&live));

    // All three run on to the same closing positions.
    for acc in [&mut live, &mut loaded, &mut reopened] {
        rt.advance(acc, d(2028, 1, 16)).unwrap();
    }
    assert_eq!(rt.position(&live, "principal").unwrap(), dec!(0));
    assert_eq!(loaded.positions(), live.positions());
    assert_eq!(reopened.positions(), live.positions());

    // The state of a product without an instalment keeps its 0.3.1 shape.
    let deposit_rt = common::deposit::runtime();
    let deposit = deposit_rt
        .open_live(OpenParams::new(d(2027, 1, 1)))
        .unwrap();
    let json = serde_json::to_value(deposit_rt.save_state(&deposit).unwrap()).unwrap();
    assert!(json.get("instalments").is_none());

    // Shape and terms checks still hold for an instalment state.
    let mut other = state.clone();
    other.shape ^= 1;
    assert!(matches!(
        rt.load_state(other),
        Err(Error::AccountMismatch(_))
    ));
    let mut bad = state;
    bad.instalments.push((d(2026, 1, 1), dec!(1), false));
    assert!(matches!(rt.load_state(bad), Err(Error::AccountMismatch(_))));
}

#[test]
fn pending_and_roll_post_the_instalment_and_go_stale_on_a_resolve() {
    let rt = mortgage_rt();
    let mut live = rt.open_live(mortgage_params()).unwrap();
    let payment = rt.calculate_payment_live(&mut live, false).unwrap().payment;
    rt.advance(&mut live, d(2025, 2, 14)).unwrap();
    rt.take_postings(&mut live).unwrap();

    let mut rolled = live.clone();
    let pending = rt.pending(&rolled).unwrap();
    assert!(names(&rt, &pending.postings).contains(&(d(2025, 2, 15), "redemption", payment)));
    rt.roll(&mut rolled, &pending).unwrap();
    let mut advanced = live.clone();
    rt.advance(&mut advanced, d(2025, 2, 15)).unwrap();
    assert_eq!(rolled.positions(), advanced.positions());

    // Re-solving changes tomorrow's instalment: the pending day-end is stale.
    let pending = rt.pending(&live).unwrap();
    rt.fix_instalment_live(&mut live, d(2025, 2, 15), dec!(5_000))
        .unwrap();
    assert!(matches!(
        rt.roll(&mut live, &pending),
        Err(Error::StalePending {
            reason: PendingStaleReason::TermsChanged,
            ..
        })
    ));
}

#[test]
fn live_instalment_calls_refuse_a_product_without_an_instalment() {
    let rt = common::deposit::runtime();
    let mut acc = rt.open_live(OpenParams::new(d(2027, 1, 1))).unwrap();
    assert!(rt.instalments_live(&acc).is_empty());
    assert_eq!(rt.payment_cutoff_live(&acc).unwrap(), None);
    assert!(matches!(
        rt.calculate_payment_live(&mut acc, false),
        Err(Error::UnsolvablePayment(_))
    ));
    // Forecasting a live account works without an instalment too.
    let mut f = rt.open(OpenParams::new(d(2027, 1, 1))).unwrap();
    rt.advance(&mut acc, d(2027, 2, 1)).unwrap();
    let projected = rt.forecast_live(&acc, d(2027, 6, 1)).unwrap();
    rt.forecast(&mut f, d(2027, 6, 1)).unwrap();
    assert_eq!(projected.positions(), f.positions());
}

#[test]
fn a_frozen_instalment_type_is_reposted_as_stored_on_a_replay() {
    let mut p = mortgage::product();
    p.max_back_value_days = 40;
    p.transaction_types
        .iter_mut()
        .find(|t| t.name == "redemption")
        .unwrap()
        .frozen = true;
    p.add_transaction_type("prepay", false).debit("principal");
    let rt = AccountTypeRuntime::new(p).unwrap();
    let mut live = rt.open_live(mortgage_params()).unwrap();
    let first = rt.calculate_payment_live(&mut live, false).unwrap().payment;
    rt.advance(&mut live, d(2025, 3, 10)).unwrap();
    rt.take_postings(&mut live).unwrap();
    rt.advance(&mut live, d(2025, 3, 20)).unwrap();
    let history = rt.take_postings(&mut live).unwrap();

    let prepayment = ext("prepay", dec!(20_000), d(2025, 3, 10));
    assert_eq!(
        rt.post_back_valued(&mut live, &prepayment, &history)
            .unwrap(),
        PostOutcome::Posted
    );
    let returned = rt.take_postings(&mut live).unwrap();
    assert!(
        returned
            .iter()
            .all(|t| rt.product().transaction_type_name(t.transaction_type) != Some("redemption"))
    );

    let mut f = forecast_twin(&rt, mortgage_params(), &live);
    rt.forecast_with_external(&mut f, d(2025, 3, 20), &group_by_date(vec![prepayment]))
        .unwrap();
    assert_eq!(live.positions(), f.positions());
    assert_eq!(rt.instalments_live(&live)[1].1, first);
}

/// A payment holiday attached back-dated over an instalment already paid: the paid instalment
/// stays history (posted, listed, stored) though the new terms no longer have it.
#[test]
fn a_backdated_holiday_over_a_paid_instalment_keeps_it_as_history() {
    let rt = mortgage_rt();
    let mut live = rt.open_live(mortgage_params()).unwrap();
    let first = rt.calculate_payment_live(&mut live, false).unwrap().payment;
    rt.advance(&mut live, d(2025, 3, 1)).unwrap();
    rt.take_postings(&mut live).unwrap();
    // The open day is an instalment date: its start-of-day instalment has posted.
    rt.advance(&mut live, d(2025, 3, 15)).unwrap();
    let history = rt.take_postings(&mut live).unwrap();
    assert!(names(&rt, &history).contains(&(d(2025, 3, 15), "redemption", first)));

    let holiday = AccountRule {
        id: "holiday".into(),
        effective_from: d(2025, 3, 1),
        effective_to: Some(d(2025, 6, 1)),
        recorded_on: d(2025, 3, 15),
        action: RuleAction::Suppress {
            kind: RuleKind::Schedule,
            name: "redemption".into(),
        },
    };
    let solved = rt
        .apply_changes(&mut live, &[AccountChange::Attach(holiday)], &history)
        .unwrap()
        .solved
        .unwrap();
    assert!(solved.payment > first);
    let slots = rt.instalments_live(&live);
    assert_eq!(
        &slots[..2],
        &[(d(2025, 2, 15), first), (d(2025, 3, 15), first)]
    );
    assert_eq!(slots[2], (d(2025, 6, 15), solved.payment));
    let returned = rt.take_postings(&mut live).unwrap();
    assert!(
        names(&rt, &returned)
            .iter()
            .all(|(_, n, _)| *n != "redemption")
    );

    // The paid slot on the open day survives save/load and reopen_live; the future ones match.
    let state = rt.save_state(&live).unwrap();
    assert!(state.instalments.contains(&(d(2025, 3, 15), first, false)));
    let loaded = rt.load_state(state).unwrap();
    assert_eq!(rt.instalments_live(&loaded), slots);
    let raw: LiveAccount = serde_json::from_str(&serde_json::to_string(&live).unwrap()).unwrap();
    assert_eq!(rt.instalments_live(&rt.reopen_live(raw).unwrap()), slots);
}

#[test]
fn stored_instalments_are_checked_on_load() {
    let rt = mortgage_rt();
    let mut live = rt.open_live(mortgage_params()).unwrap();
    rt.calculate_payment_live(&mut live, true).unwrap();
    rt.advance(&mut live, d(2025, 3, 20)).unwrap();
    rt.take_postings(&mut live).unwrap();
    let state = rt.save_state(&live).unwrap();
    assert_eq!(state.adjusted_last, Some(mortgage::END));

    // A past slot is history as stored, even on the start date.
    let mut past = state.clone();
    past.instalments
        .insert(0, (mortgage::START, dec!(7), false));
    let loaded = rt.load_state(past).unwrap();
    assert_eq!(rt.instalments_live(&loaded)[0], (mortgage::START, dec!(7)));

    // A future slot off the product's dates, a missing one, or a duplicate is refused.
    let mut moved = state.clone();
    moved.instalments[5].0 = d(2025, 7, 16);
    let mut missing = state.clone();
    missing.instalments.remove(5);
    let mut twice = state.clone();
    twice.instalments.push(twice.instalments[5]);
    for bad in [moved, missing, twice] {
        assert!(matches!(rt.load_state(bad), Err(Error::AccountMismatch(_))));
    }

    // The latest slot date the state format allows, and one day past it.
    let last = mortgage::START
        .checked_add(jiff::Span::new().days(50 * 366 + 2))
        .unwrap();
    let mut at_limit = state.clone();
    at_limit.instalments.push((last, dec!(1), false));
    let e = rt.load_state(at_limit).unwrap_err();
    assert!(
        e.message().contains("differ from product"),
        "{}",
        e.message()
    );
    let mut past_limit = state.clone();
    past_limit
        .instalments
        .push((last.tomorrow().unwrap(), dec!(1), false));
    let e = rt.load_state(past_limit).unwrap_err();
    assert!(
        e.message().contains("outside the account's dates"),
        "{}",
        e.message()
    );

    // An adjusted instalment with no slot.
    let mut adjusted = state.clone();
    adjusted.adjusted_last = Some(d(2030, 1, 1));
    assert!(matches!(
        rt.load_state(adjusted),
        Err(Error::AccountMismatch(_))
    ));

    // A product without an instalment refuses stored instalments.
    let deposit_rt = common::deposit::runtime();
    let deposit = deposit_rt
        .open_live(OpenParams::new(d(2027, 1, 1)))
        .unwrap();
    let mut raw = serde_json::to_value(&deposit).unwrap();
    raw["instalments"] = serde_json::json!([[40, "1", false]]);
    let raw: LiveAccount = serde_json::from_value(raw).unwrap();
    assert!(matches!(
        deposit_rt.reopen_live(raw),
        Err(Error::AccountMismatch(_))
    ));
}

#[test]
fn open_day_boundaries_for_projections_and_known_payments() {
    let rt = mortgage_rt();
    let mut live = rt.open_live(mortgage_params()).unwrap();
    let solved = rt.calculate_payment_live(&mut live, true).unwrap();
    rt.advance(&mut live, d(2025, 3, 15)).unwrap();
    rt.take_postings(&mut live).unwrap();

    // A projection to the open day itself is today's positions; one before it is refused.
    let today = rt.forecast_live(&live, d(2025, 3, 15)).unwrap();
    assert_eq!(today.positions(), live.positions());
    assert!(today.transactions().is_empty());
    assert!(matches!(
        rt.forecast_live(&live, d(2025, 3, 14)),
        Err(Error::InvalidParams(_))
    ));

    // A known payment leaves the open day's slot, fixed slots and the adjusted last slot alone.
    rt.fix_instalment_live(&mut live, d(2025, 5, 15), dec!(9_000))
        .unwrap();
    rt.apply_calculated_instalment_live(&mut live, dec!(2_500))
        .unwrap();
    let slots = rt.instalments_live(&live);
    assert_eq!(slots[1], (d(2025, 3, 15), solved.payment));
    assert_eq!(slots[2], (d(2025, 4, 15), dec!(2_500)));
    assert_eq!(slots[3], (d(2025, 5, 15), dec!(9_000)));
    assert_eq!(slots.last().unwrap(), &(mortgage::END, solved.last_payment));
    assert_ne!(solved.last_payment, dec!(2_500));
}

/// Solving a projection from `forecast_live` treats the open day and earlier as history, as the
/// live calls do; a later `from` is kept.
#[test]
fn solving_a_projection_leaves_its_history_alone() {
    let rt = mortgage_rt();
    let mut live = rt.open_live(mortgage_params()).unwrap();
    rt.calculate_payment_live(&mut live, false).unwrap();
    rt.advance(&mut live, d(2025, 3, 20)).unwrap();
    rt.take_postings(&mut live).unwrap();
    rt.post(&mut live, &ext("redemption", dec!(30_000), d(2025, 3, 20)))
        .unwrap();
    rt.take_postings(&mut live).unwrap();
    let before = rt.instalments_live(&live);

    let mut projected = rt.forecast_live(&live, d(2025, 3, 20)).unwrap();
    let from_projection = rt.calculate_payment(&mut projected, false).unwrap();
    let mut solved_live = live.clone();
    let expected = rt.calculate_payment_live(&mut solved_live, false).unwrap();
    assert_eq!(from_projection, expected);
    assert_eq!(
        rt.instalments(&projected),
        rt.instalments_live(&solved_live)
    );
    assert_eq!(&rt.instalments(&projected)[..2], &before[..2]);

    // A `from` after the open day is honoured: the slots before it keep their amounts.
    let mut later = rt.forecast_live(&live, d(2025, 3, 20)).unwrap();
    let from_june = rt
        .calculate_payment_from(&mut later, d(2025, 6, 1), false)
        .unwrap();
    let slots = rt.instalments(&later);
    assert_eq!(&slots[..4], &before[..4]);
    assert_eq!(slots[4], (d(2025, 6, 15), from_june.payment));
}
