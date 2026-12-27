//! What an account remembers of the postings it issued, to recognise a wrong history.
use crate::error::Error;
use crate::model::{AccountType, PostingHistory, Transaction};
use crate::state::Fnv;
use jiff::civil::Date;
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use std::collections::BTreeMap;

/// The number of postings a live account issued for one value date, and digests of them that do not
/// depend on their order. A re-run compares them with the history it is given.
///
/// In JSON it is a list of the four values, to keep saved states small.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "(Date, u64, u64, u64)", into = "(Date, u64, u64, u64)")]
#[non_exhaustive]
pub struct IssuedPostings {
    /// Their value date.
    pub value_date: Date,
    /// How many there are.
    pub count: u64,
    /// Every field of them except `positions_after`, and their details.
    pub postings: u64,
    /// The positions their transaction types changed, and how.
    pub rules: u64,
}

impl From<(Date, u64, u64, u64)> for IssuedPostings {
    fn from((value_date, count, postings, rules): (Date, u64, u64, u64)) -> Self {
        Self {
            value_date,
            count,
            postings,
            rules,
        }
    }
}

impl From<IssuedPostings> for (Date, u64, u64, u64) {
    fn from(i: IssuedPostings) -> Self {
        (i.value_date, i.count, i.postings, i.rules)
    }
}

impl IssuedPostings {
    const fn none(value_date: Date) -> Self {
        Self {
            value_date,
            count: 0,
            postings: 0,
            rules: 0,
        }
    }

    fn add(&mut self, t: &Transaction, detail: Option<&Json>, rules: u64) {
        let posting = posting_hash(t, detail);
        self.count += 1;
        self.postings = self.postings.wrapping_add(posting);
        self.rules = self.rules.wrapping_add(mix(posting, rules));
    }
}

/// One step of a 64-bit hash that is the same in every build, as saved states need.
const fn mix(hash: u64, word: u64) -> u64 {
    let h = (hash ^ word).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    h ^ (h >> 32)
}

/// The same for equal values: in any order of the keys, and whatever features of `serde_json` other
/// crates of the build turn on.
fn hash_json(h: &mut Fnv, value: &Json) {
    match value {
        Json::Null => h.byte(0),
        Json::Bool(b) => h.byte(1 + u8::from(*b)),
        Json::Number(n) => {
            if let Some(whole) = n.as_u64() {
                h.byte(3);
                h.u64(whole);
            } else if let Some(negative) = n.as_i64() {
                h.byte(4);
                h.u64(negative.unsigned_abs());
            } else {
                h.byte(5);
                h.u64(n.as_f64().unwrap_or_default().to_bits());
            }
        }
        Json::String(s) => {
            h.byte(6);
            h.str(s);
        }
        Json::Array(items) => {
            h.byte(7);
            h.len(items.len());
            for item in items {
                hash_json(h, item);
            }
        }
        Json::Object(fields) => {
            let mut fields: Vec<_> = fields.iter().collect();
            fields.sort_unstable_by_key(|(name, _)| *name);
            h.byte(8);
            h.len(fields.len());
            for (name, field) in fields {
                h.str(name);
                hash_json(h, field);
            }
        }
    }
}

fn posting_hash(t: &Transaction, detail: Option<&Json>) -> u64 {
    let day = |d: Date| {
        let n = i64::from(d.year()) * 512 + i64::from(d.month()) * 32 + i64::from(d.day());
        u64::from_le_bytes(n.to_le_bytes())
    };
    let link = |sequence: Option<u64>| sequence.map_or(0, |s| s.wrapping_add(1));
    let amount = t.amount.normalize(); // 1.0 is 1.00
    let mantissa = amount.mantissa().to_le_bytes();
    let half = |n: usize| u64::from_le_bytes(std::array::from_fn(|i| mantissa[n + i]));
    let kind = u64::from(t.transaction_type)
        + (u64::from(t.system_generated) << 16)
        + (u64::from(t.adjustment) << 17)
        + (u64::from(amount.scale()) << 32);
    let hash = [
        t.sequence,
        kind,
        half(0),
        half(8),
        day(t.value_date),
        day(t.action_date),
        link(t.parent),
        link(t.reverses),
        0, // the last word needs one more step to reach every bit
    ]
    .into_iter()
    .fold(0, mix);
    detail.map_or(hash, |detail| {
        let mut h = Fnv::new();
        hash_json(&mut h, detail);
        mix(hash, h.0)
    })
}

/// A digest of all that is remembered: two accounts with the same terms and the same digest have heard
/// the same.
pub fn digest(issued: &[IssuedPostings]) -> u64 {
    let days = issued.iter().flat_map(|day| [day.count, day.postings]);
    days.fold(0, mix)
}

/// A hash per transaction type of its position rules.
pub fn rule_hashes(p: &AccountType) -> Vec<u64> {
    let hash = |ty: &crate::model::TransactionType| {
        let mut h = Fnv::new();
        for (op, position) in &ty.rules {
            h.byte(*op as u8);
            h.str(position);
        }
        h.0
    };
    p.transaction_types.iter().map(hash).collect()
}

/// Add `t`, just issued, to the record.
pub fn record(
    issued: &mut Vec<IssuedPostings>,
    t: &Transaction,
    detail: Option<&Json>,
    rule_hashes: &[u64],
) {
    let at = issued
        .binary_search_by_key(&t.value_date, |day| day.value_date)
        .unwrap_or_else(|at| {
            issued.insert(at, IssuedPostings::none(t.value_date));
            at
        });
    issued[at].add(t, detail, rule_hashes[usize::from(t.transaction_type)]);
}

/// Check that `history` is exactly what was issued for the value dates from `from` to `to`, and
/// that its transaction types still change the positions as they did then.
pub fn check(
    p: &AccountType,
    rule_hashes: &[u64],
    issued: &[IssuedPostings],
    history: PostingHistory,
    from: Date,
    to: Date,
) -> Result<(), Error> {
    let invalid = |message: String| Err(Error::InvalidParams(message));
    // by value date: what was issued, and what was passed
    let mut days: BTreeMap<Date, [IssuedPostings; 2]> = BTreeMap::new();
    for day in issued.iter().filter(|day| day.value_date >= from) {
        let none = IssuedPostings::none(day.value_date);
        days.insert(day.value_date, [*day, none]);
    }
    for t in history.postings {
        if t.value_date < from || t.value_date > to {
            return invalid(format!(
                "history posting {} has value date {}, outside {from}..={to}",
                t.sequence, t.value_date
            ));
        }
        let Some(&hash) = rule_hashes.get(usize::from(t.transaction_type)) else {
            return invalid(format!(
                "history posting {} has unknown transaction type {}",
                t.sequence, t.transaction_type
            ));
        };
        days.entry(t.value_date)
            .or_insert_with(|| [IssuedPostings::none(t.value_date); 2])[1]
            .add(t, history.details.0.get(&t.sequence), hash);
    }
    for (date, [issued, passed]) in &days {
        if (issued.count, issued.postings) != (passed.count, passed.postings) {
            let (issued, passed) = (issued.count, passed.count);
            let what = match issued.cmp(&passed) {
                std::cmp::Ordering::Greater => format!("{} missing", issued - passed),
                std::cmp::Ordering::Less => format!("{} too many", passed - issued),
                std::cmp::Ordering::Equal => "at least one changed".into(),
            };
            return invalid(format!(
                "the history is not what was issued for value date {date}: {issued} postings were \
                 issued and it has {passed} ({what}). Pass every posting that `take_postings` returned with \
                 a value date from {from} on, exactly as it was, with its detail if it had one"
            ));
        }
    }
    if let Some((date, _)) = days.iter().find(|(_, [a, b])| a.rules != b.rules) {
        return Err(Error::AccountMismatch(format!(
            "{date} cannot be run again: it was posted under an earlier version of product '{}', and a \
             transaction type posted then has other position rules now, so the balances would change \
             without a posting",
            p.name
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_decimal_macros::dec;

    /// Saved states hold these numbers, so they may only change with the persistence format. The
    /// expected ones come from a separate program (Python) that follows the same definition.
    #[test]
    fn the_digests_are_the_same_in_every_build() {
        let mut p = AccountType::new("p");
        p.add_transaction_type("fee", false);
        p.add_transaction_type("deposit", false).credit("balance");
        let date = |day| Date::constant(2027, 1, day);
        let deposit = Transaction {
            value_date: date(2),
            action_date: date(2),
            transaction_type: 1,
            amount: dec!(12.50),
            system_generated: false,
            sequence: 0,
            parent: None,
            adjustment: false,
            reverses: None,
            positions_after: Vec::new(),
        };
        let reversal = Transaction {
            action_date: date(5),
            amount: dec!(-12.5),
            system_generated: true,
            sequence: 7,
            parent: Some(0),
            adjustment: true,
            reverses: Some(0),
            ..deposit.clone()
        };
        let mut issued = Vec::new();
        record(&mut issued, &deposit, None, &rule_hashes(&p));
        // as if an upgrade had changed the type's rules in between
        p.transaction_types[1].debit("fees");
        record(&mut issued, &reversal, None, &rule_hashes(&p));
        let expected = IssuedPostings {
            value_date: date(2),
            count: 2,
            postings: 6_194_565_015_561_718_251,
            rules: 4_555_058_840_086_775_766,
        };
        assert_eq!(issued, [expected]);
        let json = serde_json::to_string(&expected).unwrap();
        assert!(json.starts_with(r#"["2027-01-02",2,6194565015561718251,"#));
        let read: IssuedPostings = serde_json::from_str(&json).unwrap();
        assert_eq!(read, expected);
    }
}
