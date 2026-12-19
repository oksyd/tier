use crate::loader::de::ValueDeError;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use serde::de::{Error as _, Visitor};
use serde_json::Value;

use super::unexpected::unexpected_value;

#[derive(Default)]
pub(in crate::loader::de) struct UnknownFieldPaths {
    pub(in crate::loader::de) known: RefCell<BTreeSet<String>>,
    pub(in crate::loader::de) ignored: RefCell<BTreeSet<String>>,
}

#[derive(Clone, Copy)]
pub(in crate::loader::de) struct DeserializationContext<'a> {
    pub(in crate::loader::de) string_coercion_paths: &'a BTreeSet<String>,
    pub(in crate::loader::de) unknown_fields: Option<&'a UnknownFieldPaths>,
    pub(in crate::loader::de) buffered_strings: &'a RefCell<Vec<(usize, String)>>,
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

    pub(super) fn is_null(&self) -> bool {
        self.value.is_null()
            || self
                .coercible_string()
                .is_some_and(|raw| raw.trim() == "null")
    }

    pub(super) fn record_coerced_value(self, value: Value) {
        if value != *self.value {
            self.context
                .coerced_values
                .borrow_mut()
                .insert(self.path, value);
        }
    }
}
