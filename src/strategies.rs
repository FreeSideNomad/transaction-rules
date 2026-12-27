//! An account type with strategies, and the products that choose from them.
//!
//! This is a layer before the runtime. [`AccountTypeDefinition::resolve`] turns an account type and a
//! product into the full [`AccountType`] that the engine runs. What the product did not choose is not
//! in it. See `docs/design/strategies-and-extensions.md`.
use crate::error::Error;
use crate::extension::ExtensionSettings;
use crate::model::{
    AccountType, InstalmentType, NamedFormula, RateType, Rule, ScheduleType, ScheduledTransaction,
    TransactionType, TriggeredTransaction, can_be_read,
};
use crate::named::reads_of_account;
use rust_decimal::Decimal;
use serde::de::{MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value as Json};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::marker::PhantomData;

/// How a kind of account works: what all its products share, and the strategies they choose from.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AccountTypeDefinition {
    /// The name by which products refer to it.
    pub name: String,
    /// Its version. A product names it too. Give the product a new version whenever it names another
    /// one here: accounts save only the version of the product.
    pub version: u32,
    /// The choices of each strategy. A product makes exactly one of each.
    #[serde(
        default,
        skip_serializing_if = "BTreeMap::is_empty",
        deserialize_with = "no_key_twice"
    )]
    pub strategies: BTreeMap<String, Vec<String>>,
    /// As in [`AccountType`].
    pub positions: Vec<String>,
    /// As in [`AccountType`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub properties: Vec<String>,
    /// As in [`AccountType`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dates: Vec<String>,
    /// As in [`AccountType`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub named_formulas: Vec<Conditional<NamedFormula>>,
    /// Numbers that a product can set, with those that count if it does not. Formulas read them as
    /// `account.<name>`. In JSON write them as strings, `"0.015"`: a number can lose digits.
    #[serde(
        default,
        skip_serializing_if = "BTreeMap::is_empty",
        deserialize_with = "no_key_twice"
    )]
    pub values: BTreeMap<String, Decimal>,
    /// As in [`AccountType`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rates: Vec<Conditional<RateType>>,
    /// As in [`AccountType`]. All products have all of them, so that they number their transactions
    /// alike; one that is not active cannot be entered.
    pub transaction_types: Vec<Conditional<TransactionType>>,
    /// As in [`AccountType`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub schedule_types: Vec<Conditional<ScheduleType>>,
    /// As in [`AccountType`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scheduled_transactions: Vec<Conditional<ScheduledTransaction>>,
    /// As in [`AccountType`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub triggered_transactions: Vec<Conditional<TriggeredTransaction>>,
    /// As in [`AccountType`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instalment: Option<Conditional<InstalmentType>>,
    /// As in [`AccountType`].
    #[serde(default)]
    pub max_back_value_days: u32,
    /// As in [`AccountType`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub constraints: Vec<Conditional<Rule>>,
    /// The extensions, with the settings that are the same for most products.
    #[serde(
        default,
        skip_serializing_if = "BTreeMap::is_empty",
        deserialize_with = "no_key_twice"
    )]
    pub extensions: BTreeMap<String, ExtensionOfType>,
    /// As in [`AccountType`], with all extensions.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extension_order: Vec<String>,
}

/// An item of an account type, and when it applies.
///
/// Two items of a kind can have the same name if no product can have both.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Conditional<T> {
    /// The item.
    #[serde(flatten)]
    pub item: T,
    /// The choice needed of each strategy that is named here: all of them must hold. Empty for an
    /// item that always applies.
    #[serde(
        default,
        skip_serializing_if = "BTreeMap::is_empty",
        deserialize_with = "no_key_twice"
    )]
    pub active_when: BTreeMap<String, Choices>,
    /// Fields that the item does not have, kept only to refuse them: a misspelt `active_when` would
    /// otherwise make the item apply always.
    #[serde(flatten)]
    unknown: BTreeMap<String, Json>,
}

/// One choice of a strategy, or any of several.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Choices {
    /// This choice.
    One(String),
    /// Any of these.
    AnyOf(Vec<String>),
}

/// An extension of an account type.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExtensionOfType {
    /// As in [`ExtensionSettings`].
    pub version: u32,
    /// Settings by name. A product can replace each as a whole, and adds those that are missing.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub config: Map<String, Json>,
    /// The settings that depend on a choice, each with its forms.
    ///
    /// A setting with several forms follows from the choices alone, and one of them must apply. One with
    /// a single form is there only if that applies, and then a product can replace it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub settings: Vec<Conditional<Setting>>,
    /// As in [`ExtensionSettings`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub publish: Vec<String>,
    /// Whether only those products have it that name it, or whose choices make one of its `settings` apply.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub optional: bool,
}

/// A form of a setting of an extension.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Setting {
    /// The name of the setting.
    pub name: String,
    /// What it is, which can be `null`. Without it the product must say.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "given"
    )]
    pub value: Option<Json>,
}

/// What one product chooses from its account type.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Product {
    /// Its name, saved in every account.
    pub name: String,
    /// Its version, saved in every account.
    pub version: u32,
    /// As in [`AccountType`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub compatible_versions: Vec<u32>,
    /// The name of its account type.
    pub account_type: String,
    /// The version of its account type.
    pub account_type_version: u32,
    /// Its choice for each strategy.
    #[serde(
        default,
        skip_serializing_if = "BTreeMap::is_empty",
        deserialize_with = "no_key_twice"
    )]
    pub choices: BTreeMap<String, String>,
    /// The numbers it sets, if they are not those of the account type.
    #[serde(
        default,
        skip_serializing_if = "BTreeMap::is_empty",
        deserialize_with = "no_key_twice"
    )]
    pub values: BTreeMap<String, Decimal>,
    /// Its settings of extensions, by extension and name.
    #[serde(
        default,
        skip_serializing_if = "BTreeMap::is_empty",
        deserialize_with = "no_key_twice"
    )]
    pub extensions: BTreeMap<String, Map<String, Json>>,
}

/// Reads a map and refuses a key that is there twice, of which the last would otherwise count.
fn no_key_twice<'de, D, V>(from: D) -> Result<BTreeMap<String, V>, D::Error>
where
    D: Deserializer<'de>,
    V: Deserialize<'de>,
{
    struct Entries<V>(PhantomData<V>);

    impl<'de, V: Deserialize<'de>> Visitor<'de> for Entries<V> {
        type Value = BTreeMap<String, V>;

        fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
            f.write_str("a map")
        }

        fn visit_map<A: MapAccess<'de>>(self, mut entries: A) -> Result<Self::Value, A::Error> {
            let mut map = BTreeMap::new();
            while let Some((key, value)) = entries.next_entry::<String, V>()? {
                if map.contains_key(&key) {
                    return Err(serde::de::Error::custom(format!("'{key}' is there twice")));
                }
                map.insert(key, value);
            }
            Ok(map)
        }
    }

    from.deserialize_map(Entries(PhantomData))
}

/// Reads a value that is there, also if it is `null`.
fn given<'de, D: Deserializer<'de>>(from: D) -> Result<Option<Json>, D::Error> {
    Json::deserialize(from).map(Some)
}

fn invalid<T>(message: impl Into<String>) -> Result<T, Error> {
    Err(Error::InvalidProduct(message.into()))
}

impl Choices {
    fn all(&self) -> &[String] {
        match self {
            Self::One(one) => std::slice::from_ref(one),
            Self::AnyOf(several) => several,
        }
    }

    fn has(&self, choice: &str) -> bool {
        self.all().iter().any(|c| c == choice)
    }
}

impl<T> From<T> for Conditional<T> {
    fn from(item: T) -> Self {
        Self {
            item,
            active_when: BTreeMap::new(),
            unknown: BTreeMap::new(),
        }
    }
}

impl<T> Conditional<T> {
    /// The item, only for products with this choice.
    #[must_use]
    pub fn when(mut self, strategy: &str, choice: &str) -> Self {
        let choice = Choices::One(choice.into());
        self.active_when.insert(strategy.into(), choice);
        self
    }

    /// The item, only for products with one of these choices.
    #[must_use]
    pub fn when_any(mut self, strategy: &str, choices: &[&str]) -> Self {
        let choices = choices.iter().map(|&c| c.into()).collect();
        let choices = Choices::AnyOf(choices);
        self.active_when.insert(strategy.into(), choices);
        self
    }

    /// The item, if the choices make it apply. They have one for every strategy.
    fn applies(&self, choices: &BTreeMap<String, String>) -> bool {
        holds(&self.active_when, choices)
    }

    /// Whether a product can have both.
    fn can_meet(&self, other: &Self) -> bool {
        self.active_when.iter().all(|(strategy, needed)| {
            let other = other.active_when.get(strategy);
            other.is_none_or(|other| needed.all().iter().any(|c| other.has(c)))
        })
    }
}

/// Whether the choices, one for every strategy, meet all of these conditions.
fn holds(needed: &BTreeMap<String, Choices>, choices: &BTreeMap<String, String>) -> bool {
    let mut needed = needed.iter();
    needed.all(|(strategy, needed)| needed.has(&choices[strategy]))
}

fn chosen<T: Clone>(items: &[Conditional<T>], choices: &BTreeMap<String, String>) -> Vec<T> {
    let items = items.iter().filter(|i| i.applies(choices));
    items.map(|i| i.item.clone()).collect()
}

/// Checks the conditions of one kind of item, and collects the strategies they name.
struct Conditions<'a> {
    strategies: &'a BTreeMap<String, Vec<String>>,
    used: BTreeSet<&'a str>,
}

impl<'a> Conditions<'a> {
    fn check<T>(
        &mut self,
        kind: &str,
        items: &'a [Conditional<T>],
        name: fn(&T) -> &str,
    ) -> Result<(), Error> {
        for (n, one) in items.iter().enumerate() {
            let what = format!("{kind} '{}'", name(&one.item));
            if let Some(field) = one.unknown.keys().next() {
                return invalid(format!("{what} has an unknown field '{field}'"));
            }
            for (strategy, needed) in &one.active_when {
                let Some(choices) = self.strategies.get(strategy) else {
                    return invalid(format!("{what} names an unknown strategy '{strategy}'"));
                };
                self.used.insert(strategy);
                if needed.all().is_empty() {
                    return invalid(format!("{what} is active with no choice of '{strategy}'"));
                }
                if let Some(choice) = needed.all().iter().find(|c| !choices.contains(c)) {
                    return invalid(format!("{what}: '{strategy}' has no choice '{choice}'"));
                }
            }
            let mut before = items[..n].iter();
            if before.any(|o| name(&o.item) == name(&one.item) && o.can_meet(one)) {
                return invalid(format!("a product could have two of {what}"));
            }
        }
        Ok(())
    }
}

impl ExtensionOfType {
    /// The settings for a product, which has `own`.
    fn config_of(
        &self,
        product: &Product,
        own: Option<&Map<String, Json>>,
    ) -> Result<Map<String, Json>, String> {
        let mut own = own.cloned().unwrap_or_default();
        let mut config = self.config.clone();
        let names: BTreeSet<_> = self.settings.iter().map(|s| &s.item.name).collect();
        for name in names {
            let forms = self.settings.iter().filter(|s| s.item.name == *name);
            let mut active = forms.clone().filter(|s| s.applies(&product.choices));
            let several = forms.count() > 1;
            let given = own.remove(name);
            let value = match (active.next(), given) {
                (None, None) if !several => continue,
                (None, None) => return Err(format!("no form of setting '{name}' has its choices")),
                (None, Some(_)) => {
                    return Err(format!("setting '{name}' does not go with its choices"));
                }
                (Some(form), Some(_)) if several && form.item.value.is_some() => {
                    return Err(format!("setting '{name}' follows from its choices"));
                }
                (Some(_), Some(given)) => given,
                (Some(form), None) => match &form.item.value {
                    Some(value) => value.clone(),
                    None => return Err(format!("its choices need setting '{name}'")),
                },
            };
            config.insert(name.clone(), value);
        }
        config.extend(own);
        Ok(config)
    }
}

impl AccountTypeDefinition {
    /// Check what does not depend on a product: every condition names a strategy and a choice that
    /// exist, every strategy changes something, no product can get two items of one name, formulas can
    /// read all values, and `extension_order` names only extensions that are there.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidProduct`] with the first thing that is wrong.
    pub fn check(&self) -> Result<(), Error> {
        for (strategy, choices) in &self.strategies {
            let different: BTreeSet<_> = choices.iter().collect();
            if different.len() < 2 || different.len() < choices.len() {
                return invalid(format!("strategy '{strategy}' needs different choices"));
            }
        }
        let mut conditions = Conditions {
            strategies: &self.strategies,
            used: BTreeSet::new(),
        };
        conditions.check("named formula", &self.named_formulas, |f| &f.name)?;
        conditions.check("transaction type", &self.transaction_types, |t| &t.name)?;
        conditions.check("schedule", &self.schedule_types, |s| &s.name)?;
        conditions.check("scheduled transaction", &self.scheduled_transactions, |s| {
            &s.name
        })?;
        conditions.check("triggered transaction", &self.triggered_transactions, |t| {
            &t.name
        })?;
        conditions.check("rate table", &self.rates, |r| &r.name)?;
        conditions.check("constraint", &self.constraints, |c| &c.name)?;
        conditions.check("instalment", self.instalment.as_slice(), |i| {
            &i.transaction_type
        })?;
        for (extension, ours) in &self.extensions {
            let kind = format!("extension '{extension}': setting");
            conditions.check(&kind, &ours.settings, |s| &s.name)?;
            let mut names = ours.settings.iter().map(|s| &s.item.name);
            if let Some(name) = names.find(|n| ours.config.contains_key(*n)) {
                return invalid(format!("{kind} '{name}' is in its config too"));
            }
        }
        let used = conditions.used;
        let types = self.transaction_types.iter().map(|t| &t.item.name);
        let mut types: Vec<_> = types.collect();
        types.dedup();
        let mut seen = BTreeSet::new();
        if let Some(name) = types.into_iter().find(|name| !seen.insert(*name)) {
            return invalid(format!(
                "the forms of transaction type '{name}' must follow one another"
            ));
        }
        if let Some(strategy) = self.strategies.keys().find(|s| !used.contains(s.as_str())) {
            return invalid(format!("nothing depends on strategy '{strategy}'"));
        }
        self.check_values()?;
        self.check_order()
    }

    /// Formulas can read every value, and nothing else has its name.
    fn check_values(&self) -> Result<(), Error> {
        let formulas = self.named_formulas.iter().map(|f| &f.item.name);
        let others = [&self.positions, &self.properties, &self.dates];
        let others: BTreeSet<_> = others.into_iter().flatten().chain(formulas).collect();
        for name in self.values.keys() {
            if !can_be_read(name) {
                return invalid(format!("no formula can read a value named '{name}'"));
            }
            if name == "start_date" || others.contains(name) {
                return invalid(format!("value '{name}' has the name of something else"));
            }
        }
        Ok(())
    }

    fn check_order(&self) -> Result<(), Error> {
        let mut seen = BTreeSet::new();
        for name in &self.extension_order {
            if !self.extensions.contains_key(name) {
                return invalid(format!(
                    "extension_order names '{name}', which is not an extension"
                ));
            }
            if !seen.insert(name) {
                return invalid(format!("extension_order names '{name}' twice"));
            }
        }
        Ok(())
    }

    /// The full definition of a product: all that always applies and all that it chose.
    ///
    /// It has the name and the version of the product, so a saved account names these.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidProduct`] if the account type does not pass [`check`](Self::check); the product
    /// is for another account type or version; it lacks a choice, or makes one that does not exist; it
    /// sets a value or an extension that is not there; a choice needs a setting of an extension that
    /// nobody gives, or does not go with one that the product gives; or something reads or posts what is
    /// not active with these choices. All else is checked when the runtime is built, also whether an
    /// extension needs a transaction type that is not active.
    pub fn resolve(&self, product: &Product) -> Result<AccountType, Error> {
        self.check()?;
        self.check_choices(product)
            .and_then(|()| self.resolved(product))
            .map_err(|e| match e {
                Error::InvalidProduct(why) => {
                    Error::InvalidProduct(format!("product '{}': {why}", product.name))
                }
                other => other,
            })
    }

    fn check_choices(&self, product: &Product) -> Result<(), Error> {
        let (name, version) = (&product.account_type, product.account_type_version);
        if (name, version) != (&self.name, self.version) {
            return invalid(format!(
                "it is for version {version} of account type '{name}', not version {} of '{}'",
                self.version, self.name
            ));
        }
        for (strategy, choice) in &product.choices {
            match self.strategies.get(strategy) {
                None => return invalid(format!("there is no strategy '{strategy}'")),
                Some(choices) if !choices.contains(choice) => {
                    let choices = choices.join("', '");
                    return invalid(format!(
                        "strategy '{strategy}' has no choice '{choice}', only '{choices}'"
                    ));
                }
                Some(_) => {}
            }
        }
        let mut strategies = self.strategies.keys();
        if let Some(strategy) = strategies.find(|s| !product.choices.contains_key(*s)) {
            return invalid(format!("it makes no choice for strategy '{strategy}'"));
        }
        Ok(())
    }

    fn resolved(&self, product: &Product) -> Result<AccountType, Error> {
        let choices = &product.choices;
        let extensions = self.extensions_of(product)?;
        let has = |name: &&String| extensions.contains_key(*name);
        let mut named_formulas = chosen(&self.named_formulas, choices);
        named_formulas.extend(self.values_of(product)?);
        let full = AccountType {
            name: product.name.clone(),
            positions: self.positions.clone(),
            properties: self.properties.clone(),
            dates: self.dates.clone(),
            named_formulas,
            rates: chosen(&self.rates, choices),
            transaction_types: self.types_of(choices),
            schedule_types: chosen(&self.schedule_types, choices),
            scheduled_transactions: chosen(&self.scheduled_transactions, choices),
            triggered_transactions: chosen(&self.triggered_transactions, choices),
            instalment: chosen(self.instalment.as_slice(), choices).pop(),
            version: product.version,
            compatible_versions: product.compatible_versions.clone(),
            max_back_value_days: self.max_back_value_days,
            constraints: chosen(&self.constraints, choices),
            extension_order: self.extension_order.iter().filter(has).cloned().collect(),
            extensions,
        };
        self.check_reads(&full)?;
        crate::model::check_posts(&full)?;
        Ok(full)
    }

    /// The values, as named formulas that are only a number.
    fn values_of(&self, product: &Product) -> Result<Vec<NamedFormula>, Error> {
        let mut names = product.values.keys();
        if let Some(name) = names.find(|n| !self.values.contains_key(*n)) {
            return invalid(format!("the account type has no value '{name}'"));
        }
        let values = self.values.iter().map(|(name, usual)| NamedFormula {
            name: name.clone(),
            expression: product.values.get(name).unwrap_or(usual).to_string(),
        });
        Ok(values.collect())
    }

    fn extensions_of(
        &self,
        product: &Product,
    ) -> Result<BTreeMap<String, ExtensionSettings>, Error> {
        let mut named = product.extensions.keys();
        if let Some(name) = named.find(|n| !self.extensions.contains_key(*n)) {
            return invalid(format!("the account type has no extension '{name}'"));
        }
        let mut extensions = BTreeMap::new();
        for (name, ours) in &self.extensions {
            let own = product.extensions.get(name);
            let mut active = ours.settings.iter().filter(|s| s.applies(&product.choices));
            if ours.optional && own.is_none() && active.next().is_none() {
                continue;
            }
            let config = ours.config_of(product, own);
            let config = config.or_else(|why| invalid(format!("extension '{name}': {why}")))?;
            let settings = ExtensionSettings {
                version: ours.version,
                config: config.into(),
                publish: ours.publish.clone(),
            };
            extensions.insert(name.clone(), settings);
        }
        Ok(extensions)
    }

    /// Every product has the same transaction types in the same order, so that their numbers mean the
    /// same everywhere. One that is not active stays, but cannot be entered. Its validations would never
    /// run and may read what the product does not have, so they do not stay.
    fn types_of(&self, choices: &BTreeMap<String, String>) -> Vec<TransactionType> {
        let forms = self
            .transaction_types
            .chunk_by(|a, b| a.item.name == b.item.name);
        let types = forms.map(|forms| {
            let active = forms.iter().find(|t| t.applies(choices));
            let mut ty = active.unwrap_or(&forms[0]).item.clone();
            if active.is_none() {
                ty.inactive = true;
                ty.validations.clear();
            }
            ty
        });
        types.collect()
    }

    /// No formula reads a named formula or an extension that the product does not have. The runtime
    /// would refuse it too, but could not say why.
    fn check_reads(&self, full: &AccountType) -> Result<(), Error> {
        let formulas = self.named_formulas.iter().map(|f| &f.item.name);
        let formulas =
            formulas.filter(|name| !full.named_formulas.iter().any(|f| f.name == **name));
        let formulas = formulas.map(|name| (name, name.clone()));
        // `account.<name>` alone can be a position of that name
        let extensions = self.extensions.keys();
        let extensions = extensions.filter(|name| !full.extensions.contains_key(*name));
        let extensions = extensions.map(|name| (name, format!("{name}.")));
        let named = full.named_formulas.iter().map(|f| f.expression.as_str());
        let read: Vec<_> = full.expressions().into_iter().chain(named).collect();
        for (name, start) in formulas.chain(extensions) {
            if let Some(formula) = read.iter().find(|f| reads_of_account(&start, f)) {
                return invalid(format!(
                    "'{formula}' reads '{name}', which is not active with its choices"
                ));
            }
        }
        Ok(())
    }
}
