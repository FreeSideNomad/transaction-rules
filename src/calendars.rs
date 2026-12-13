//! Runtime calendar registry, canonical selector resolution, binding cache, and fingerprints.
use crate::account::AccountCore;
use crate::error::Error;
use crate::model::{AccountType, BusinessDayAdjustment};
use crate::rules::{RuleAction, RuleBody};
use crate::schedule::Schedule;
use business_calendar::{BusinessDayCalculator, Calendar, CalendarIndex};
use safe_expr::{Arity, ObjectNamespace, Value};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::{Arc, Mutex, Weak};

const AGGREGATE_CACHE_CAPACITY: usize = 64;

/// A calendar or custom calculator registered on [`RuntimeBuilder`](crate::RuntimeBuilder).
pub(crate) enum CalendarRegistration {
    Concrete(Calendar),
    Custom {
        name: String,
        calculator: Arc<dyn BusinessDayCalculator>,
    },
}

/// A resolved, immutable calendar selector and its compiled index.
#[derive(Debug, Clone)]
pub(crate) struct CalendarBinding {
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
pub(crate) struct CalendarRegistry {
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
            .finish()
    }
}

impl CalendarRegistry {
    pub(crate) fn build(
        registrations: Vec<CalendarRegistration>,
        explicit_defaults: Option<Vec<String>>,
        product: &AccountType,
    ) -> Result<Self, Error> {
        let mut named: BTreeMap<String, Arc<CalendarBinding>> = BTreeMap::new();
        let mut implicit_default: Option<String> = None;

        for reg in registrations {
            match reg {
                CalendarRegistration::Concrete(cal) => {
                    validate_calendar_name(&cal.name, "calendar registration")
                        .map_err(Error::InvalidProduct)?;
                    if named.contains_key(&cal.name) {
                        return Err(Error::InvalidProduct(format!(
                            "duplicate calendar registration '{}'",
                            cal.name
                        )));
                    }
                    if cal.is_default {
                        if let Some(prev) = &implicit_default {
                            return Err(Error::InvalidProduct(format!(
                                "multiple default calendars declared: '{prev}' and '{}'",
                                cal.name
                            )));
                        }
                        implicit_default = Some(cal.name.clone());
                    }
                    let index = cal.to_index().map_err(|e| {
                        Error::InvalidProduct(format!("invalid calendar '{}': {e}", cal.name))
                    })?;
                    let binding = single_binding(&cal.name, index);
                    named.insert(cal.name, binding);
                }
                CalendarRegistration::Custom { name, calculator } => {
                    validate_calendar_name(&name, "calendar registration")
                        .map_err(Error::InvalidProduct)?;
                    if named.contains_key(&name) {
                        return Err(Error::InvalidProduct(format!(
                            "duplicate calendar registration '{name}'"
                        )));
                    }
                    let index = calculator.to_index().map_err(|e| {
                        Error::InvalidProduct(format!("invalid calendar '{name}': {e}"))
                    })?;
                    let binding = single_binding(&name, index);
                    named.insert(name, binding);
                }
            }
        }

        let defaults = match explicit_defaults {
            Some(raw) => {
                if raw.is_empty() {
                    return Err(Error::InvalidProduct(
                        "explicit default calendar list cannot be empty".into(),
                    ));
                }
                let canonical =
                    canonicalize_names(&raw, "default calendars").map_err(Error::InvalidProduct)?;
                if let Some(impl_def) = &implicit_default {
                    if canonical.as_slice() != [impl_def.as_str()] {
                        return Err(Error::InvalidProduct(format!(
                            "conflicting default calendar declarations: is_default on '{impl_def}' and default_calendars {canonical:?}"
                        )));
                    }
                }
                canonical
            }
            None => implicit_default.into_iter().collect(),
        };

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
            if !st.calendar_names.is_empty() {
                let canonical =
                    canonicalize_names(&st.calendar_names, &format!("schedule '{}'", st.name))
                        .map_err(Error::InvalidProduct)?;
                for name in &canonical {
                    if !registry.named.contains_key(name) {
                        return Err(Error::InvalidProduct(format!(
                            "schedule '{}' references unregistered calendar '{name}'",
                            st.name
                        )));
                    }
                }
                if st.business_day_adjustment.requires_calendar() {
                    registry
                        .resolve_canonical(&canonical, &format!("schedule '{}'", st.name))
                        .map_err(Error::InvalidProduct)?;
                }
            } else if st.business_day_adjustment.requires_calendar() && registry.named.is_empty() {
                return Err(Error::InvalidProduct(format!(
                    "schedule '{}' uses {:?} but no calendars are registered on the runtime",
                    st.name, st.business_day_adjustment
                )));
            }
        }

        Ok(registry)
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
        let key = canonical.to_vec();
        {
            let mut cache = self.aggregates.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(hit) = cache.get(&key) {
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
            let mut cache = self.aggregates.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(hit) = cache.get(&key) {
                return Ok(hit);
            }
            cache.insert(key, &binding);
        }
        Ok(binding)
    }
}

pub(crate) fn bind_schedule(
    registry: &CalendarRegistry,
    account_names: &[String],
    schedule_name: &str,
    schedule: &Schedule,
) -> Result<Option<Arc<CalendarBinding>>, String> {
    if !schedule.adjustment.requires_calendar() {
        return Ok(None);
    }
    let context = format!("schedule '{schedule_name}'");
    if !schedule.calendar_names.is_empty() {
        let canonical = registry.validate_and_canonicalize(&schedule.calendar_names, &context)?;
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

pub(crate) fn validate_calendar_name(name: &str, context: &str) -> Result<(), String> {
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

pub(crate) fn canonicalize_names(names: &[String], context: &str) -> Result<Vec<String>, String> {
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
    let mut h = Hash::new();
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

pub(crate) fn compute_calendar_hash(acc: &AccountCore) -> Option<u64> {
    let has_base_cal = acc
        .schedules
        .iter()
        .any(|s| s.adjustment.requires_calendar() || !s.calendar_names.is_empty());
    let has_rule_cal = acc.rules_slice().iter().any(|r| {
        matches!(
            r.body(),
            Some(RuleBody::Schedule {
                definition,
                evaluated,
            }) if definition.business_day_adjustment.requires_calendar()
                || !definition.calendar_names.is_empty()
                || evaluated.as_ref().is_some_and(|s| {
                    s.adjustment.requires_calendar() || !s.calendar_names.is_empty()
                })
        )
    });
    let has_seg_cal = acc.plan.schedule_segments.iter().any(|segs| {
        segs.iter().any(|(_, b)| {
            b.schedule.adjustment.requires_calendar() || !b.schedule.calendar_names.is_empty()
        })
    });
    if acc.calendar_names.is_empty() && !has_base_cal && !has_rule_cal && !has_seg_cal {
        return None;
    }

    let mut h = Hash::new();
    h.str("tx-rules.calendar-binding.v1");

    // Canonical account selector
    h.len(acc.calendar_names.len());
    for name in &acc.calendar_names {
        h.str(name);
    }

    // Adjusted base schedules in product slot order
    h.len(acc.schedules.len());
    for (i, sched) in acc.schedules.iter().enumerate() {
        if sched.adjustment.requires_calendar() || !sched.calendar_names.is_empty() {
            h.byte(1);
            h.u64(adjustment_tag(sched.adjustment) as u64);
            encode_sorted_names(&mut h, &sched.calendar_names);
            encode_binding(&mut h, acc.calendar_binding(i));
        } else {
            h.byte(0);
        }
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
            if definition.business_day_adjustment.requires_calendar()
                || !definition.calendar_names.is_empty()
                || evaluated.as_ref().is_some_and(|s| {
                    s.adjustment.requires_calendar() || !s.calendar_names.is_empty()
                })
            {
                h.byte(1);
                h.str(&rule.id);
                h.byte(u8::from(matches!(rule.action, RuleAction::Add(_))));
                h.str(&definition.name);
                h.byte(adjustment_tag(definition.business_day_adjustment));
                encode_sorted_names(&mut h, &definition.calendar_names);
                if let Some(eval) = evaluated {
                    h.byte(1);
                    h.byte(adjustment_tag(eval.adjustment));
                    encode_sorted_names(&mut h, &eval.calendar_names);
                    let binding =
                        find_rule_binding(acc, rule.action.is_add(), &definition.name, &rule.id);
                    encode_binding(&mut h, binding);
                } else {
                    h.byte(0);
                }
                continue;
            }
        }
        h.byte(0);
    }

    // Derived schedule segments in slot & boundary order
    h.len(acc.plan.schedule_segments.len());
    for (slot, segs) in acc.plan.schedule_segments.iter().enumerate() {
        h.u64(slot as u64);
        h.len(segs.len());
        for (boundary, bound) in segs {
            if bound.schedule.adjustment.requires_calendar()
                || !bound.schedule.calendar_names.is_empty()
            {
                h.byte(1);
                h.bytes(&boundary.year().to_le_bytes());
                h.byte(boundary.month() as u8);
                h.byte(boundary.day() as u8);
                h.byte(adjustment_tag(bound.schedule.adjustment));
                encode_sorted_names(&mut h, &bound.schedule.calendar_names);
                encode_binding(&mut h, bound.calendar.as_deref());
            } else {
                h.byte(0);
            }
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
        matches!(self, RuleAction::Add(_))
    }
}

fn adjustment_tag(adj: BusinessDayAdjustment) -> u8 {
    match adj {
        BusinessDayAdjustment::NoAdjustment => 0,
        BusinessDayAdjustment::NextWorkingDay => 1,
        BusinessDayAdjustment::PreviousWorkingDay => 2,
        BusinessDayAdjustment::ClosestWorkingDay => 3,
        BusinessDayAdjustment::NextWorkingDayThisMonthOrPrevious => 4,
    }
}

fn encode_sorted_names(h: &mut Hash, names: &[String]) {
    let mut sorted = names.to_vec();
    sorted.sort();
    h.len(sorted.len());
    for n in &sorted {
        h.str(n);
    }
}

fn encode_binding(h: &mut Hash, binding: Option<&CalendarBinding>) {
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

struct Hash(u64);

impl Hash {
    fn new() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }
    fn byte(&mut self, b: u8) {
        self.0 ^= u64::from(b);
        self.0 = self.0.wrapping_mul(0x0100_0000_01b3);
    }
    fn bytes(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.byte(b);
        }
    }
    fn u64(&mut self, v: u64) {
        self.bytes(&v.to_le_bytes());
    }
    fn len(&mut self, v: usize) {
        self.u64(v as u64);
    }
    fn str(&mut self, s: &str) {
        self.bytes(s.as_bytes());
        self.byte(0xff);
    }
}

/// Build a [`safe_expr::ObjectNamespace`] exposing a [`BusinessDayCalculator`] to product formulas.
pub fn calendar_namespace(
    root: &str,
    calculator: Arc<dyn BusinessDayCalculator>,
) -> ObjectNamespace<AccountCore, Arc<dyn BusinessDayCalculator>> {
    ObjectNamespace::shared(root, Arc::new(calculator))
        .method("is_business_day", Arity::Exact(1), |c, a| {
            Ok(Value::Bool(c.is_business_day(a[0].as_date()?)))
        })
        .method("next_business_day", Arity::Exact(1), |c, a| {
            let d = c
                .try_get_next_business_day(a[0].as_date()?)
                .map_err(|e| safe_expr::Error::new(e.to_string()))?;
            Ok(Value::Date(d))
        })
        .method("previous_business_day", Arity::Exact(1), |c, a| {
            let d = c
                .try_get_previous_business_day(a[0].as_date()?)
                .map_err(|e| safe_expr::Error::new(e.to_string()))?;
            Ok(Value::Date(d))
        })
}
