//! `calculate_payment` on seeded, varied mortgages (amount, rate, term, start date): the payment
//! is always the smallest cent that repays in full, and the adjusted last instalment brings the
//! principal to exactly zero. STUDY_CASES and STUDY_SEED vary the run.
mod common;

use common::study::{Lcg, case, check};

fn env(name: &str, default: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(default)
}

#[test]
fn the_payment_is_the_smallest_cent_that_repays_and_the_last_instalment_absorbs_the_rest() {
    let mut r = Lcg(env("STUDY_SEED", 42));
    let mut moved = 0;
    for i in 0..env("STUDY_CASES", 30) {
        let c = case(&mut r);
        let checked = check(&c);
        assert!(
            checked.ok(),
            "case {i}: advance {} rate {} years {} start {}: payment {} repays to {}, one cent less to {}, adjusted account ends at {}",
            c.advance,
            c.rate,
            c.years,
            c.start,
            checked.solved.payment,
            checked.full,
            checked.less,
            checked.end
        );
        if checked.solved.payment != checked.solved.rounded {
            moved += 1;
        }
    }
    assert!(
        moved > 0,
        "some cases must need the cent search to move Brent's rounded root"
    );
}
