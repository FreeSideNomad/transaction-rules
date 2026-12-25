//! Instalment payment solver: Brent's root finder, whole-cent search and last-payment adjustment.
use crate::account::{ForecastAccount, Instalment};
use crate::error::Error;
use crate::expressions::Expressions;
use crate::forecast::{forecast, forecast_through_eod};
use crate::model::{AccountType, Timing};
use crate::plan::SolveTarget;
use jiff::civil::Date;
use rust_decimal::prelude::*;
use std::str::FromStr;

/// Payments are searched for between minus this and this.
const SEARCH_LIMIT: i32 = 100_000_000;

fn unsolvable<T>(msg: impl Into<String>) -> Result<T, Error> {
    Err(Error::UnsolvablePayment(msg.into()))
}

/// The result of [`AccountTypeRuntime::calculate_payment`](crate::AccountTypeRuntime::calculate_payment).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Solved {
    /// The regular payment: the smallest whole cent that repays the solved balance in full.
    pub payment: Decimal,
    /// The final instalment on or before the solve date (including user-fixed slots), or the
    /// solved `payment` if the last slot is calculated without adjustment.
    pub last_payment: Decimal,
    /// The solved balance (a position or a named formula) on the solve date with these payments: zero when adjusted, else `<= 0`.
    pub balance: Decimal,
    /// Brent's root rounded to the cent, before the cent search; the payment itself where the
    /// balance is zero for every larger one, which bisection solves. The search works in binary
    /// floating point, to within a cent, so this is no way to round the exact payment: 470.835 can
    /// give 470.83.
    ///
    /// The exact payment is not returned. Where payments and interest keep full precision, so that
    /// the balance falls evenly as the payment grows, two forecasts to the solve date give it: with
    /// the instalments set to zero ([`apply_calculated_instalment`]) and a balance of `a`, then set
    /// to `x` and a balance of `b`, it is `a * x / (a - b)`.
    ///
    /// [`apply_calculated_instalment`]: crate::AccountTypeRuntime::apply_calculated_instalment
    pub rounded: Decimal,
    /// Forecasts run: the steps of Brent's method or bisection, the cent search and the adjustment check.
    pub forecasts: usize,
}

/// Solve the instalment, then a whole-cent search: Brent's method finds the instalment that
/// brings the configured balance ([`SolveTarget`]) to zero on the configured date; the payment is then the smallest
/// cent that repays in full (balance `<= 0`). With `adjust_last_payment` the final instalment is
/// reduced by the overpayment so the balance ends at exactly zero.
///
/// Only the instalment slots on or after `from` are solved; earlier slots keep
/// their amounts (R7.2). The target date is the maturity: the latest value of the solve date
/// (R7.1). The solve runs on a clone: on failure `acc` is unchanged.
pub fn calculate_payment_from(
    p: &AccountType,
    b: &Expressions,
    acc: &mut ForecastAccount,
    from: Date,
    adjust_last_payment: bool,
) -> Result<Solved, Error> {
    // On a projection of a live account, the business date and earlier are history.
    let from = match acc.forecast_from() {
        Some(open) if from <= open => open
            .tomorrow()
            .map_err(|_| Error::Arithmetic("date out of range".into()))?,
        _ => from,
    };
    let mut work = acc.clone();
    let solved = solve_from(p, b, &mut work, from, adjust_last_payment)?;
    *acc = work;
    Ok(solved)
}

fn solve_from(
    p: &AccountType,
    b: &Expressions,
    acc: &mut ForecastAccount,
    from: Date,
    adjust_last_payment: bool,
) -> Result<Solved, Error> {
    let (timing, _, target, date_idx) = acc
        .core
        .plan
        .instalment
        .ok_or_else(|| Error::UnsolvablePayment("account type has no instalment".into()))?;
    let window = acc
        .solve_window
        .ok_or_else(|| Error::UnsolvablePayment("account type has no instalment".into()))?;
    let maturity = window.maturity;
    let to = window.cutoff;
    let from_off = acc.core.checked_offset(from).unwrap_or(0);
    let to_off = acc.core.checked_offset(to);
    if let Some(off) = acc.adjusted_last {
        if off >= from_off && to_off.is_some_and(|t| off <= t) {
            acc.adjusted_last = None;
        }
    }
    let (first_slot, last_slot, has_unfixed) = slots_in(acc, from_off, to_off);
    let Some(payment) = first_slot else {
        return if to == maturity {
            unsolvable(format!(
                "no instalment to solve on or after {from} and on or before the maturity {maturity} ({})",
                p.dates[date_idx]
            ))
        } else {
            unsolvable(format!(
                "no instalment to solve on or after {from} and on or before the cutoff {to} (maturity {maturity}, {})",
                p.dates[date_idx]
            ))
        };
    };
    let to_off = to_off.expect("cutoff >= start_date");
    let mut forecasts = 0;
    let mut run = |acc: &mut ForecastAccount| -> Result<Decimal, Error> {
        forecasts += 1;
        closing_balance(p, b, acc, to, timing, target)
    };
    if !has_unfixed {
        let balance = run(acc)?;
        if balance.abs() < Decimal::new(1, 2) {
            let last_payment = last_slot.unwrap_or(payment);
            acc.reset(p, b)?;
            return Ok(Solved {
                payment,
                last_payment,
                balance,
                rounded: payment,
                forecasts,
            });
        }
        return unsolvable(format!(
            "all instalments on or after {from} are fixed and leave a balance of {balance} on {to}"
        ));
    }

    let mut rounded = brent_root(acc, from_off, to_off, &mut run)?;
    if rounded.abs() == Decimal::from(SEARCH_LIMIT) {
        // zero at an end of the range, so perhaps zero for every payment that repays
        rounded = first_repaying_cent(&mut |payment| {
            acc.apply_calculated_instalment_range(from_off, to_off, payment, false);
            run(acc)
        })?;
    }
    let (payment, mut balance) = smallest_repaying_cent(rounded, &mut |payment| {
        acc.apply_calculated_instalment_range(from_off, to_off, payment, false);
        run(acc)
    })?;
    if adjust_last_payment && balance.is_zero() && matches!(target, SolveTarget::Formula(_)) {
        let more = payment + Decimal::new(1, 2);
        acc.apply_calculated_instalment_range(from_off, to_off, more, false);
        if run(acc)?.is_zero() {
            return unsolvable(
                "the last payment cannot be adjusted: the formula solved for stays at zero when \
                 more is paid, so it does not show an overpayment",
            );
        }
    }
    acc.apply_calculated_instalment_range(from_off, to_off, payment, false);

    let mut last_payment = payment;
    if adjust_last_payment && !balance.is_zero() {
        (last_payment, balance) = adjust_last(acc, from_off..=to_off, payment, balance, &mut run)?;
        if !balance.is_zero() {
            return unsolvable(format!(
                "last-payment adjustment did not reach zero on {to}: balance {balance}"
            ));
        }
    }
    let last_payment = (from_off..=to_off)
        .rev()
        .find_map(|o| acc.instalments.get(o).copied().flatten().map(|i| i.amount))
        .unwrap_or(last_payment);
    acc.reset(p, b)?;
    Ok(Solved {
        payment,
        last_payment,
        balance,
        rounded,
        forecasts,
    })
}

/// The first whole cent for which `balance` is zero or less, by bisection.
fn first_repaying_cent(
    balance: &mut dyn FnMut(Decimal) -> Result<Decimal, Error>,
) -> Result<Decimal, Error> {
    let cents = |n: i64| Decimal::new(n, 2);
    let mut above = i64::from(SEARCH_LIMIT) * 100;
    let mut below = -above;
    if balance(cents(below))? <= Decimal::ZERO {
        return unsolvable(format!(
            "the balance is zero or less even with a payment of {}",
            cents(below)
        ));
    }
    while above - below > 1 {
        let middle = below + (above - below) / 2;
        if balance(cents(middle))? <= Decimal::ZERO {
            above = middle;
        } else {
            below = middle;
        }
    }
    Ok(cents(above))
}

/// Brent's root for the instalment amount in `from_off..=to_off`, rounded to the cent.
fn brent_root(
    acc: &mut ForecastAccount,
    from_off: usize,
    to_off: usize,
    run: &mut dyn FnMut(&mut ForecastAccount) -> Result<Decimal, Error>,
) -> Result<Decimal, Error> {
    let mut failure = None;
    let root = brentq(
        &mut |x: f64| {
            // pydantic v1 converts the float via str(), so do the same
            acc.apply_calculated_instalment_range(
                from_off,
                to_off,
                Decimal::from_str(&format!("{x}")).unwrap_or_default(),
                false,
            );
            match run(acc) {
                Ok(v) => v.to_f64().unwrap_or(f64::NAN),
                Err(e) => {
                    failure.get_or_insert(e);
                    f64::NAN
                }
            }
        },
        -f64::from(SEARCH_LIMIT),
        f64::from(SEARCH_LIMIT),
        0.01,
    );
    if let Some(e) = failure {
        return Err(e);
    }
    let root = root?;

    let rounded = Decimal::from_str(&format!("{root:.2}"))
        .map_err(|e| Error::UnsolvablePayment(e.to_string()))?;
    Ok(rounded)
}

/// The first and last instalment amounts in `from_off..=to_off`, and whether any of those
/// instalments is not fixed.
fn slots_in(
    acc: &ForecastAccount,
    from_off: usize,
    to_off: Option<usize>,
) -> (Option<Decimal>, Option<Decimal>, bool) {
    let mut first_slot = None;
    let mut last_slot = None;
    let mut has_unfixed = false;
    if let Some(to_off) = to_off {
        for o in from_off..=to_off {
            if let Some(Some(inst)) = acc.instalments.get(o) {
                first_slot.get_or_insert(inst.amount);
                last_slot = Some(inst.amount);
                if !inst.is_fixed {
                    has_unfixed = true;
                }
            }
        }
    }
    (first_slot, last_slot, has_unfixed)
}

/// Take an overpayment `balance` (negative) off the last unfixed instalment in `range`, and
/// return that instalment's amount and the balance it leaves.
///
/// Interest on the overpayment between that instalment and the solve date can leave a cent, so
/// this repeats, up to five times, until the balance is zero. The amount is always whole cents.
fn adjust_last(
    acc: &mut ForecastAccount,
    range: std::ops::RangeInclusive<usize>,
    payment: Decimal,
    mut balance: Decimal,
    run: &mut dyn FnMut(&mut ForecastAccount) -> Result<Decimal, Error>,
) -> Result<(Decimal, Decimal), Error> {
    let off = range
        .rev()
        .find(|&o| matches!(acc.instalments.get(o).copied().flatten(), Some(i) if !i.is_fixed))
        .ok_or_else(|| {
            Error::UnsolvablePayment("no instalment on or before the solve date to adjust".into())
        })?;
    acc.adjusted_last = Some(off);
    let mut last_payment = payment;
    for _ in 0..5 {
        last_payment = last_payment
            .checked_add(balance) // balance < 0: overpaid
            .ok_or_else(|| Error::Arithmetic("payment arithmetic overflow".into()))?
            .round_dp(2);
        acc.instalments[off] = Some(Instalment {
            amount: last_payment,
            is_fixed: false,
        });
        balance = run(acc)?;
        if balance.is_zero() {
            break;
        }
    }
    Ok((last_payment, balance))
}

/// Forecast to `to` (including end-of-day on `to` when instalments post at end-of-day) and return `target`'s balance.
pub fn closing_balance(
    p: &AccountType,
    b: &Expressions,
    acc: &mut ForecastAccount,
    to: Date,
    timing: Timing,
    target: SolveTarget,
) -> Result<Decimal, Error> {
    if timing == Timing::EndOfDay {
        forecast_through_eod(p, b, acc, to)?;
    } else {
        forecast(p, b, acc, to)?;
    }
    match target {
        SolveTarget::Position(i) => Ok(acc.core.positions[i]),
        SolveTarget::Formula(i) => {
            acc.core.set_frame(to, None);
            b.named()
                .eval(i, &acc.core)
                .and_then(|v| Ok(v.as_num()?))
                .map_err(|x| {
                    Error::Formula(safe_expr::Error::new(format!(
                        "error solving the instalment for {to}: {x}"
                    )))
                })
        }
    }
}

/// The smallest whole-cent payment, searching from `start`, for which `balance(payment) <= 0`,
/// and that balance. `balance` must not increase as the payment grows.
///
/// Brent's root rounded to the cent lands on the answer or next to it: usually one cent below,
/// rarely one above (its tolerance is a cent). The search steps up or down from there.
fn smallest_repaying_cent(
    start: Decimal,
    balance: &mut dyn FnMut(Decimal) -> Result<Decimal, Error>,
) -> Result<(Decimal, Decimal), Error> {
    const MAX_STEPS: usize = 10_000;
    let cent = Decimal::new(1, 2);
    let mut payment = start;
    let mut at = balance(payment)?;
    if at > Decimal::ZERO {
        // does not repay: step up to the first payment that does
        for _ in 0..MAX_STEPS {
            payment = payment
                .checked_add(cent)
                .ok_or_else(|| Error::Arithmetic("payment arithmetic overflow".into()))?;
            at = balance(payment)?;
            if at <= Decimal::ZERO {
                return Ok((payment, at));
            }
        }
    } else {
        // repays: step down while a cent less still repays
        for _ in 0..MAX_STEPS {
            let candidate = payment
                .checked_sub(cent)
                .ok_or_else(|| Error::Arithmetic("payment arithmetic overflow".into()))?;
            let less = balance(candidate)?;
            if less > Decimal::ZERO {
                return Ok((payment, at));
            }
            payment = candidate;
            at = less;
        }
    }
    unsolvable(format!(
        "the cent search found no answer within {MAX_STEPS} cents of {start}"
    ))
}

/// Port of scipy's `brentq` (scipy/optimize/Zeros/brentq.c), rtol = 4*eps, maxiter = 100.
#[expect(
    clippy::float_cmp,
    reason = "exact zero and same-point tests are part of Brent's method, not approximate equality"
)]
pub fn brentq(f: &mut dyn FnMut(f64) -> f64, xa: f64, xb: f64, xtol: f64) -> Result<f64, Error> {
    let rtol = 4.0 * f64::EPSILON;
    let (mut xpre, mut xcur) = (xa, xb);
    let (mut xblk, mut fblk, mut spre, mut scur) = (0.0, 0.0, 0.0, 0.0);
    let mut fpre = f(xpre);
    let mut fcur = f(xcur);
    if fpre.is_nan() || fcur.is_nan() {
        return unsolvable("objective returned NaN");
    }
    if fpre == 0.0 {
        return Ok(xpre);
    }
    if fcur == 0.0 {
        return Ok(xcur);
    }
    if fpre.is_sign_negative() == fcur.is_sign_negative() {
        return unsolvable("the balance has the same sign at both ends of the search range");
    }
    for _ in 0..100 {
        if fpre != 0.0 && fcur != 0.0 && fpre.is_sign_negative() != fcur.is_sign_negative() {
            xblk = xpre;
            fblk = fpre;
            spre = xcur - xpre;
            scur = spre;
        }
        if fblk.abs() < fcur.abs() {
            xpre = xcur;
            xcur = xblk;
            xblk = xpre;
            fpre = fcur;
            fcur = fblk;
            fblk = fpre;
        }
        let delta = f64::midpoint(xtol, rtol * xcur.abs());
        let sbis = (xblk - xcur) / 2.0;
        if fcur == 0.0 || sbis.abs() < delta {
            return Ok(xcur);
        }
        if spre.abs() > delta && fcur.abs() < fpre.abs() {
            let stry = if xpre == xblk {
                -fcur * (xcur - xpre) / (fcur - fpre)
            } else {
                let dpre = (fpre - fcur) / (xpre - xcur);
                let dblk = (fblk - fcur) / (xblk - xcur);
                -fcur * fpre.mul_add(-dpre, fblk * dblk) / (dblk * dpre * (fblk - fpre))
            };
            if 2.0 * stry.abs() < spre.abs().min(3.0f64.mul_add(sbis.abs(), -delta)) {
                spre = scur;
                scur = stry;
            } else {
                spre = sbis;
                scur = sbis;
            }
        } else {
            spre = sbis;
            scur = sbis;
        }
        xpre = xcur;
        fpre = fcur;
        xcur += if scur.abs() > delta {
            scur
        } else if sbis > 0.0 {
            delta
        } else {
            -delta
        };
        fcur = f(xcur);
        if fcur.is_nan() {
            return unsolvable("objective returned NaN");
        }
    }
    unsolvable("brentq did not converge")
}

#[cfg(test)]
mod solver_tests {
    use super::*;
    use rust_decimal_macros::dec;

    /// Root and number of evaluations. The port follows scipy's algorithm step for step (on the
    /// mortgage it takes scipy's 13 steps); these pin its results on standard functions.
    fn solve(f: impl Fn(f64) -> f64, a: f64, b: f64, xtol: f64) -> (Result<f64, Error>, usize) {
        let mut n = 0;
        let r = brentq(
            &mut |x| {
                n += 1;
                f(x)
            },
            a,
            b,
            xtol,
        );
        (r, n)
    }

    fn root(f: impl Fn(f64) -> f64, a: f64, b: f64, xtol: f64) -> (f64, usize) {
        let (r, n) = solve(f, a, b, xtol);
        (r.unwrap(), n)
    }

    #[test]
    fn brent_finds_roots_in_few_steps() {
        assert_eq!(
            root(|x| x * x * x - 2.0 * x - 5.0, 2.0, 3.0, 1e-12),
            (2.094_551_481_542_327, 8)
        );
        assert_eq!(
            root(|x| x.cos() - x, 0.0, 1.0, 1e-12),
            (0.739_085_133_215_155_9, 8)
        );
        assert_eq!(
            root(|x| x.exp() - 10.0, 0.0, 5.0, 0.01),
            (2.301_215_091_833_089, 8)
        );
        assert_eq!(root(|x| 1000.0 - 2.0 * x, -1e8, 1e8, 0.01), (500.0, 3));
    }

    #[test]
    fn brent_takes_scipys_path_on_harder_functions() {
        assert_eq!(root(|x| (x - 0.3).atan(), -1e3, 1e3, 1e-10), (0.3, 11));
        assert_eq!(
            root(|x| x.powi(9) - 0.5, 0.0, 2.0, 1e-12),
            (0.925_874_712_287_290_3, 14)
        );
        assert_eq!(
            root(|x| x.ln() - 1.0, 0.1, 100.0, 1e-12),
            (std::f64::consts::E, 13)
        );
        assert_eq!(
            root(|x| x + (10.0 * x).sin(), -1.0, 2.0, 1e-12),
            (0.567_920_779_631_385_9, 14)
        );
        let g = 1.003f64.powi(300);
        assert_eq!(
            root(|x| 624_000.0 * g - x * (g - 1.0) / 0.003, -1e8, 1e8, 0.01),
            (3_157.456_925_630_569_5, 4)
        );
        // a triple root at 1/3 is too flat to resolve to 1e-12 in 100 iterations
        let third = 1.0 / 3.0;
        let (r, n) = solve(|x| (x - third).powi(3), 0.0, 1.0, 1e-12);
        let err = r.unwrap_err();
        assert!(matches!(err, Error::UnsolvablePayment(_)));
        assert_eq!(
            (err.message().as_ref(), n),
            ("brentq did not converge", 102)
        );
    }

    #[test]
    fn brent_handles_step_functions_like_rounded_payments() {
        let steps = |x: f64| 500.0 - (x * 100.0).round() / 100.0 * 3.0;
        assert_eq!(root(steps, -1e8, 1e8, 0.01), (166.666_666_671_633_72, 4));
        let jump = |x: f64| if x < 0.3 { -1.0 } else { 1.0 };
        assert_eq!(root(jump, 0.0, 1.0, 1e-9), (0.299_999_999_813_735_5, 32));
    }

    #[test]
    fn brent_returns_an_endpoint_that_is_a_root() {
        assert_eq!(root(|x| x - 1.0, 1.0, 5.0, 0.01), (1.0, 2));
        assert_eq!(root(|x| x - 5.0, 1.0, 5.0, 0.01), (5.0, 2));
    }

    #[test]
    fn brent_reports_bad_objectives() {
        let msg = |r: (Result<f64, Error>, usize)| {
            let err = r.0.unwrap_err();
            assert!(matches!(err, Error::UnsolvablePayment(_)));
            err.message().to_string()
        };
        assert_eq!(
            msg(solve(
                |x| if x < 0.0 { f64::NAN } else { x },
                -1.0,
                1.0,
                0.01
            )),
            "objective returned NaN"
        );
        assert_eq!(
            msg(solve(
                |x| if x > 0.0 { f64::NAN } else { x },
                -1.0,
                1.0,
                0.01
            )),
            "objective returned NaN"
        );
        assert_eq!(
            msg(solve(
                |x| if x.abs() < 0.9 { f64::NAN } else { x },
                -1.0,
                1.0,
                0.01
            )),
            "objective returned NaN"
        );
        assert_eq!(
            msg(solve(|x| x * x + 1.0, -1.0, 1.0, 0.01)),
            "the balance has the same sign at both ends of the search range"
        );
        let jump = |x: f64| if x < 0.3 { -1.0 } else { 1.0 };
        assert_eq!(
            msg(solve(jump, -1e300, 1e300, 0.0)),
            "brentq did not converge"
        );
    }

    /// Balance after paying `p`: `owed - p`, counting evaluations.
    fn cents(owed: Decimal, start: Decimal) -> (Decimal, Decimal, usize) {
        let mut n = 0;
        let (p, b) = smallest_repaying_cent(start, &mut |p| {
            n += 1;
            Ok(owed - p)
        })
        .unwrap();
        (p, b, n)
    }

    #[test]
    fn the_cent_search_steps_up_from_a_payment_that_does_not_repay() {
        assert_eq!(
            cents(dec!(100.005), dec!(99.98)),
            (dec!(100.01), dec!(-0.005), 4)
        );
        assert_eq!(
            cents(dec!(100.005), dec!(100.00)),
            (dec!(100.01), dec!(-0.005), 2)
        );
    }

    #[test]
    fn the_cent_search_steps_down_while_a_cent_less_still_repays() {
        assert_eq!(
            cents(dec!(100.005), dec!(100.03)),
            (dec!(100.01), dec!(-0.005), 4)
        );
        assert_eq!(
            cents(dec!(100.005), dec!(100.01)),
            (dec!(100.01), dec!(-0.005), 2)
        );
        // a balance of exactly zero repays
        assert_eq!(cents(dec!(100), dec!(100.02)), (dec!(100.00), dec!(0), 4));
        assert_eq!(cents(dec!(100), dec!(99.99)), (dec!(100.00), dec!(0), 2));
        assert_eq!(cents(dec!(100), dec!(100.00)), (dec!(100.00), dec!(0), 2));
    }

    #[test]
    fn the_cent_search_gives_up_and_passes_errors_on() {
        let never = smallest_repaying_cent(dec!(5), &mut |_| Ok(dec!(1))).unwrap_err();
        assert!(matches!(never, Error::UnsolvablePayment(_)));
        assert_eq!(
            never.message(),
            "the cent search found no answer within 10000 cents of 5"
        );
        let always = smallest_repaying_cent(dec!(5), &mut |_| Ok(dec!(-1))).unwrap_err();
        assert!(matches!(always, Error::UnsolvablePayment(_)));
        assert_eq!(
            always.message(),
            "the cent search found no answer within 10000 cents of 5"
        );
        let failing = smallest_repaying_cent(dec!(5), &mut |_| {
            Err(Error::Formula(safe_expr::Error::new("forecast failed")))
        });
        assert!(matches!(failing, Err(Error::Formula(_))));
        assert_eq!(failing.unwrap_err().message(), "forecast failed");
    }
}
