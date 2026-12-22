//! `year_fraction` and `instalment_fraction` as formulas.
use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use transaction_rules::*;

fn d(y: i16, m: i8, day: i8) -> Date {
    Date::new(y, m, day).unwrap()
}

/// Evaluates `src` on an account opened on 31 January 2024, with value date 29 February.
fn eval(src: &str) -> Result<Value, Error> {
    let rt = AccountTypeRuntime::new(AccountType::new("empty")).unwrap();
    let acc = rt.open(OpenParams::new(d(2024, 1, 31))).unwrap();
    rt.evaluate(&acc, src, d(2024, 2, 29))
}

fn num(src: &str) -> Decimal {
    eval(src).unwrap().as_num().unwrap()
}

#[test]
fn year_fraction_takes_every_convention_by_its_code() {
    // 31 January to 29 February 2024 is 29 nights in a leap year; 30E/360 runs from the 30th to
    // the 29th, and the calendar-month rule gives the last night of January none: 28.
    for (code, days, year) in [
        ("ACT/360", 29, 360),
        ("ACT/365F", 29, 365),
        ("ACT/ACT ISDA", 29, 366),
        ("ACT/ACT DAY-END", 29, 366),
        ("30E/360", 29, 360),
        ("30/360 CALENDAR-MONTH", 28, 360),
    ] {
        let part = format!("year_fraction('{code}', account.start_date, value_date)");
        assert_eq!(num(&format!("round({part} * {year}, 20)")), days.into());
        let back = format!("year_fraction('{code}', value_date, account.start_date)");
        assert_eq!(num(&format!("{part} + {back}")), dec!(0));
    }
    assert_eq!(DayCount::ALL.len(), 6);
}

#[test]
fn instalment_fraction_spreads_thirty_days_over_each_instalment_month() {
    // the month to 29 February has 29 nights, so 10 of them are 10 * 30 / 29 days
    let part = "instalment_fraction(account.start_date, date(2024, 2, 10), account.start_date, 1)";
    assert_eq!(
        num(&format!("round({part} * 360, 10)")),
        dec!(10.3448275862)
    );
    // a quarter, and 1/12 cut at 28 digits
    let quarter =
        "instalment_fraction(account.start_date, date(2024, 4, 30), account.start_date, 3)";
    assert_eq!(num(quarter), dec!(0.25));
    let month = "instalment_fraction(account.start_date, value_date, account.start_date, 1)";
    assert_eq!(num(month), dec!(0.0833333333333333333333333333));
    assert_eq!(num(&format!("round({month} * 1200, 2)")), dec!(100));
}

#[test]
fn bad_arguments_are_errors_when_the_formula_runs() {
    let message = |src: &str| match eval(src) {
        Err(Error::Formula(e)) => e.message().to_string(),
        other => panic!("{src}: {other:?}"),
    };
    let m = message("year_fraction('30/360', value_date, value_date)");
    assert!(
        m.contains("unknown day count '30/360'") && m.contains("'30E/360'"),
        "{m}"
    );
    assert_eq!(
        message("year_fraction(value_date, value_date, 1)"),
        "year_fraction(convention, from, to) takes a string, a date and a date, \
         got date, date, number"
    );
    assert_eq!(
        message("instalment_fraction(value_date, value_date, 1, value_date)"),
        "instalment_fraction(from, to, start_date, months) takes a date, a date, a date and a \
         number, got date, date, number, date"
    );
    for months in ["0", "-1", "1.5", "32768"] {
        assert_eq!(
            message(&format!(
                "instalment_fraction(value_date, value_date, value_date, {months})"
            )),
            format!(
                "instalment_fraction: months must be a whole number from 1 to 32767, got {months}"
            )
        );
    }
    assert_eq!(
        num("instalment_fraction(value_date, value_date, value_date, 32767)"),
        dec!(0)
    );
}

fn accrual(amount: &str) -> AccountType {
    let mut p = AccountType::new("accrual");
    p.add_position_type("interest");
    p.add_transaction_type("accrue", false).credit("interest");
    p.add_schedule_type(ScheduleType::new(
        "daily",
        Frequency::Daily,
        EndType::NoEnd,
        "1",
        "account.start_date",
    ));
    p.add_scheduled_transaction("accrue", "daily", Timing::EndOfDay, "accrue", amount);
    p
}

#[test]
fn misuse_of_a_fraction_is_refused_when_the_runtime_is_built() {
    for bad in [
        "value_date + year_fraction('ACT/360', value_date, value_date)",
        "value_date + instalment_fraction(value_date, value_date, value_date, 1)",
        "year_fraction('ACT/360', value_date)",
        "instalment_fraction(value_date, value_date, value_date)",
        "year_fraction('ACT/360', value_date, value_date) > 0",
    ] {
        let e = AccountTypeRuntime::new(accrual(bad)).unwrap_err();
        assert!(matches!(e, Error::Formula(_)), "{bad}: {e}");
    }
}

/// As with every built-in function, an application's own function of the same name is the one used.
#[test]
fn an_application_function_of_the_same_name_replaces_the_built_in_one() {
    let product = accrual("year_fraction(1200)");
    AccountTypeRuntime::new(product.clone()).unwrap_err();
    let rt = AccountTypeRuntime::builder(product)
        .function("year_fraction", Arity::Exact(1), |a| {
            Ok(Value::Num(a[0].as_num()? / dec!(12)))
        })
        .build()
        .unwrap();
    let start = d(2027, 1, 1);
    let mut acc = rt.open(OpenParams::new(start)).unwrap();
    rt.forecast(&mut acc, d(2027, 1, 2)).unwrap();
    assert_eq!(acc.positions(), [dec!(100)]);
}
