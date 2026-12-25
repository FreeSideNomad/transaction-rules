//! Extensions: code with its own state per account, set up in the product and called by the engine.
//! See the guide, "Extensions".
use crate::account::AccountCore;
use crate::error::{Error, schedule_error};
use crate::expressions::Expressions;
use crate::model::{AccountType, can_be_read};
use crate::named::NamedFormulas;
use crate::plan::SchedRef;
use jiff::civil::Date;
use rust_decimal::Decimal;
use safe_expr::Value;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value as Json;
use std::any::Any;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Debug;
use std::ops::{Deref, DerefMut};
use std::sync::Arc;

/// Code with its own state for each account, such as a list of invoices.
///
/// It is for what positions and formulas cannot hold. A product sets it up in [`AccountType::extensions`]; the application
/// registers the code with [`RuntimeBuilder::extension`](crate::RuntimeBuilder::extension).
///
/// The engine keeps the state. When something in the past changes, it takes the copy from before that
/// day and tells the extension again of all that came after. So the functions must depend on their arguments
/// only: no clock, no random numbers, no order of a hash map. What the context says of days to come
/// can change later: read it when it is needed and do not keep it in the state.
/// [`check_run_again`](crate::AccountTypeRuntime::check_run_again) tests this.
pub trait Extension: Sized + 'static {
    /// The name in [`AccountType::extensions`] and in formulas.
    const NAME: &'static str;
    /// The version of the configuration and the state. Others are refused.
    const VERSION: u32;
    /// The configuration in the product.
    type Config: DeserializeOwned + Send + Sync;
    /// What one account keeps. It is saved as JSON: a map needs keys that are strings or numbers there.
    /// Of two states that are equal the engine keeps the older one, so `PartialEq` must compare every
    /// field.
    type State: Serialize + DeserializeOwned + Clone + PartialEq + Debug + Send + Sync;

    /// Check the configuration against the product when the runtime is built. Look here for every
    /// transaction type that the extension posts: those that are not active with the product's choices
    /// are left out of `product`.
    ///
    /// # Errors
    ///
    /// The product cannot work with this configuration.
    fn check(config: &Self::Config, product: &AccountType) -> Result<(), Error>;

    /// The state of a new account, before anything happens on its start date.
    ///
    /// Do not copy terms of the account into it: a change of terms does not call this again. Read them
    /// from the context when they are needed.
    ///
    /// # Errors
    ///
    /// The terms of the account are not valid for the extension.
    fn open(config: &Self::Config, context: &ExtensionContext) -> Result<Self::State, Error>;

    /// Something happened: change the state if need be, and return what to post, as transaction types and
    /// amounts. The engine posts it on the same day like any triggered transaction. No extension
    /// hears of it, nor of what it triggers.
    ///
    /// # Errors
    ///
    /// Any error: the call to the runtime fails and changes nothing.
    fn on_event(
        config: &Self::Config,
        context: &ExtensionContext,
        event: &ExtensionEvent,
        state: StateMut<Self>,
    ) -> Result<Vec<(String, Decimal)>, Error>;

    /// The names of the numbers that formulas can read as `account.<NAME>.<number>`.
    #[must_use]
    fn numbers(_config: &Self::Config) -> Vec<String> {
        Vec::new()
    }

    /// One of the [`numbers`](Self::numbers), on `day`.
    #[must_use]
    fn number(_config: &Self::Config, _state: &Self::State, _name: &str, _day: Date) -> Decimal {
        Decimal::ZERO
    }

    /// The names of the dates that formulas can read as `account.<NAME>.<date>`.
    #[must_use]
    fn dates(_config: &Self::Config) -> Vec<String> {
        Vec::new()
    }

    /// One of the [`dates`](Self::dates), on `day`. A formula that reads it when there is none fails.
    #[must_use]
    fn date(_config: &Self::Config, _state: &Self::State, _name: &str, _day: Date) -> Option<Date> {
        None
    }

    /// The numbers and dates of other extensions that this one reads, as `<NAME>.<number>`. The
    /// product is refused if there is no such number or date, or if that extension does not run
    /// before this one.
    #[must_use]
    fn reads(_config: &Self::Config) -> Vec<String> {
        Vec::new()
    }

    /// The named formulas that it reads with [`ExtensionContext::number_on`]. The product is refused
    /// if one is missing or cannot be read for a day to come.
    #[must_use]
    fn reads_on(_config: &Self::Config) -> Vec<String> {
        Vec::new()
    }
}

/// The state of one account, to read and to change.
///
/// The engine copies a state only when it is written to, and keeps a copy for each day on which it
/// changed. So look first, and write only what is new.
pub struct StateMut<'a, T: Extension>(&'a mut Arc<Held<T>>);

impl<T: Extension> Deref for StateMut<'_, T> {
    type Target = T::State;
    fn deref(&self) -> &T::State {
        &self.0.state
    }
}

impl<T: Extension> DerefMut for StateMut<'_, T> {
    fn deref_mut(&mut self) -> &mut T::State {
        // copies the state only if a snapshot or a rollback holds it too
        &mut Arc::make_mut(self.0).state
    }
}

impl<T: Extension> Debug for StateMut<'_, T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

/// What an extension hears.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ExtensionEvent<'a> {
    /// The day starts; the transactions scheduled at its start come after this.
    StartOfDay,
    /// A transaction was posted, and what it triggers comes after this.
    #[non_exhaustive]
    Transaction {
        /// Its transaction type.
        transaction_type: &'a str,
        /// Its amount, rounded.
        amount: Decimal,
        /// Whether it came from outside, not from the product.
        external: bool,
        /// Its [`detail`](crate::ExternalTransaction::detail), if it came with one.
        detail: Option<&'a Json>,
    },
    /// The day ends, after the transactions scheduled at its end.
    EndOfDay,
}

/// What an extension can know of the account.
pub struct ExtensionContext<'a> {
    p: &'a AccountType,
    b: &'a Expressions,
    acc: &'a AccountCore,
    day: Date,
}

impl ExtensionContext<'_> {
    /// The day of the event.
    #[must_use]
    pub const fn day(&self) -> Date {
        self.day
    }

    /// The account's start date.
    #[must_use]
    pub const fn start_date(&self) -> Date {
        self.acc.start_date
    }

    /// A position, property or named formula, as a formula reads it on this day; or, as
    /// `<NAME>.<number>`, a number of an extension that runs before this one. A rate is read through a
    /// named formula.
    ///
    /// # Errors
    ///
    /// There is no such number; the formula fails, or reads this extension or one that runs after it.
    pub fn number(&self, name: &str) -> Result<Decimal, Error> {
        if let Some(field) = self.of_another(name) {
            return Ok(field?.read(self.acc, self.day)?.as_num()?);
        }
        let at = |names: &[String]| names.iter().position(|n| n == name);
        if let Some(i) = at(&self.p.positions) {
            return Ok(self.acc.positions[i]);
        }
        if let Some(i) = at(&self.p.properties) {
            return Ok(self.acc.property_at(i, self.day)?);
        }
        let formula = self.p.named_formulas.iter().position(|f| f.name == name);
        let i = formula.ok_or_else(|| Error::InvalidParams(format!("unknown number '{name}'")))?;
        self.acc.set_frame(self.day, None);
        Ok(self.b.named().eval(i, self.acc)?.as_num()?)
    }

    /// A named formula with `value_date` on `day`, also a day to come. As for
    /// [`due_dates`](Self::due_dates), the terms are those in force on the day of the event: a change of
    /// terms counts from its own day, however late it is entered. Rate tables of the product are read by
    /// the date the formula gives.
    ///
    /// # Errors
    ///
    /// There is no such named formula; it reads a position or an extension, itself or through another
    /// formula, because these are not known for another day; it fails or is not a number.
    pub fn number_on(&self, name: &str, day: Date) -> Result<Decimal, Error> {
        let named = self.b.named();
        let i = named.to_come(name).map_err(Error::InvalidParams)?;
        self.acc.set_frame_ahead(day, self.day);
        let value = named.eval(i, self.acc);
        self.acc.set_frame(self.day, None);
        Ok(value?.as_num()?)
    }

    /// What `<NAME>.<number or date>` names; `None` if the name is not of this form.
    fn of_another(&self, name: &str) -> Option<Result<Field, Error>> {
        let (extension, value) = name.split_once('.')?;
        let field = self.acc.plan.extensions.reads(extension, value);
        let unknown = || Error::InvalidParams(format!("unknown name '{name}'"));
        Some(field.ok_or_else(unknown))
    }

    /// A date of the account, as a formula reads it on this day; or, as `<NAME>.<date>`, a date of an
    /// extension that runs before this one.
    ///
    /// # Errors
    ///
    /// The product has no such date; the extension has none now, or runs after this one.
    pub fn date(&self, name: &str) -> Result<Date, Error> {
        let missing = || Error::InvalidParams(format!("there is no date '{name}' on {}", self.day));
        self.date_if_any(name)?.ok_or_else(missing)
    }

    /// As [`date`](Self::date), but `None` if the extension named has no such date now. A date of the
    /// account is always there.
    ///
    /// # Errors
    ///
    /// The name is not that of a date; the extension runs after this one.
    pub fn date_if_any(&self, name: &str) -> Result<Option<Date>, Error> {
        if let Some(field) = self.of_another(name) {
            let field = field?;
            if !field.is_date {
                let message = format!("'{name}' is a number, not a date");
                return Err(Error::InvalidParams(message));
            }
            return Ok(field.state(self.acc)?.date(&field.name, self.day));
        }
        let i = crate::model::index_of(&self.p.dates, name, "date")?;
        Ok(Some(self.acc.date_at(i, self.day)))
    }

    /// The due dates of a schedule of the product from `from` through `to`, in order. Days to come
    /// are included, by the terms in force on the day of the event: a change of terms counts from
    /// its own day, however late it is entered.
    ///
    /// # Errors
    ///
    /// The product has no such schedule; a date cannot be moved to a business day.
    pub fn due_dates(&self, schedule: &str, from: Date, to: Date) -> Result<Vec<Date>, Error> {
        let schedule = SchedRef::Product(self.p.schedule_type(schedule)?);
        let Some(now) = self.acc.plan.resolve_schedule(self.acc, schedule, self.day) else {
            return Ok(Vec::new());
        };
        let from = from.max(self.acc.start_date);
        let due = now
            .schedule
            .occurrences(from, to, now.calendar_index())
            .map_err(schedule_error)?;
        let dates = due
            .map(|o| o.map(|o| o.date))
            .collect::<Result<Vec<_>, _>>();
        let mut dates = dates.map_err(schedule_error)?;
        dates.sort_unstable();
        dates.dedup();
        Ok(dates)
    }
}

/// The settings of an extension in a product.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtensionSettings {
    /// The extension's version the configuration is written for.
    pub version: u32,
    /// The extension's own configuration.
    pub config: Json,
    /// The [`numbers`](Extension::numbers) whose changes the application publishes; see
    /// [`number_changes`](crate::AccountTypeRuntime::number_changes).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub publish: Vec<String>,
}

/// A published number of an extension that a call changed. From
/// [`AccountTypeRuntime::number_changes`](crate::AccountTypeRuntime::number_changes).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct NumberChange {
    /// The extension and its number, as `<NAME>.<number>`.
    pub name: String,
    /// The value before the call.
    pub before: Decimal,
    /// The value now.
    pub after: Decimal,
}

/// The state of one extension as stored.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Stored {
    version: u32,
    #[serde(with = "crate::text")]
    state: Json,
}

/// The states of an account's extensions. In JSON a map by name of `version` and `state`.
///
/// Without extensions it is `None`, one word in the account.
#[derive(Debug, Clone, Default)]
pub struct ExtensionStates(Option<Box<Repr>>);

#[derive(Debug, Clone)]
enum Repr {
    /// In the order of the product's extensions. `None` while that extension runs.
    Open(Vec<Option<State>>),
    /// Read from JSON, before the runtime has seen it.
    Stored(BTreeMap<String, Stored>),
}

impl ExtensionStates {
    fn new(repr: Repr) -> Self {
        let is_empty = match &repr {
            Repr::Open(states) => states.is_empty(),
            Repr::Stored(states) => states.is_empty(),
        };
        Self((!is_empty).then(|| Box::new(repr)))
    }

    pub(crate) const fn is_empty(&self) -> bool {
        self.0.is_none()
    }

    fn open(&self) -> &[Option<State>] {
        match self.0.as_deref() {
            Some(Repr::Open(states)) => states,
            _ => &[],
        }
    }

    fn stored(&self) -> Result<BTreeMap<String, Stored>, serde_json::Error> {
        match self.0.as_deref() {
            Some(Repr::Stored(states)) => Ok(states.clone()),
            _ => self.open().iter().flatten().map(|s| s.stored()).collect(),
        }
    }

    /// The state in slot `i`, unless its extension or an earlier one is running: then it has not
    /// heard of the event yet.
    fn settled(&self, i: usize) -> Option<&dyn AnyState> {
        let upto = self.open().get(..=i)?;
        if upto.iter().any(Option::is_none) {
            return None;
        }
        upto[i].as_deref()
    }

    pub(crate) fn get<T: Extension>(&self) -> Option<&T::State> {
        let mut states = self.open().iter().flatten();
        states.find_map(|s| Some(&s.as_any().downcast_ref::<Held<T>>()?.state))
    }
}

impl PartialEq for ExtensionStates {
    fn eq(&self, other: &Self) -> bool {
        match (self.0.as_deref(), other.0.as_deref()) {
            (None, None) => true,
            (Some(Repr::Open(a)), Some(Repr::Open(b))) => {
                a.len() == b.len()
                    && a.iter().zip(b).all(|(a, b)| match (a, b) {
                        (Some(a), Some(b)) => Arc::ptr_eq(a, b) || a.same(&**b),
                        (a, b) => a.is_none() && b.is_none(),
                    })
            }
            _ => matches!((self.stored(), other.stored()), (Ok(a), Ok(b)) if a == b),
        }
    }
}

impl Eq for ExtensionStates {}

impl Serialize for ExtensionStates {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let stored = self.stored().map_err(serde::ser::Error::custom)?;
        stored.serialize(s)
    }
}

impl<'de> Deserialize<'de> for ExtensionStates {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(Self::new(Repr::Stored(BTreeMap::deserialize(d)?)))
    }
}

type Heard = Result<Vec<(String, Decimal)>, Error>;

/// An extension's state for one account and its configuration, the types hidden.
trait AnyState: Debug + Send + Sync {
    fn number(&self, name: &str, day: Date) -> Decimal;
    fn date(&self, name: &str, day: Date) -> Option<Date>;
    fn hear(self: Arc<Self>, to: &ExtensionContext, e: &ExtensionEvent) -> (State, Heard);
    fn stored(&self) -> Result<(String, Stored), serde_json::Error>;
    fn same(&self, other: &dyn AnyState) -> bool;
    fn as_any(&self) -> &dyn Any;
}

type State = Arc<dyn AnyState>;

struct Held<T: Extension> {
    config: Arc<T::Config>,
    state: T::State,
}

impl<T: Extension> Debug for Held<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.state.fmt(f)
    }
}

impl<T: Extension> Clone for Held<T> {
    fn clone(&self) -> Self {
        let (config, state) = (self.config.clone(), self.state.clone());
        Self { config, state }
    }
}

impl<T: Extension> AnyState for Held<T> {
    fn number(&self, name: &str, day: Date) -> Decimal {
        T::number(&self.config, &self.state, name, day)
    }
    fn date(&self, name: &str, day: Date) -> Option<Date> {
        T::date(&self.config, &self.state, name, day)
    }
    fn hear(mut self: Arc<Self>, to: &ExtensionContext, e: &ExtensionEvent) -> (State, Heard) {
        let config = self.config.clone();
        let heard = T::on_event(&config, to, e, StateMut(&mut self));
        (self, heard)
    }
    fn stored(&self) -> Result<(String, Stored), serde_json::Error> {
        let state = serde_json::to_value(&self.state)?;
        let version = T::VERSION;
        Ok((T::NAME.into(), Stored { version, state }))
    }
    fn same(&self, other: &dyn AnyState) -> bool {
        let other = other.as_any().downcast_ref::<Self>();
        other.is_some_and(|other| self.state == other.state)
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

type Open = Box<dyn Fn(&ExtensionContext) -> Result<State, Error> + Send + Sync>;
type Owns = Box<dyn Fn(&dyn AnyState) -> bool + Send + Sync>;
type Load = Box<dyn Fn(&Stored) -> Result<State, Error> + Send + Sync>;

/// An extension with the product's configuration: how it starts and reads a state.
pub struct Bound {
    name: String,
    numbers: Vec<String>,
    dates: Vec<String>,
    reads: Vec<String>,
    /// Those of the numbers that the product publishes.
    publish: Vec<String>,
    reads_on: Vec<String>,
    open: Open,
    load: Load,
    /// Whether a state is of this code with this very configuration.
    owns: Owns,
}

/// An extension's code: its name, its version and how it takes a configuration.
pub type Registered = (&'static str, u32, Bind);
type Bind = fn(&Json, &AccountType) -> Result<Bound, Error>;

pub fn registered<T: Extension>() -> Registered {
    (T::NAME, T::VERSION, bind::<T>)
}

fn bind<T: Extension>(config: &Json, product: &AccountType) -> Result<Bound, Error> {
    let name = T::NAME;
    let config = T::Config::deserialize(config)
        .map_err(|e| Error::InvalidProduct(format!("the configuration of '{name}': {e}")))?;
    T::check(&config, product)?;
    let (numbers, dates) = (T::numbers(&config), T::dates(&config));
    let (reads, reads_on) = (T::reads(&config), T::reads_on(&config));
    let config = Arc::new(config);
    let (for_load, for_owns) = (config.clone(), config.clone());
    Ok(Bound {
        name: name.into(),
        numbers,
        dates,
        reads,
        publish: Vec::new(),
        reads_on,
        open: Box::new(move |context| {
            let state = T::open(&config, context)?;
            let config = config.clone();
            Ok(Arc::new(Held::<T> { config, state }))
        }),
        load: Box::new(move |stored| {
            let invalid = |e: String| {
                Error::AccountMismatch(format!("the saved state of extension '{name}' {e}"))
            };
            if stored.version != T::VERSION {
                let (had, now) = (stored.version, T::VERSION);
                return Err(invalid(format!("has version {had}, not {now}")));
            }
            let state = T::State::deserialize(&stored.state)
                .map_err(|e| invalid(format!("cannot be read: {e}")))?;
            let config = for_load.clone();
            Ok(Arc::new(Held::<T> { config, state }))
        }),
        owns: Box::new(move |state| {
            let held = state.as_any().downcast_ref::<Held<T>>();
            held.is_some_and(|held| Arc::ptr_eq(&held.config, &for_owns))
        }),
    })
}

/// A number or a date of an extension.
#[derive(Clone)]
pub struct Field {
    slot: usize,
    name: String,
    pub is_date: bool,
}

impl Field {
    fn state<'a>(&self, acc: &'a AccountCore) -> Result<&'a dyn AnyState, safe_expr::Error> {
        let name = &self.name;
        acc.states.settled(self.slot).ok_or_else(|| {
            safe_expr::Error::new(format!(
                "'{name}' is of an extension that is running or runs later: it has not heard of this yet"
            ))
        })
    }

    pub(crate) fn read(&self, acc: &AccountCore, day: Date) -> Result<Value, safe_expr::Error> {
        let (state, name) = (self.state(acc)?, &self.name);
        if self.is_date {
            let date = state.date(name, day).map(Value::Date);
            let missing = || safe_expr::Error::new(format!("there is no date '{name}' on {day}"));
            return date.ok_or_else(missing);
        }
        Ok(Value::Num(state.number(name, day)))
    }
}

/// A product's extensions in the order in which they run, ready to run. `None` without any: the engine
/// asks this for each posting.
#[derive(Clone, Default)]
pub struct ExtensionSet(Option<Arc<[Bound]>>);

impl Debug for ExtensionSet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let names = self.iter().map(|bound| &bound.name);
        f.debug_list().entries(names).finish()
    }
}

/// The number or date `value` of extension `name`, if it is there and has it.
fn find(set: &[Bound], name: &str, value: &str) -> Option<Field> {
    let slot = set.iter().position(|bound| bound.name == name)?;
    let has = |names: &[String]| names.iter().any(|n| n == value);
    let is_date = has(&set[slot].dates);
    (is_date || has(&set[slot].numbers)).then(|| Field {
        slot,
        name: value.into(),
        is_date,
    })
}

/// Formulas can read each number and date, and by one name only one.
fn check_fields(bound: &Bound) -> Result<(), String> {
    let mut seen = BTreeSet::new();
    let fields = bound.numbers.iter().chain(&bound.dates);
    for name in std::iter::once(&bound.name).chain(fields.clone()) {
        if !can_be_read(name) {
            return Err(format!("has the name '{name}', which no formula can read"));
        }
    }
    let mut fields = fields;
    fields
        .find(|name| !seen.insert(*name))
        .map_or(Ok(()), |name| {
            Err(format!("has two numbers or dates named '{name}'"))
        })
}

impl ExtensionSet {
    pub(crate) fn build(p: &AccountType, registered: &[Registered]) -> Result<Self, Error> {
        let mut set = Vec::<Bound>::new();
        // The checks do not see types that are not active, so they refuse to post one.
        let mut active = p.clone();
        active.transaction_types.retain(|t| !t.inactive);
        for name in order(p)? {
            let settings = &p.extensions[name];
            let invalid = |e: String| Error::InvalidProduct(format!("extension '{name}' {e}"));
            // the last one registered counts, as for functions
            let code = registered.iter().rev().find(|(n, ..)| n == name);
            let (_, version, bind) = code.ok_or_else(|| invalid("is not registered".into()))?;
            if *version != settings.version {
                let wants = settings.version;
                return Err(invalid(format!("has version {version}, not {wants}")));
            }
            // A frozen posting is not made again, so its extension would not be asked either.
            if let Some(t) = active.transaction_types.iter().find(|t| t.frozen) {
                return Err(invalid(format!(
                    "cannot work with frozen type '{}'",
                    t.name
                )));
            }
            let mut bound = bind(&settings.config, &active)?;
            check_fields(&bound).map_err(invalid)?;
            for other in &bound.reads {
                let field = other.split_once('.').and_then(|(e, n)| find(&set, e, n));
                field.ok_or_else(|| {
                    invalid(format!("reads '{other}', which no extension before it has"))
                })?;
            }
            let mut publish = settings.publish.iter();
            if let Some(number) = publish.find(|n| !bound.numbers.contains(n)) {
                return Err(invalid(format!("has no number '{number}' to publish")));
            }
            bound.publish.clone_from(&settings.publish);
            set.push(bound);
        }
        Ok(Self((!set.is_empty()).then(|| set.into())))
    }

    /// Refuse an extension that reads a formula for days to come that cannot be read so.
    pub(crate) fn check_reads_on(&self, named: &NamedFormulas) -> Result<(), Error> {
        for Bound { name, reads_on, .. } in self.iter() {
            for formula in reads_on {
                named
                    .to_come(formula)
                    .map_err(|e| Error::InvalidProduct(format!("extension '{name}': {e}")))?;
            }
        }
        Ok(())
    }

    pub(crate) const fn is_empty(&self) -> bool {
        self.0.is_none()
    }

    pub(crate) fn iter(&self) -> std::slice::Iter<'_, Bound> {
        self.0.as_deref().unwrap_or_default().iter()
    }

    /// The number or date `value` of extension `name`, if it has it.
    pub(crate) fn reads(&self, name: &str, value: &str) -> Option<Field> {
        find(self.0.as_deref().unwrap_or_default(), name, value)
    }

    /// The published numbers on `day`, each with its extension: in the order in which the extensions
    /// run, and of each in the order of its list.
    pub(crate) fn published<'a>(
        &'a self,
        states: &'a ExtensionStates,
        day: Date,
    ) -> impl Iterator<Item = (&'a str, &'a str, Decimal)> {
        self.iter().enumerate().flat_map(move |(slot, bound)| {
            let state = states.settled(slot);
            let names = bound.publish.iter();
            names.filter_map(move |n| Some((&*bound.name, &**n, state?.number(n, day))))
        })
    }

    /// Give states read from JSON their types. Those of another runtime are read like JSON too: they have
    /// its code and its configuration.
    pub(crate) fn load(&self, states: &mut ExtensionStates) -> Result<(), Error> {
        if self.owns(states) {
            return Ok(());
        }
        let unsaved =
            |e| Error::AccountMismatch(format!("an extension state cannot be saved: {e}"));
        let mut stored = states.stored().map_err(unsaved)?;
        let mut open = Vec::new();
        for Bound { name, load, .. } in self.iter() {
            let state = stored.remove(name).ok_or_else(|| {
                Error::AccountMismatch(format!("there is no saved state of extension '{name}'"))
            })?;
            open.push(Some(load(&state)?));
        }
        if let Some(name) = stored.keys().next() {
            return Err(Error::AccountMismatch(format!(
                "the product has no extension '{name}', but the saved account has"
            )));
        }
        *states = ExtensionStates::new(Repr::Open(open));
        Ok(())
    }
}

impl ExtensionSet {
    /// Whether these states are of this runtime.
    fn owns(&self, states: &ExtensionStates) -> bool {
        let open = states.open();
        let stored = matches!(states.0.as_deref(), Some(Repr::Stored(_)));
        let mut both = self.iter().zip(open);
        !stored
            && open.len() == self.iter().count()
            && both.all(|(bound, state)| state.as_deref().is_some_and(|s| (bound.owns)(s)))
    }

    /// Check that states are the same after they were saved as JSON.
    pub(crate) fn check_saved(&self, states: &ExtensionStates) -> Result<(), Error> {
        let mismatch = |e: serde_json::Error| {
            Error::AccountMismatch(format!("an extension state cannot be saved: {e}"))
        };
        let json = serde_json::to_string(states).map_err(mismatch)?;
        let mut read = serde_json::from_str(&json).map_err(mismatch)?;
        self.load(&mut read)?;
        if read != *states {
            let changed = "an extension state is not the same after it was saved as JSON";
            return Err(Error::AccountMismatch(changed.into()));
        }
        Ok(())
    }
}

/// Give the account the states of a new one, by its terms now.
pub fn open(p: &AccountType, b: &Expressions, acc: &mut AccountCore) -> Result<(), Error> {
    let day = acc.start_date;
    let mut states = Vec::new();
    // each can read those before it
    for e in acc.plan.clone().extensions.iter() {
        acc.states = ExtensionStates::new(Repr::Open(states.clone()));
        let context = ExtensionContext { p, b, acc, day };
        states.push(Some((e.open)(&context)?));
    }
    acc.states = ExtensionStates::new(Repr::Open(states));
    Ok(())
}

/// The names of the extensions in the order in which they run. One needs no order.
fn order(p: &AccountType) -> Result<Vec<&String>, Error> {
    let names = || p.extensions.keys();
    let order: Vec<_> = p.extension_order.iter().collect();
    if order.is_empty() && p.extensions.len() < 2 {
        return Ok(names().collect());
    }
    let mut sorted = order.clone();
    sorted.sort_unstable();
    if !sorted.into_iter().eq(names()) {
        return Err(Error::InvalidProduct(format!(
            "'extension_order' must have each of {:?} once",
            names().collect::<Vec<_>>()
        )));
    }
    Ok(order)
}

/// Tell extension `i` of an event. Returns the transaction types and amounts to post.
pub fn hear(
    p: &AccountType,
    b: &Expressions,
    acc: &mut AccountCore,
    i: usize,
    day: Date,
    event: &ExtensionEvent,
) -> Result<Vec<(usize, Decimal)>, Error> {
    let missing = || Error::AccountMismatch("the account must be reopened after loading".into());
    let slot = |acc: &mut AccountCore, state| match acc.states.0.as_deref_mut() {
        Some(Repr::Open(states)) => std::mem::replace(&mut states[i], state),
        _ => None,
    };
    let state = slot(acc, None).ok_or_else(missing)?;
    let (state, heard) = state.hear(&ExtensionContext { p, b, acc, day }, event);
    slot(acc, Some(state));
    let plan = &acc.plan;
    let named = |e: Error| {
        let name = plan.extensions.iter().nth(i).map_or("", |b| &b.name);
        let message = format!("extension '{name}' on {day}: {e}");
        Error::Formula(safe_expr::Error::new(message))
    };
    let mut out = Vec::new();
    for (name, amount) in heard.map_err(named)? {
        let tt = p.postable(&name).map_err(named)?;
        let amount = crate::forecast::round_for(plan, tt, amount);
        if !amount.is_zero() || plan.tx_sets_position[tt] {
            out.push((tt, amount));
        }
    }
    Ok(out)
}
