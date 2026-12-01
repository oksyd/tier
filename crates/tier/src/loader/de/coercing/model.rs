use crate::loader::de::ValueDeError;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;
use serde::de::{Error as _, Unexpected, Visitor};
use serde_json::Value;

use crate::path::normalize_path;

use super::unexpected::unexpected_value;

#[derive(Default)]
pub(in crate::loader::de) struct UnknownFieldPaths {
    pub(in crate::loader::de) known: RefCell<BTreeSet<String>>,
    pub(in crate::loader::de) ignored: RefCell<Vec<String>>,
}

#[derive(Clone, Copy)]
pub(in crate::loader::de) struct DeserializationContext<'a> {
    pub(in crate::loader::de) string_coercion_paths: &'a BTreeSet<String>,
    pub(in crate::loader::de) unknown_fields: Option<&'a UnknownFieldPaths>,
    pub(in crate::loader::de) coerced_values: &'a RefCell<BTreeMap<String, Value>>,
}

impl<'a> DeserializationContext<'a> {
    pub(in crate::loader::de) fn at(
        self,
        value: &'a Value,
        path: impl Into<String>,
    ) -> CoercingDeserializer<'a> {
        CoercingDeserializer {
            value,
            path: path.into(),
            context: self,
        }
    }
}

pub(in crate::loader::de) struct CoercingDeserializer<'a> {
    pub(super) value: &'a Value,
    pub(super) path: String,
    pub(super) context: DeserializationContext<'a>,
}

impl<'a> CoercingDeserializer<'a> {
    pub(super) fn coercible_string(&self) -> Option<&'a str> {
        match self.value {
            Value::String(value) if self.context.string_coercion_paths.contains(&self.path) => {
                Some(value)
            }
            _ => None,
        }
    }

    pub(super) fn invalid_type<'de, V>(&self, visitor: &V) -> ValueDeError
    where
        V: Visitor<'de>,
    {
        ValueDeError::invalid_type(unexpected_value(self.value), visitor)
    }

    pub(super) fn invalid_string_type<'de, V>(&self, raw: &str, visitor: &V) -> ValueDeError
    where
        V: Visitor<'de>,
    {
        ValueDeError::invalid_type(Unexpected::Str(raw), visitor)
    }

    pub(super) fn record_known_path(&self, path: &str) {
        if let Some(fields) = self.context.unknown_fields {
            let normalized = normalize_path(path);
            if !normalized.is_empty() {
                fields.known.borrow_mut().insert(normalized);
            }
        }
    }

    pub(super) fn record_ignored_path(&self, path: &str) {
        if let Some(fields) = self.context.unknown_fields {
            let normalized = normalize_path(path);
            if !normalized.is_empty() {
                fields.ignored.borrow_mut().push(normalized);
            }
        }
    }

    pub(super) fn record_coerced_value<T>(&self, value: &T)
    where
        T: Serialize,
    {
        let coercible = self.context.string_coercion_paths.contains(&self.path);
        if self.value.is_string() && !coercible {
            return;
        }
        // Eligible strings must remain observed even when unchanged: retries
        // use that observation to avoid treating accepted strings as numbers.
        if let Ok(value) = serde_json::to_value(value)
            && (coercible || value != *self.value)
        {
            self.context
                .coerced_values
                .borrow_mut()
                .insert(self.path.clone(), value);
        }
    }
}
