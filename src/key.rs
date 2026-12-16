//! Tenant keys, whose type `TENANCY_KEY_TYPE` chooses at runtime.

use std::fmt;

use laravel::db::{Decode, Row, Value};
use laravel::str::Uuid;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::config::KeyType;
use crate::error::TenancyError;

/// A tenant's primary key: an integer, a UUID, or a string, as `TENANCY_KEY_TYPE` says.
///
/// A key binds to queries as its column's own type, so a UUID key compares with a native
/// PostgreSQL `uuid` column. Two keys of the same tenant compare equal. It serializes as a JSON
/// number for integer keys and as a JSON string otherwise.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum TenantKey {
    /// An `int` key.
    Int(i64),
    /// A `uuid` key.
    Uuid(Uuid),
    /// A `string` key.
    String(String),
}

impl TenantKey {
    /// Parse `text`, such as a key from a header or a route parameter, as a key of `key_type`.
    ///
    /// # Errors
    ///
    /// Returns [`TenancyError::InvalidKey`], which answers with a `404`, when `text` is empty or
    /// isn't a key of that type.
    pub fn parse(key_type: KeyType, text: &str) -> Result<Self, TenancyError> {
        let text = text.trim();
        let invalid = |reason: &str| TenancyError::InvalidKey {
            key: text.to_owned(),
            reason: reason.to_owned(),
        };
        if text.is_empty() {
            return Err(invalid("the tenant key is empty"));
        }
        match key_type {
            KeyType::Int => text.parse().map(Self::Int).map_err(|_| invalid("it isn't an integer")),
            KeyType::Uuid => text.parse().map(Self::Uuid).map_err(|_| invalid("it isn't a UUID")),
            KeyType::String if text.len() > 255 => Err(invalid("it's longer than 255 characters")),
            KeyType::String => Ok(Self::String(text.to_owned())),
        }
    }

    /// This key as a key of `key_type`, such as a key read from a column whose driver returned
    /// another type.
    ///
    /// # Errors
    ///
    /// Returns [`TenancyError::InvalidKey`] when the key isn't one of that type.
    pub fn to_type(&self, key_type: KeyType) -> Result<Self, TenancyError> {
        match (self, key_type) {
            (Self::Int(_), KeyType::Int) | (Self::Uuid(_), KeyType::Uuid) | (Self::String(_), KeyType::String) => {
                Ok(self.clone())
            }
            _ => Self::parse(key_type, &self.to_string()),
        }
    }

    /// The key as an integer, for an `int` key.
    #[must_use]
    pub const fn as_int(&self) -> Option<i64> {
        match self {
            Self::Int(id) => Some(*id),
            _ => None,
        }
    }

    /// The key as a UUID, for a `uuid` key.
    #[must_use]
    pub const fn as_uuid(&self) -> Option<Uuid> {
        match self {
            Self::Uuid(id) => Some(*id),
            _ => None,
        }
    }
}

impl fmt::Display for TenantKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Int(id) => write!(f, "{id}"),
            Self::Uuid(id) => write!(f, "{}", id.hyphenated()),
            Self::String(id) => f.write_str(id),
        }
    }
}

impl From<i64> for TenantKey {
    fn from(id: i64) -> Self {
        Self::Int(id)
    }
}

impl From<Uuid> for TenantKey {
    fn from(id: Uuid) -> Self {
        Self::Uuid(id)
    }
}

impl From<String> for TenantKey {
    fn from(id: String) -> Self {
        Self::String(id)
    }
}

impl From<&str> for TenantKey {
    fn from(id: &str) -> Self {
        Self::String(id.to_owned())
    }
}

impl From<TenantKey> for Value<'_> {
    fn from(key: TenantKey) -> Self {
        match key {
            TenantKey::Int(id) => id.into(),
            TenantKey::Uuid(id) => id.into(),
            TenantKey::String(id) => id.into(),
        }
    }
}

impl From<&TenantKey> for Value<'_> {
    fn from(key: &TenantKey) -> Self {
        key.clone().into()
    }
}

/// Reads an integer column as [`TenantKey::Int`], a UUID column as [`TenantKey::Uuid`], and any
/// other column as [`TenantKey::String`]. SQLite and MySQL keep UUIDs as text, so the package
/// converts keys it reads to `TENANCY_KEY_TYPE` with [`TenantKey::to_type`].
impl Decode for TenantKey {
    fn decode(row: &Row, index: usize) -> laravel::Result<Self> {
        if let Ok(id) = i64::decode(row, index) {
            return Ok(Self::Int(id));
        }
        if let Ok(id) = Uuid::decode(row, index) {
            return Ok(Self::Uuid(id));
        }

        String::decode(row, index).map(Self::String)
    }
}

impl Serialize for TenantKey {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Int(id) => serializer.serialize_i64(*id),
            other => serializer.serialize_str(&other.to_string()),
        }
    }
}

impl<'de> Deserialize<'de> for TenantKey {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Raw {
            Int(i64),
            Text(String),
        }

        Ok(match Raw::deserialize(deserializer)? {
            Raw::Int(id) => Self::Int(id),
            Raw::Text(text) => text.parse().map_or(Self::String(text), Self::Uuid),
        })
    }
}

/// A Rust type that a model's tenant column may have, for [`fill`](crate::fill) and
/// [`scope`](crate::scope): `i64`, [`Uuid`], `String`, or an `Option` of one of them for a
/// nullable column.
pub trait TenantColumn: Sized {
    /// The column's value for the tenant whose key is `key`.
    ///
    /// # Errors
    ///
    /// Returns [`TenancyError::InvalidKey`] when the key doesn't fit the type, such as a string
    /// key in an `i64` column.
    fn from_key(key: &TenantKey) -> Result<Self, TenancyError>;

    /// The value as text, to compare with a key, or `None` for no tenant.
    fn key_text(&self) -> Option<String>;
}

impl TenantColumn for i64 {
    fn from_key(key: &TenantKey) -> Result<Self, TenancyError> {
        match key {
            TenantKey::Int(id) => Ok(*id),
            other => other.to_string().parse().map_err(|_| TenancyError::InvalidKey {
                key: other.to_string(),
                reason: "the tenant column is an integer".to_owned(),
            }),
        }
    }

    fn key_text(&self) -> Option<String> {
        Some(self.to_string())
    }
}

impl TenantColumn for Uuid {
    fn from_key(key: &TenantKey) -> Result<Self, TenancyError> {
        match key {
            TenantKey::Uuid(id) => Ok(*id),
            other => other.to_string().parse().map_err(|_| TenancyError::InvalidKey {
                key: other.to_string(),
                reason: "the tenant column is a UUID".to_owned(),
            }),
        }
    }

    fn key_text(&self) -> Option<String> {
        Some(self.hyphenated().to_string())
    }
}

impl TenantColumn for String {
    fn from_key(key: &TenantKey) -> Result<Self, TenancyError> {
        Ok(key.to_string())
    }

    fn key_text(&self) -> Option<String> {
        Some(self.clone())
    }
}

impl<T: TenantColumn> TenantColumn for Option<T> {
    fn from_key(key: &TenantKey) -> Result<Self, TenancyError> {
        T::from_key(key).map(Some)
    }

    fn key_text(&self) -> Option<String> {
        self.as_ref().and_then(TenantColumn::key_text)
    }
}
