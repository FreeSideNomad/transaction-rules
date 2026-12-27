//! Changes to a projection of a live account are refused; the change belongs on the live account.
mod common;
use common::mortgage;
use rust_decimal_macros::dec;
use transaction_rules::*;

fn d(m: i8, day: i8) -> Date {
    Date::new(2027, m, day).unwrap()
}

/// An account with a balance of 100, fed interest of `balance * rate` each day end.
fn saver() -> (AccountTypeRuntime, LiveAccount) {
    let mut p = AccountType::new("saver");
    p.add_position_type("balance");
    p.add_position_type("interest");
    p.add_property_type("rate");
    p.add_transaction_type("deposit", false).credit("balance");
    p.add_transaction_type("accrue", false).credit("interest");
    p.add_schedule_type(ScheduleType::new(
        "daily",
        Frequency::Daily,
        EndType::NoEnd,
        "1",
        "account.start_date",
    ));
    p.add_scheduled_transaction(
        "accrue",
        "daily",
        Timing::EndOfDay,
        "accrue",
        "account.balance * account.rate",
    );
    let rt = AccountTypeRuntime::new(p).unwrap();
    let params = OpenParams::new(d(1, 1)).with_property("rate", dec!(0.01));
    let mut live = rt.open_live(params).unwrap();
    let deposit = ExternalTransaction {
        transaction_type: "deposit".into(),
        amount: dec!(100),
        value_date: d(1, 1),
        detail: None,
    };
    rt.post(&mut live, &deposit).unwrap();
    rt.advance(&mut live, d(2, 1)).unwrap();
    rt.take_postings(&mut live).unwrap();
    (rt, live)
}

fn rate_from(from: Date) -> AccountChange {
    AccountChange::Property {
        name: "rate".into(),
        from,
        value: dec!(0.02),
    }
}

#[test]
fn a_projection_refuses_changes_and_stays_as_it_was() {
    let (rt, live) = saver();
    let mut projection = rt.projection(&live).unwrap();
    rt.forecast(&mut projection, d(3, 1)).unwrap();
    let before = serde_json::to_string(&projection).unwrap();
    // before, on and after the business date
    for from in [d(1, 10), d(2, 1), d(2, 10)] {
        let e = rt
            .apply_changes(&mut projection, &[rate_from(from)], &[])
            .unwrap_err();
        assert!(matches!(e, Error::InvalidParams(_)), "{e:?}");
        assert_eq!(
            e.message(),
            "a projection of a live account cannot be changed: apply the changes to a clone of \
             the live account and take a new projection of it"
        );
        assert_eq!(serde_json::to_string(&projection).unwrap(), before);
    }
    rt.apply_changes(&mut projection, &[], &[]).unwrap();
    assert_eq!(serde_json::to_string(&projection).unwrap(), before);
    assert_eq!(projection.forecast_from(), Some(d(2, 1)));
}

#[test]
fn a_change_is_projected_from_a_changed_clone_of_the_live_account() {
    let (rt, live) = saver();
    let mut changed = live.clone();
    rt.apply_changes(&mut changed, &[rate_from(d(2, 10))], &[])
        .unwrap();
    let mut projection = rt.projection(&changed).unwrap();
    rt.forecast(&mut projection, d(3, 1)).unwrap();
    // 1 a day for the 31 days of January and 9 of February, then 2 a day for 19 days
    assert_eq!(projection.positions(), [dec!(100), dec!(78)]);
    rt.advance(&mut changed, d(3, 1)).unwrap();
    assert_eq!(changed.positions(), projection.positions());
    assert_eq!(live.positions(), [dec!(100), dec!(31)]);
}

#[test]
fn a_saved_projection_still_starts_from_the_live_balance() {
    let (rt, live) = saver();
    let projection = rt.projection(&live).unwrap();
    let json = serde_json::to_string(&projection).unwrap();
    let mut loaded = rt.reopen(serde_json::from_str(&json).unwrap()).unwrap();
    assert_eq!(loaded.forecast_from(), Some(d(2, 1)));
    rt.forecast(&mut loaded, d(3, 1)).unwrap();
    // 31 days of January and 28 of February
    assert_eq!(loaded.positions(), [dec!(100), dec!(59)]);
}

#[test]
fn instalment_calls_keep_a_projection_on_the_live_balance() {
    let rt = AccountTypeRuntime::new(mortgage::product()).unwrap();
    let mut live = rt.open_live(mortgage::params()).unwrap();
    rt.calculate_payment(&mut live, false).unwrap();
    rt.advance(&mut live, Date::new(2025, 3, 20).unwrap())
        .unwrap();
    let day = Some(live.business_date());
    let next = Date::new(2025, 4, 15).unwrap();
    let mut projection = rt.projection(&live).unwrap();
    let kept = |p: &ForecastAccount| {
        assert_eq!(p.forecast_from(), day);
        let mut p = p.clone();
        rt.forecast(&mut p, live.business_date()).unwrap();
        assert_eq!(p.positions(), live.positions());
    };
    rt.fix_instalment(&mut projection, next, dec!(5000))
        .unwrap();
    kept(&projection);
    rt.unfix_instalment(&mut projection, next).unwrap();
    kept(&projection);
    rt.apply_calculated_instalment(&mut projection, dec!(3000))
        .unwrap();
    kept(&projection);
    rt.calculate_payment(&mut projection, true).unwrap();
    kept(&projection);
}

/// The engine processes 50 years from the start date. A forecast past them is refused, where it used
/// to stop without a word.
#[test]
fn a_forecast_past_the_horizon_is_refused() {
    let (rt, mut live) = saver();
    let far = |year, day| Date::new(year, 1, day).unwrap();
    let refused = |e: Error, to: Date| {
        assert!(matches!(e, Error::InvalidParams(_)), "{e:?}");
        assert_eq!(
            e.message(),
            format!(
                "cannot forecast to {to}: an account opened on 2027-01-01 is forecast for 50 years, \
                 to 2077-01-01"
            )
        );
    };
    let mut forecast = rt
        .open(OpenParams::new(d(1, 1)).with_property("rate", dec!(0.01)))
        .unwrap();
    rt.forecast(&mut forecast, far(2077, 1)).unwrap();
    let before = serde_json::to_string(&forecast).unwrap();
    refused(
        rt.forecast(&mut forecast, far(2077, 2)).unwrap_err(),
        far(2077, 2),
    );
    assert_eq!(serde_json::to_string(&forecast).unwrap(), before);

    // a projection has the account's horizon, not one from the business date
    rt.advance(&mut live, far(2076, 1)).unwrap();
    rt.take_postings(&mut live).unwrap();
    let mut projection = rt.projection(&live).unwrap();
    rt.forecast(&mut projection, far(2077, 1)).unwrap();
    rt.advance(&mut live, far(2077, 1)).unwrap();
    assert_eq!(projection.positions(), live.positions());
    refused(
        rt.forecast(&mut projection, far(2077, 2)).unwrap_err(),
        far(2077, 2),
    );
    rt.advance(&mut live, far(2078, 1)).unwrap();
    refused(
        rt.forecast(&mut rt.projection(&live).unwrap(), far(2079, 1))
            .unwrap_err(),
        far(2079, 1),
    );
}
