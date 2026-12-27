//! JSON text inside binary formats, for `#[serde(with = "crate::text")]`.
//!
//! A format such as `postcard` does not describe itself, so it can only read types that know their
//! shape. Decimals, JSON values and fields that are left out when they are empty do not work there.
//! Such a field is written as one string of JSON. JSON and other text formats see the field as it is.
use serde::de::{DeserializeOwned, Error as _};
use serde::ser::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

pub fn serialize<T: Serialize, S: Serializer>(value: &T, s: S) -> Result<S::Ok, S::Error> {
    if s.is_human_readable() {
        return value.serialize(s);
    }
    let text = serde_json::to_string(value).map_err(S::Error::custom)?;
    s.serialize_str(&text)
}

pub fn deserialize<'de, T: DeserializeOwned, D: Deserializer<'de>>(d: D) -> Result<T, D::Error> {
    if d.is_human_readable() {
        return T::deserialize(d);
    }
    serde_json::from_str(&String::deserialize(d)?).map_err(D::Error::custom)
}
