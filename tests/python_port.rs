//! One-to-one port of the transaction-accounts 0.2.1 Python test suite (21 tests).
//! Module = Python test file, test name = Python test name.
mod common;

use common::*;
use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use std::collections::BTreeMap;
use transaction_rules::*;

fn close(a: Decimal, b: Decimal, places: u32) -> bool {
    (a - b).abs().round_dp(places).is_zero()
}

macro_rules! assert_almost_eq {
    ($a:expr_2021, $b:expr_2021, $places:expr_2021) => {{
        let (a, b) = ($a, $b);
        assert!(close(a, b, $places), "{a} != {b} to {} places", $places);
    }};
}

// ---- test_calendar.py ----------------------------------------------------------
mod test_calendar {
    use super::*;

    #[test]
    fn test_long_weekend() {
        let calendar = get_euro_calendar();
        assert!(calendar.is_business_day(d(2019, 4, 18)));
        assert!(!calendar.is_business_day(d(2019, 4, 19))); // good friday
        assert!(!calendar.is_business_day(d(2019, 4, 20))); // saturday
        assert!(!calendar.is_business_day(d(2019, 4, 21))); // sunday
        assert!(!calendar.is_business_day(d(2019, 4, 22))); // easter monday
        assert!(calendar.is_business_day(d(2019, 4, 23)));

        assert_eq!(
            d(2019, 4, 23),
            calendar.try_get_next_business_day(d(2019, 4, 19)).unwrap()
        );
        assert_eq!(
            d(2019, 4, 18),
            calendar
                .try_get_previous_business_day(d(2019, 4, 22))
                .unwrap()
        );

        use BusinessDayCalculation::*;
        assert_eq!(
            d(2019, 4, 23),
            calendar
                .try_get_calculated_business_day(d(2019, 4, 19), NextBusinessDay)
                .unwrap()
        );
        assert_eq!(
            d(2019, 4, 18),
            calendar
                .try_get_calculated_business_day(d(2019, 4, 22), PreviousBusinessDay)
                .unwrap()
        );
        assert_eq!(
            d(2019, 4, 18),
            calendar
                .try_get_calculated_business_day(d(2019, 4, 20), ClosestBusinessDayOrNext)
                .unwrap()
        );
        assert_eq!(
            d(2019, 4, 23),
            calendar
                .try_get_calculated_business_day(d(2019, 4, 21), ClosestBusinessDayOrNext)
                .unwrap()
        );
        assert_eq!(
            d(2019, 8, 30),
            calendar
                .try_get_calculated_business_day(d(2019, 8, 31), NextBusinessDayThisMonthOrPrevious)
                .unwrap()
        );
        assert_eq!(
            d(2019, 9, 30),
            calendar
                .try_get_calculated_business_day(d(2019, 9, 29), NextBusinessDayThisMonthOrPrevious)
                .unwrap()
        );
        assert_eq!(
            d(2019, 9, 29),
            calendar
                .try_get_calculated_business_day(d(2019, 9, 29), AnyDay)
                .unwrap()
        );
    }
}

// ---- test_configuration.py -------------------------------------------------------
mod test_configuration {
    use super::*;

    #[test]
    fn test_serialize() {
        let account_type = create_savings_account();
        let text = serde_json::to_string(&account_type).unwrap();
        let account_type2: AccountType = serde_json::from_str(&text).unwrap();
        assert_eq!(text, serde_json::to_string(&account_type2).unwrap());
    }

    #[test]
    fn test_get_max_when_empy() {
        let rate_type = RateType::new("rates");
        assert_eq!(Decimal::ZERO, rate_type.get_max_to_amount(d(2019, 7, 1)));
    }

    #[test]
    fn test_get_max_when_non_empy() {
        let mut rate_type = RateType::new("rates");
        rate_type.add_tier(d(2019, 1, 1), dec!(100), dec!(5));
        assert_eq!(dec!(100), rate_type.get_max_to_amount(d(2019, 1, 1)));
    }
}

// ---- test_loanGiven.py -----------------------------------------------------------
mod test_loan_given {
    use super::*;
    use transaction_rules::jiff::ToSpan;

    fn loan_params(start: Date, end: Date) -> OpenParams {
        OpenParams {
            start_date: Some(start),
            properties: vec![
                ("advance".into(), dec!(624000).into()),
                ("payment".into(), dec!(0).into()),
            ],
            dates: vec![
                ("accrual_start".into(), start.into()),
                ("end_date".into(), end.into()),
            ],
            ..Default::default()
        }
    }

    /// `create_loan_account`: interest and redemption schedules start on 31 March and
    /// additionally include the end date.
    fn create_loan_account(rt: &AccountTypeRuntime, start: Date) -> (ForecastAccount, Date) {
        let end = start + 25.years();
        let acc = rt.open(loan_params(start, end)).unwrap();
        let mut schedules = Vec::new();
        for name in ["interest", "redemption"] {
            let mut s = rt.schedule(&acc, name).unwrap().clone();
            s.start_date = d(2013, 3, 31);
            s.end_date = Some(end);
            s.include_dates.push(end);
            schedules.push((name.to_string(), s));
        }
        let mut params = loan_params(start, end);
        params.schedules = schedules;
        let acc = rt.open(params).unwrap();
        // the Python helper also serialises the account; make sure that works
        serde_json::to_string(&acc).unwrap();
        (acc, end)
    }

    /// Python reads a `loan_given.json` fixture that is not shipped in the sdist; the intent
    /// (a loan configuration loads from JSON and opens an account with 5 positions) is kept.
    #[test]
    fn test_serialize() {
        let json = serde_json::to_string(&create_loan_given_account()).unwrap();
        let account_type: AccountType = serde_json::from_str(&json).unwrap();
        let rt = AccountTypeRuntime::new(account_type.clone()).unwrap();
        let start = d(2013, 3, 8);
        let acc = rt.open(loan_params(start, start + 25.years())).unwrap();
        assert_eq!(5, acc.positions().len());
    }

    #[test]
    fn test_serialize_to_json() {
        let json = serde_json::to_string(&create_loan_given_account()).unwrap();
        let account_type2: AccountType = serde_json::from_str(&json).unwrap();
        assert_eq!(json, serde_json::to_string(&account_type2).unwrap());
    }

    #[test]
    fn test_mandatory_properties() {
        let p = create_loan_given_account();
        let rt = AccountTypeRuntime::new(p.clone()).unwrap();
        let start = d(2013, 3, 8);
        let mut params = loan_params(start, start + 25.years());
        params.properties.clear();
        assert!(matches!(rt.open(params), Err(Error::InvalidParams(_))));
    }

    #[test]
    fn test_forecast() {
        let p = create_loan_given_account();
        let rt = AccountTypeRuntime::new(p.clone()).unwrap();
        let (mut acc, end) = create_loan_account(&rt, d(2013, 3, 8));
        rt.forecast(&mut acc, end.tomorrow().unwrap()).unwrap();

        assert_eq!(5, acc.positions().len());
        assert_almost_eq!(dec!(1333778.93), rt.position(&acc, "principal").unwrap(), 2);
        assert_almost_eq!(
            dec!(709778.93),
            rt.position(&acc, "interest_capitalized").unwrap(),
            2
        );
        assert_almost_eq!(dec!(0.005), rt.position(&acc, "accrued").unwrap(), 2);
    }

    /// Errors in Python 0.2.1 with current scipy (Decimal objective); the expected payment
    /// was re-confirmed with a float shim: 2964.37 after 11 forecasts.
    #[test]
    fn test_installments() {
        let p = create_loan_given_account();
        let rt = AccountTypeRuntime::new(p.clone()).unwrap();
        let (mut acc, _) = create_loan_account(&rt, d(2013, 3, 8));
        let solved = rt.calculate_payment(&mut acc, false).unwrap();
        assert_almost_eq!(dec!(2964.37), solved.payment, 2);
        // Python takes 11 brentq steps. Here every instalment is posted rounded to the cent, as its
        // transaction type says, so the objective is a step function and Brent takes 13.
        assert_eq!(15, solved.forecasts, "13 brentq steps + 2 cent checks");
    }
}

// ---- test_rate_type.py -----------------------------------------------------------
mod test_rate_type {
    use super::*;

    fn payment_rates() -> RateType {
        let vd = d(2019, 1, 1);
        let mut r = RateType::new("payments");
        r.add_tier(vd, dec!(10), dec!(0))
            .add_tier(vd, dec!(100), dec!(5))
            .add_tier(vd, dec!(1000), dec!(4))
            .add_tier(vd, dec!(1000000), dec!(3));
        r
    }

    #[test]
    fn test_get_rate() {
        let vd = d(2019, 1, 1);
        let mut r = RateType::new("payments");
        r.add_tier(vd, dec!(1000), dec!(0))
            .add_tier(vd, dec!(10000), dec!(0.01));
        assert_eq!(r.get_rate(vd, dec!(0.000000001)).unwrap(), Decimal::ZERO);
    }

    #[test]
    fn test_get_fee_success() {
        let (r, vd) = (payment_rates(), d(2019, 1, 1));
        assert_eq!(r.get_fee(vd, dec!(0), dec!(5)).unwrap(), dec!(0));
        assert_eq!(r.get_fee(vd, dec!(5), dec!(15)).unwrap(), dec!(25));
        assert_eq!(r.get_fee(vd, dec!(15), dec!(55)).unwrap(), dec!(200));
        assert_eq!(r.get_fee(vd, dec!(55), dec!(1005)).unwrap(), dec!(3840));
    }

    #[test]
    fn test_get_daily_fee() {
        let mut users = RateType::new("userRates");
        let vd = d(2019, 1, 1);
        users
            .add_tier(vd, dec!(3), dec!(30))
            .add_tier(vd, dec!(10), dec!(25))
            .add_tier(vd, dec!(1000), dec!(10));
        let value_date = d(2020, 4, 20);
        assert_eq!(users.get_daily_fee(dec!(1), value_date).unwrap(), dec!(1));
        assert_eq!(
            users.get_daily_fee(dec!(5), value_date).unwrap(),
            Decimal::from(3 * 30 + 2 * 25) / dec!(30)
        );
        assert_eq!(
            users.get_daily_fee(dec!(12), value_date).unwrap(),
            Decimal::from(3 * 30 + 7 * 25 + 2 * 10) / dec!(30)
        );
    }
}

// ---- test_runtime.py -------------------------------------------------------------
mod test_runtime {
    use super::*;
    use transaction_rules::Date;

    fn scalar_params(start: Date) -> OpenParams {
        OpenParams {
            start_date: Some(start),
            properties: vec![
                ("monthlyFee".into(), dec!(1).into()),
                ("withholdingTax".into(), dec!(0.2).into()),
            ],
            dates: vec![],
            ..Default::default()
        }
    }

    fn evaluate_account(
        rt: &AccountTypeRuntime,
        monthly_fee: Decimal,
        deposit: Decimal,
        withholding: &[(Date, Decimal)],
    ) -> ForecastAccount {
        let start = d(2019, 1, 1);
        let params = OpenParams {
            start_date: Some(start),
            properties: vec![
                (
                    "monthlyFee".into(),
                    PropertyValue::dated([(start, monthly_fee)]),
                ),
                (
                    "withholdingTax".into(),
                    PropertyValue::dated(withholding.iter().copied()),
                ),
            ],
            dates: vec![],
            ..Default::default()
        };
        let mut acc = rt.open(params).unwrap();
        let external = group_by_date(vec![ExternalTransaction {
            transaction_type: "deposit".into(),
            amount: deposit,
            value_date: start,
            detail: None,
        }]);
        rt.forecast_with_external(&mut acc, d(2020, 1, 1), &external)
            .unwrap();
        acc
    }

    #[test]
    fn test_create_account() {
        let p = create_savings_account();
        let rt = AccountTypeRuntime::new(p.clone()).unwrap();
        let acc = rt.open(scalar_params(d(2026, 12, 3))).unwrap();
        assert_eq!(3, acc.positions().len());
        let json = serde_json::to_string(&acc).unwrap();
        let acc2: ForecastAccount = serde_json::from_str(&json).unwrap();
        assert_eq!(acc.start_date(), acc2.start_date());
    }

    #[test]
    fn test_eval() {
        let p = create_savings_account();
        let rt = AccountTypeRuntime::new(p.clone()).unwrap();
        let start = d(2019, 1, 1);
        let acc = rt.open(scalar_params(start)).unwrap();
        assert_eq!(
            Value::Num(Decimal::ZERO),
            rt.evaluate(&acc, "account.current", start).unwrap()
        );
        assert_eq!(
            Value::Date(start),
            rt.evaluate(&acc, "account.start_date", start).unwrap()
        );
        assert_eq!(
            Value::Date(d(2019, 1, 31)),
            rt.evaluate(&acc, "account.start_date + months(1) - days(1)", start)
                .unwrap()
        );
    }

    #[test]
    fn test_valuation() {
        let p = create_savings_account();
        let rt = AccountTypeRuntime::new(p.clone()).unwrap();
        let acc = evaluate_account(&rt, dec!(1), dec!(1000), &[(d(2019, 1, 1), dec!(0.2))]);
        assert_almost_eq!(rt.position(&acc, "current").unwrap(), dec!(1018.25), 4);
        assert_almost_eq!(rt.position(&acc, "withholding").unwrap(), dec!(6.05), 4);
        assert_almost_eq!(acc.transactions()[1].amount, dec!(0.08219), 4);
    }

    #[test]
    fn test_valuation_difference() {
        let p = create_savings_account();
        let rt = AccountTypeRuntime::new(p.clone()).unwrap();
        let original = evaluate_account(&rt, dec!(1), dec!(1000), &[(d(2019, 1, 1), dec!(0.2))])
            .transactions()
            .to_vec();
        let new = evaluate_account(&rt, dec!(0), dec!(1000), &[(d(2019, 1, 1), dec!(0.1))])
            .transactions()
            .to_vec();

        let difference: BTreeMap<_, Vec<TransactionDifference>> =
            valuation_difference(&p, &original, &new).unwrap();
        assert_eq!(335, difference.len());

        let diff = &difference[&d(2019, 1, 31)];
        assert_eq!(3, diff.len());
        let fee = diff.iter().find(|t| t.transaction_type == "fee").unwrap();
        let withholding = diff
            .iter()
            .find(|t| t.transaction_type == "withholdingTax")
            .unwrap();
        assert_eq!(dec!(-1), fee.amount);
        assert_eq!(1, fee.original.len());
        assert_eq!(0, fee.new.len());
        // Python posts withholding tax unrounded and its difference comes to -0.255 (-0.26 to the
        // cent). Here each withholding transaction is rounded to the cent as its type says, so the
        // posted amounts differ by exactly -0.25.
        assert_eq!(dec!(-0.25), withholding.amount);
    }

    #[test]
    fn test_property_valuation() {
        let p = create_savings_account();
        let rt = AccountTypeRuntime::new(p.clone()).unwrap();
        let acc = evaluate_account(
            &rt,
            dec!(1),
            dec!(1000),
            &[(d(2019, 1, 1), dec!(0.2)), (d(2019, 7, 1), dec!(0.1))],
        );
        assert_almost_eq!(rt.position(&acc, "current").unwrap(), dec!(1018.25), 2);
        assert_almost_eq!(rt.position(&acc, "withholding").unwrap(), dec!(4.52), 2);
        assert_almost_eq!(acc.transactions()[1].amount, dec!(0.08219), 4);
    }
}

// ---- test_schedule.py ------------------------------------------------------------
mod test_schedule {
    use super::*;
    use transaction_rules::jiff::ToSpan;

    fn start() -> Date {
        d(2013, 3, 8)
    }
    fn end() -> Date {
        start() + 25.years()
    }

    fn daily(end_type: EndType) -> Schedule {
        let mut s = Schedule::new(start(), end_type, Frequency::Daily, 1);
        s.end_date = Some(end());
        s
    }

    #[test]
    fn test_daily_schedule_no_end_tests() {
        let s = daily(EndType::NoEnd);
        let dates = s.get_all_dates(end(), None).unwrap();
        assert_eq!(start(), dates[0]);
        assert_eq!(end(), *dates.last().unwrap());
        assert_eq!((end() - start()).get_days() as usize + 1, dates.len());
        assert!(s.is_due(start(), None).unwrap());
        assert!(s.is_due(end(), None).unwrap());
        assert!(!s.is_due(start() - 1.day(), None).unwrap());
        assert!(s.is_due(end() + 1.day(), None).unwrap());
    }

    #[test]
    fn test_monthly_schedule() {
        let interest_start = d(2013, 3, 31);
        let mut s = Schedule::new(interest_start, EndType::EndDate, Frequency::Monthly, 1);
        s.end_date = Some(end());
        s.exclude_dates.push(d(2013, 12, 31));
        s.include_dates.push(end());
        let dates = s.get_all_dates(end(), None).unwrap();

        assert_eq!(s.adjustment, BusinessDayCalculation::AnyDay);
        assert_eq!(s.frequency, Frequency::Monthly);
        assert_eq!(s.end_type, EndType::EndDate);
        assert_eq!(s.interval, 1);
        assert_eq!(s.start_date, interest_start);
        assert_eq!(s.end_date, Some(end()));

        assert_eq!(interest_start, dates[0]);
        assert_eq!(d(2013, 4, 30), dates[1]);
        assert_eq!(d(2013, 5, 31), dates[2]);
        assert_eq!(d(2014, 2, 28), dates[10]);
        assert_eq!(end(), *dates.last().unwrap());
        assert!(!s.is_due(d(2013, 12, 31), None).unwrap());
    }

    #[test]
    fn test_daily_schedule_with_end_date() {
        let s = daily(EndType::EndDate);
        let dates = s.get_all_dates(end(), None).unwrap();
        assert_eq!(start(), dates[0]);
        assert_eq!(end(), *dates.last().unwrap());
        assert_eq!((end() - start()).get_days() as usize + 1, dates.len());
        assert!(s.is_due(start(), None).unwrap());
        assert!(s.is_due(end(), None).unwrap());
        assert!(!s.is_due(start() - 1.day(), None).unwrap());
        assert!(!s.is_due(end() + 1.day(), None).unwrap());
    }

    #[test]
    fn test_monthly_repeats_schedule() {
        let mut s = Schedule::new(d(2019, 12, 1), EndType::EndRepeats, Frequency::Monthly, 1);
        s.number_of_repeats = 3;
        let dates = s.get_all_dates(end(), None).unwrap();
        assert_eq!(3, dates.len());
        assert_eq!(d(2020, 2, 1), dates[2]);
    }
}
