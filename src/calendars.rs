//! Runtime calendar registry, canonical selector resolution, binding cache, and fingerprints.
use crate::account::AccountCore;
use crate::error::Error;
use crate::model::{AccountType, ScheduleType};
use crate::rules::{RuleAction, RuleBody};
use crate::state::Fnv;
use business_calendar::BusinessDayCalculation;
use business_calendar::Schedule;
use business_calendar::{BusinessDayCalculator, Calendar, CalendarIndex};
use safe_expr::{Arity, ObjectNamespace, Type, Value};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::{Arc, Mutex, Weak};

const AGGREGATE_CACHE_CAPACITY: usize = 64;

/// A calendar or custom calculator registered on [`RuntimeBuilder`](crate::RuntimeBuilder).
pub enum CalendarRegistration {
    Concrete(Calendar),
    Custom {
        name: String,
        calculator: Arc<dyn BusinessDayCalculator>,
    },
}

/// A resolved, immutable calendar selector and its compiled index.
#[derive(Debug, Clone)]
pub struct CalendarBinding {
    pub(crate) names: Arc<[String]>,
    pub(crate) index: CalendarIndex,
    pub(crate) fingerprint: u64,
}

#[derive(Default)]
struct AggregateCache {
    entries: HashMap<Vec<String>, Weak<CalendarBinding>>,
    order: VecDeque<Vec<String>>,
}

impl AggregateCache {
    fn get(&mut self, key: &[String]) -> Option<Arc<CalendarBinding>> {
        let weak = self.entries.get(key)?;
        if let Some(strong) = weak.upgrade() {
            return Some(strong);
        }
        self.entries.remove(key);
        self.order.retain(|queued| queued != key);
        None
    }

    fn insert(&mut self, key: Vec<String>, binding: &Arc<CalendarBinding>) {
        if self.entries.len() >= AGGREGATE_CACHE_CAPACITY {
            self.entries.retain(|_, w| w.strong_count() > 0);
            self.order.retain(|k| self.entries.contains_key(k));
            while self.entries.len() >= AGGREGATE_CACHE_CAPACITY {
                if let Some(oldest) = self.order.pop_front() {
                    self.entries.remove(&oldest);
                } else {
                    break;
                }
            }
        }
        self.entries.insert(key.clone(), Arc::downgrade(binding));
        self.order.push_back(key);
    }
}

/// Immutable runtime registry of compiled calendars and bounded joint-calendar cache.
pub struct CalendarRegistry {
    named: BTreeMap<String, Arc<CalendarBinding>>,
    defaults: Vec<String>,
    default_binding: Option<Arc<CalendarBinding>>,
    aggregates: Mutex<AggregateCache>,
}

impl std::fmt::Debug for CalendarRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CalendarRegistry")
            .field("calendars", &self.named.keys().collect::<Vec<_>>())
            .field("defaults", &self.defaults)
            .finish_non_exhaustive()
    }
}

impl CalendarRegistry {
    pub(crate) fn build(
        registrations: Vec<CalendarRegistration>,
        explicit_defaults: Option<Vec<String>>,
        product: &AccountType,
    ) -> Result<Self, Error> {
        let (named, implicit_default) = register(registrations)?;
        let defaults = default_names(explicit_defaults, implicit_default)?;
        for name in &defaults {
            if !named.contains_key(name) {
                return Err(Error::InvalidProduct(format!(
                    "default calendar '{name}' is not registered"
                )));
            }
        }

        let mut registry = Self {
            named,
            defaults,
            default_binding: None,
            aggregates: Mutex::new(AggregateCache::default()),
        };
        if !registry.defaults.is_empty() {
            let binding = registry
                .resolve_canonical(&registry.defaults, "default calendars")
                .map_err(Error::InvalidProduct)?;
            registry.default_binding = Some(binding);
        }
        for st in &product.schedule_types {
            registry.check_schedule_type(st)?;
        }
        Ok(registry)
    }

    /// A product schedule's calendars are registered and, if it adjusts dates, resolve.
    fn check_schedule_type(&self, st: &ScheduleType) -> Result<(), Error> {
        if st.calendar_names.is_empty() {
            if st.business_day_adjustment.requires_calendar() && self.named.is_empty() {
                return Err(Error::InvalidProduct(format!(
                    "schedule '{}' uses {:?} but no calendars are registered on the runtime",
                    st.name, st.business_day_adjustment
                )));
            }
            return Ok(());
        }
        let context = format!("schedule '{}'", st.name);
        let canonical =
            canonicalize_names(&st.calendar_names, &context).map_err(Error::InvalidProduct)?;
        for name in &canonical {
            if !self.named.contains_key(name) {
                return Err(Error::InvalidProduct(format!(
                    "schedule '{}' references unregistered calendar '{name}'",
                    st.name
                )));
            }
        }
        if st.business_day_adjustment.requires_calendar() {
            self.resolve_canonical(&canonical, &context)
                .map_err(Error::InvalidProduct)?;
        }
        Ok(())
    }

    pub(crate) fn get(&self, name: &str) -> Option<&CalendarIndex> {
        self.named.get(name).map(|b| &b.index)
    }

    pub(crate) fn defaults(&self) -> &[String] {
        &self.defaults
    }

    pub(crate) fn validate_and_canonicalize(
        &self,
        names: &[String],
        context: &str,
    ) -> Result<Vec<String>, String> {
        if names.is_empty() {
            return Ok(Vec::new());
        }
        let canonical = canonicalize_names(names, context)?;
        for name in &canonical {
            if !self.named.contains_key(name) {
                return Err(format!(
                    "{context} references unregistered calendar '{name}'"
                ));
            }
        }
        Ok(canonical)
    }

    pub(crate) fn resolve_canonical(
        &self,
        canonical: &[String],
        context: &str,
    ) -> Result<Arc<CalendarBinding>, String> {
        if canonical.len() == 1 {
            return self.named.get(&canonical[0]).cloned().ok_or_else(|| {
                format!(
                    "{context} references unregistered calendar '{}'",
                    canonical[0]
                )
            });
        }
        if let Some(def) = &self.default_binding {
            if canonical == self.defaults.as_slice() {
                return Ok(def.clone());
            }
        }
        {
            let mut cache = self
                .aggregates
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(hit) = cache.get(canonical) {
                return Ok(hit);
            }
        }
        let mut indexes = Vec::with_capacity(canonical.len());
        let mut member_fps = Vec::with_capacity(canonical.len());
        for name in canonical {
            let member = self
                .named
                .get(name)
                .ok_or_else(|| format!("{context} references unregistered calendar '{name}'"))?;
            indexes.push(member.index.clone());
            member_fps.push(member.index.fingerprint());
        }
        let index = CalendarIndex::intersection(&indexes)
            .map_err(|e| format!("{context} has no valid joint business-day calendar: {e}"))?;
        let binding = aggregate_binding(canonical, &member_fps, index);
        {
            let mut cache = self
                .aggregates
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(hit) = cache.get(canonical) {
                return Ok(hit);
            }
            cache.insert(canonical.to_vec(), &binding);
        }
        Ok(binding)
    }
}

/// Compiled calendars by name.
type NamedCalendars = BTreeMap<String, Arc<CalendarBinding>>;

/// Compile the registered calendars by name, and the name of the one marked as the default.
fn register(
    registrations: Vec<CalendarRegistration>,
) -> Result<(NamedCalendars, Option<String>), Error> {
    let mut named = NamedCalendars::new();
    let mut implicit_default: Option<String> = None;
    for reg in registrations {
        let name = match &reg {
            CalendarRegistration::Concrete(cal) => &cal.name,
            CalendarRegistration::Custom { name, .. } => name,
        };
        validate_calendar_name(name, "calendar registration").map_err(Error::InvalidProduct)?;
        if named.contains_key(name) {
            return Err(Error::InvalidProduct(format!(
                "duplicate calendar registration '{name}'"
            )));
        }
        let (name, index) = match reg {
            CalendarRegistration::Concrete(cal) => {
                if cal.is_default {
                    if let Some(prev) = &implicit_default {
                        return Err(Error::InvalidProduct(format!(
                            "multiple default calendars declared: '{prev}' and '{}'",
                            cal.name
                        )));
                    }
                    implicit_default = Some(cal.name.clone());
                }
                let index = cal.to_index();
                (cal.name, index)
            }
            CalendarRegistration::Custom { name, calculator } => {
                (name, CalendarIndex::from_calculator(calculator))
            }
        };
        let binding = single_binding(&name, index);
        named.insert(name, binding);
    }
    Ok((named, implicit_default))
}

/// The runtime's default calendars: the explicit list if given (which must agree with any
/// calendar marked as the default), else the one marked as the default.
fn default_names(
    explicit_defaults: Option<Vec<String>>,
    implicit_default: Option<String>,
) -> Result<Vec<String>, Error> {
    let Some(raw) = explicit_defaults else {
        return Ok(implicit_default.into_iter().collect());
    };
    if raw.is_empty() {
        return Err(Error::InvalidProduct(
            "explicit default calendar list cannot be empty".into(),
        ));
    }
    let canonical = canonicalize_names(&raw, "default calendars").map_err(Error::InvalidProduct)?;
    if let Some(impl_def) = &implicit_default {
        if canonical.as_slice() != [impl_def.as_str()] {
            return Err(Error::InvalidProduct(format!(
                "conflicting default calendar declarations: is_default on '{impl_def}' and default_calendars {canonical:?}"
            )));
        }
    }
    Ok(canonical)
}

/// The calendar `schedule` adjusts its dates by: its definition's calendars, else the account's,
/// else the runtime's default. `None` if it does not adjust dates.
pub fn bind_schedule(
    registry: &CalendarRegistry,
    account_names: &[String],
    definition: &ScheduleType,
    schedule: &Schedule,
) -> Result<Option<Arc<CalendarBinding>>, String> {
    if !schedule.adjustment.requires_calendar() {
        return Ok(None);
    }
    let schedule_name = &definition.name;
    let context = format!("schedule '{schedule_name}'");
    if !definition.calendar_names.is_empty() {
        let canonical = registry.validate_and_canonicalize(&definition.calendar_names, &context)?;
        return registry.resolve_canonical(&canonical, &context).map(Some);
    }
    if !account_names.is_empty() {
        return registry
            .resolve_canonical(account_names, &context)
            .map(Some);
    }
    if let Some(def) = &registry.default_binding {
        return Ok(Some(def.clone()));
    }
    Err(format!(
        "schedule '{schedule_name}' uses {:?} but no calendar was selected and the runtime has no default calendar",
        schedule.adjustment
    ))
}

pub fn validate_calendar_name(name: &str, context: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err(format!("empty calendar name in {context}"));
    }
    if name.trim() != name {
        return Err(format!(
            "calendar name '{name}' in {context} must not have leading or trailing whitespace"
        ));
    }
    Ok(())
}

pub fn canonicalize_names(names: &[String], context: &str) -> Result<Vec<String>, String> {
    for name in names {
        validate_calendar_name(name, context)?;
    }
    let mut sorted = names.to_vec();
    sorted.sort();
    for pair in sorted.windows(2) {
        if pair[0] == pair[1] {
            return Err(format!(
                "duplicate calendar name '{}' in {context}",
                pair[0]
            ));
        }
    }
    Ok(sorted)
}

fn single_binding(name: &str, index: CalendarIndex) -> Arc<CalendarBinding> {
    let names: Arc<[String]> = vec![name.to_string()].into();
    let fingerprint = binding_fingerprint(&names, &[index.fingerprint()], index.fingerprint());
    Arc::new(CalendarBinding {
        names,
        index,
        fingerprint,
    })
}

fn aggregate_binding(
    canonical: &[String],
    member_fps: &[u64],
    index: CalendarIndex,
) -> Arc<CalendarBinding> {
    let names: Arc<[String]> = canonical.to_vec().into();
    let fingerprint = binding_fingerprint(&names, member_fps, index.fingerprint());
    Arc::new(CalendarBinding {
        names,
        index,
        fingerprint,
    })
}

fn binding_fingerprint(names: &[String], member_fps: &[u64], joint_fp: u64) -> u64 {
    let mut h = Fnv::new();
    h.str("tx-rules.calendar-binding-entry.v1");
    h.len(names.len());
    for name in names {
        h.str(name);
    }
    h.len(member_fps.len());
    for &fp in member_fps {
        h.u64(fp);
    }
    h.u64(joint_fp);
    h.0.max(1)
}

pub fn compute_calendar_hash(acc: &AccountCore) -> Option<u64> {
    let has_base_cal = acc
        .schedules
        .iter()
        .any(|s| s.adjustment.requires_calendar());
    let has_rule_cal = acc.rules_slice().iter().any(|r| {
        matches!(
            r.body(),
            Some(RuleBody::Schedule {
                definition,
                evaluated,
            }) if definition.business_day_adjustment.requires_calendar()
                || !definition.calendar_names.is_empty()
                || evaluated.as_ref().is_some_and(|s| s.adjustment.requires_calendar())
        )
    });
    if acc.calendar_names.is_empty() && !has_base_cal && !has_rule_cal {
        return None;
    }

    let mut h = Fnv::new();
    h.str("tx-rules.calendar-binding.v2");

    // Canonical account selector
    h.sorted_names(&acc.calendar_names);

    // Base schedules in product slot order
    h.len(acc.schedules.len());
    for (i, sched) in acc.schedules.iter().enumerate() {
        h.byte(adjustment_tag(sched.adjustment));
        encode_binding(&mut h, acc.calendar_binding(i));
    }

    // Schedule rules in attach order
    let rules = acc.rules_slice();
    h.len(rules.len());
    for rule in rules {
        if let Some(RuleBody::Schedule {
            definition,
            evaluated,
        }) = rule.body()
        {
            h.byte(1);
            h.str(&rule.id);
            h.byte(u8::from(rule.action.is_add()));
            h.str(&definition.name);
            h.byte(adjustment_tag(definition.business_day_adjustment));
            h.sorted_names(&definition.calendar_names);
            if let Some(eval) = evaluated {
                h.byte(1);
                h.byte(adjustment_tag(eval.adjustment));
                let binding =
                    find_rule_binding(acc, rule.action.is_add(), &definition.name, &rule.id);
                encode_binding(&mut h, binding);
            } else {
                h.byte(0);
            }
        } else {
            h.byte(0);
        }
    }

    // Derived schedule segments in slot & boundary order
    h.len(acc.plan.schedule_segments.len());
    for (slot, segs) in acc.plan.schedule_segments.iter().enumerate() {
        h.u64(slot as u64);
        h.len(segs.len());
        for (boundary, bound) in segs {
            h.bytes(&boundary.year().to_le_bytes());
            h.byte(boundary.month().unsigned_abs());
            h.byte(boundary.day().unsigned_abs());
            h.byte(adjustment_tag(bound.schedule.adjustment));
            encode_binding(&mut h, bound.calendar.as_deref());
        }
    }

    Some(h.0.max(1))
}

fn find_rule_binding<'a>(
    acc: &'a AccountCore,
    is_add: bool,
    name: &str,
    rule_id: &str,
) -> Option<&'a CalendarBinding> {
    if is_add {
        acc.plan
            .account_schedules
            .iter()
            .find(|(k, _)| k == name)
            .and_then(|(_, versions)| versions.iter().find(|v| v.id == rule_id))
            .and_then(|v| v.value.calendar.as_deref())
    } else {
        acc.plan
            .schedule_overrides
            .iter()
            .flatten()
            .find(|v| v.id == rule_id)
            .and_then(|v| v.value.as_ref())
            .and_then(|b| b.calendar.as_deref())
    }
}

trait RuleActionExt {
    fn is_add(&self) -> bool;
}

impl RuleActionExt for RuleAction {
    fn is_add(&self) -> bool {
        matches!(self, Self::Add(_))
    }
}

/// A stable byte for each adjustment, for hashes.
pub const fn adjustment_tag(adj: BusinessDayCalculation) -> u8 {
    match adj {
        BusinessDayCalculation::AnyDay => 0,
        BusinessDayCalculation::NextBusinessDay => 1,
        BusinessDayCalculation::PreviousBusinessDay => 2,
        BusinessDayCalculation::ClosestBusinessDayOrNext => 3,
        BusinessDayCalculation::NextBusinessDayThisMonthOrPrevious => 4,
        _ => u8::MAX,
    }
}

fn encode_binding(h: &mut Fnv, binding: Option<&CalendarBinding>) {
    match binding {
        Some(b) => {
            h.byte(1);
            h.len(b.names.len());
            for n in b.names.iter() {
                h.str(n);
            }
            h.u64(b.fingerprint);
        }
        None => h.byte(0),
    }
}

/// Build a [`safe_expr::ObjectNamespace`] exposing a [`BusinessDayCalculator`] to product formulas.
pub fn calendar_namespace(
    root: &str,
    calculator: Arc<dyn BusinessDayCalculator>,
) -> ObjectNamespace<AccountCore, Arc<dyn BusinessDayCalculator>> {
    ObjectNamespace::shared(root, Arc::new(calculator))
        .typed_method("is_business_day", Arity::Exact(1), Type::Bool, |c, a| {
            Ok(Value::Bool(c.is_business_day(a[0].as_date()?)))
        })
        .typed_method("next_business_day", Arity::Exact(1), Type::Date, |c, a| {
            let d = c
                .try_get_next_business_day(a[0].as_date()?)
                .map_err(|e| safe_expr::Error::new(e.to_string()))?;
            Ok(Value::Date(d))
        })
        .typed_method(
            "previous_business_day",
            Arity::Exact(1),
            Type::Date,
            |c, a| {
                let d = c
                    .try_get_previous_business_day(a[0].as_date()?)
                    .map_err(|e| safe_expr::Error::new(e.to_string()))?;
                Ok(Value::Date(d))
            },
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    /// The tags are part of saved hashes (`terms_hash`, `calendar_hash`): they must never change.
    #[test]
    fn adjustment_tags_are_stable() {
        let tags = [
            BusinessDayCalculation::AnyDay,
            BusinessDayCalculation::NextBusinessDay,
            BusinessDayCalculation::PreviousBusinessDay,
            BusinessDayCalculation::ClosestBusinessDayOrNext,
            BusinessDayCalculation::NextBusinessDayThisMonthOrPrevious,
        ]
        .map(adjustment_tag);
        assert_eq!(tags, [0, 1, 2, 3, 4]);
    }

    fn dummy_binding(name: &str) -> Arc<CalendarBinding> {
        let index = Calendar::new(name, false).to_index();
        single_binding(name, index)
    }

    #[test]
    fn repeated_expiration_of_one_key_keeps_fifo_bounded() {
        let mut cache = AggregateCache::default();
        let key = vec!["joint".to_string()];
        for _ in 0..2 * AGGREGATE_CACHE_CAPACITY {
            assert!(cache.get(&key).is_none());
            let binding = dummy_binding("joint");
            cache.insert(key.clone(), &binding);
        }
        assert_eq!(cache.entries.len(), 1);
        assert_eq!(cache.order.len(), 1);
    }

    #[test]
    fn aggregate_cache_hits_prunes_dead_and_evicts_oldest() {
        let mut cache = AggregateCache::default();
        let b0 = dummy_binding("K0");
        cache.insert(vec!["K0".into()], &b0);
        let hit = cache.get(&[String::from("K0")]).expect("live hit");
        assert!(Arc::ptr_eq(&hit, &b0));

        // A dropped weak entry misses and removes the stale key.
        drop(hit);
        drop(b0);
        assert!(cache.get(&[String::from("K0")]).is_none());
        assert!(cache.entries.is_empty());
        assert!(cache.order.is_empty());

        // Mix live and dropped entries up to AGGREGATE_CACHE_CAPACITY: dead entries are pruned
        // while live entries stay cached.
        let mut live = Vec::new();
        for i in 0..AGGREGATE_CACHE_CAPACITY {
            let key = vec![format!("M{i:02}")];
            let b = dummy_binding(&key[0]);
            cache.insert(key, &b);
            if i % 2 == 0 {
                live.push(b);
            }
        }
        let extra = dummy_binding("EXTRA");
        cache.insert(vec!["EXTRA".into()], &extra);
        assert!(cache.entries.len() < AGGREGATE_CACHE_CAPACITY);
        assert!(cache.get(&[String::from("M00")]).is_some());
        assert!(cache.get(&[String::from("M01")]).is_none());

        // Fill exclusively with live entries up to capacity + 1 -> evicts oldest ("M00").
        while cache.entries.len() < AGGREGATE_CACHE_CAPACITY {
            let key = vec![format!("L{:02}", live.len())];
            let b = dummy_binding(&key[0]);
            cache.insert(key, &b);
            live.push(b);
        }
        let overflow = dummy_binding("OVERFLOW");
        cache.insert(vec!["OVERFLOW".into()], &overflow);
        assert_eq!(cache.entries.len(), AGGREGATE_CACHE_CAPACITY);
        assert!(cache.get(&[String::from("M00")]).is_none());
        assert!(cache.get(&[String::from("OVERFLOW")]).is_some());
    }

    #[test]
    fn registry_debug_adjustment_tags_and_name_validation() {
        let p = AccountType::new("P");
        let reg = CalendarRegistry::build(
            vec![CalendarRegistration::Concrete(Calendar::new("US", true))],
            None,
            &p,
        )
        .unwrap();
        let dbg = format!("{reg:?}");
        assert!(dbg.contains("CalendarRegistry"));
        assert!(dbg.contains("US"));

        let tags: HashSet<u8> = [
            BusinessDayCalculation::AnyDay,
            BusinessDayCalculation::NextBusinessDay,
            BusinessDayCalculation::PreviousBusinessDay,
            BusinessDayCalculation::ClosestBusinessDayOrNext,
            BusinessDayCalculation::NextBusinessDayThisMonthOrPrevious,
        ]
        .into_iter()
        .map(adjustment_tag)
        .collect();
        assert_eq!(tags.len(), 5);

        assert!(validate_calendar_name("US", "test").is_ok());
        assert!(validate_calendar_name("", "test").is_err());
        assert!(validate_calendar_name(" US", "test").is_err());
        assert!(validate_calendar_name("US ", "test").is_err());
    }
}
