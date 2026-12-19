use crate::loader::de::ValueDeError;
use serde::de::{
    Deserialize, Deserializer, Error as _, IntoDeserializer, Visitor, value::MapAccessDeserializer,
};
use serde_json::Value;

use crate::path::join_path;

use super::access::{CoercingMapAccess, CoercingSeqAccess};
use super::model::CoercingDeserializer;
use super::scalar;

macro_rules! deserialize_number_from_value {
    ($method:ident, $visit:ident, $ty:ty $(, $check:ident)?) => {
        fn $method<V>(self, visitor: V) -> Result<V::Value, Self::Error>
        where
            V: Visitor<'de>,
        {
            let value = match self.value {
                Value::Number(number) => <$ty>::deserialize(number).ok(),
                _ => self.coercible_string().and_then(|raw| raw.trim().parse::<$ty>().ok()),
            }
            $(.filter(|value| value.$check()))?
            .ok_or_else(|| self.invalid_type(&visitor))?;
            // Validation and reports must see the same number as the typed field.
            self.record_coerced_value(serde_json::to_value(value).map_err(ValueDeError::custom)?);
            visitor.$visit(value)
        }
    };
}

impl<'de, 'a> Deserializer<'de> for CoercingDeserializer<'a>
where
    'a: 'de,
{
    type Error = ValueDeError;

    fn deserialize_any<V>(self, visitor: V) -> Result<V::Value, Self::Error>
    where
        V: Visitor<'de>,
    {
        match self.value {
            Value::Null => visitor.visit_unit(),
            Value::Bool(value) => visitor.visit_bool(*value),
            Value::Number(number) => number
                .deserialize_any(visitor)
                .map_err(ValueDeError::custom),
            Value::String(value) => {
                // Flatten can report a borrowed string's type error at its parent.
                self.context
                    .buffered_strings
                    .borrow_mut()
                    .push((value.as_ptr().addr(), self.path));
                visitor.visit_borrowed_str(value)
            }
            Value::Array(_) => self.deserialize_seq(visitor),
            Value::Object(_) => self.deserialize_map(visitor),
        }
    }

    fn deserialize_bool<V>(self, visitor: V) -> Result<V::Value, Self::Error>
    where
        V: Visitor<'de>,
    {
        if let Value::Bool(value) = self.value {
            return visitor.visit_bool(*value);
        }
        let value = self
            .coercible_string()
            .and_then(scalar::parse_bool)
            .ok_or_else(|| self.invalid_type(&visitor))?;
        self.record_coerced_value(Value::Bool(value));
        visitor.visit_bool(value)
    }

    deserialize_number_from_value!(deserialize_i8, visit_i8, i8);
    deserialize_number_from_value!(deserialize_i16, visit_i16, i16);
    deserialize_number_from_value!(deserialize_i32, visit_i32, i32);
    deserialize_number_from_value!(deserialize_i64, visit_i64, i64);
    deserialize_number_from_value!(deserialize_i128, visit_i128, i128);
    deserialize_number_from_value!(deserialize_u8, visit_u8, u8);
    deserialize_number_from_value!(deserialize_u16, visit_u16, u16);
    deserialize_number_from_value!(deserialize_u32, visit_u32, u32);
    deserialize_number_from_value!(deserialize_u64, visit_u64, u64);
    deserialize_number_from_value!(deserialize_u128, visit_u128, u128);
    deserialize_number_from_value!(deserialize_f32, visit_f32, f32, is_finite);
    deserialize_number_from_value!(deserialize_f64, visit_f64, f64, is_finite);

    fn deserialize_char<V>(self, visitor: V) -> Result<V::Value, Self::Error>
    where
        V: Visitor<'de>,
    {
        let Value::String(value) = self.value else {
            return Err(self.invalid_type(&visitor));
        };
        let mut chars = value.chars();
        match (chars.next(), chars.next()) {
            (Some(ch), None) => visitor.visit_char(ch),
            _ => Err(self.invalid_type(&visitor)),
        }
    }

    fn deserialize_str<V>(self, visitor: V) -> Result<V::Value, Self::Error>
    where
        V: Visitor<'de>,
    {
        match self.value {
            Value::String(value) => visitor.visit_borrowed_str(value),
            _ => Err(self.invalid_type(&visitor)),
        }
    }

    fn deserialize_string<V>(self, visitor: V) -> Result<V::Value, Self::Error>
    where
        V: Visitor<'de>,
    {
        match self.value {
            Value::String(value) => visitor.visit_string(value.clone()),
            _ => Err(self.invalid_type(&visitor)),
        }
    }

    fn deserialize_bytes<V>(self, visitor: V) -> Result<V::Value, Self::Error>
    where
        V: Visitor<'de>,
    {
        match self.value {
            Value::String(value) => visitor.visit_borrowed_bytes(value.as_bytes()),
            _ => self.deserialize_seq(visitor),
        }
    }

    fn deserialize_byte_buf<V>(self, visitor: V) -> Result<V::Value, Self::Error>
    where
        V: Visitor<'de>,
    {
        match self.value {
            Value::String(value) => visitor.visit_byte_buf(value.as_bytes().to_vec()),
            _ => self.deserialize_seq(visitor),
        }
    }

    fn deserialize_option<V>(self, visitor: V) -> Result<V::Value, Self::Error>
    where
        V: Visitor<'de>,
    {
        if self.is_null() {
            self.record_coerced_value(Value::Null);
            return visitor.visit_none();
        }

        visitor.visit_some(self)
    }

    fn deserialize_unit<V>(self, visitor: V) -> Result<V::Value, Self::Error>
    where
        V: Visitor<'de>,
    {
        if self.is_null() {
            self.record_coerced_value(Value::Null);
            return visitor.visit_unit();
        }

        Err(self.invalid_type(&visitor))
    }

    fn deserialize_unit_struct<V>(
        self,
        _name: &'static str,
        visitor: V,
    ) -> Result<V::Value, Self::Error>
    where
        V: Visitor<'de>,
    {
        self.deserialize_unit(visitor)
    }

    fn deserialize_newtype_struct<V>(
        self,
        _name: &'static str,
        visitor: V,
    ) -> Result<V::Value, Self::Error>
    where
        V: Visitor<'de>,
    {
        visitor.visit_newtype_struct(self)
    }

    fn deserialize_seq<V>(self, visitor: V) -> Result<V::Value, Self::Error>
    where
        V: Visitor<'de>,
    {
        match self.value {
            Value::Array(values) => visitor.visit_seq(CoercingSeqAccess::new(
                values.iter().enumerate(),
                self.path,
                self.context,
            )),
            _ => Err(self.invalid_type(&visitor)),
        }
    }

    fn deserialize_tuple<V>(self, len: usize, visitor: V) -> Result<V::Value, Self::Error>
    where
        V: Visitor<'de>,
    {
        if let Some(fields) = self.context.unknown_fields
            && let Value::Array(values) = self.value
        {
            let path = |index: usize| join_path(&self.path, &index.to_string());
            fields.known.borrow_mut().extend((0..len).map(path));
            fields
                .ignored
                .borrow_mut()
                .extend((len..values.len()).map(path));
        }
        self.deserialize_seq(visitor)
    }

    fn deserialize_tuple_struct<V>(
        self,
        _name: &'static str,
        len: usize,
        visitor: V,
    ) -> Result<V::Value, Self::Error>
    where
        V: Visitor<'de>,
    {
        self.deserialize_tuple(len, visitor)
    }

    fn deserialize_map<V>(self, visitor: V) -> Result<V::Value, Self::Error>
    where
        V: Visitor<'de>,
    {
        match self.value {
            Value::Object(map) => {
                visitor.visit_map(CoercingMapAccess::new(map.iter(), self.path, self.context))
            }
            _ => Err(self.invalid_type(&visitor)),
        }
    }

    fn deserialize_struct<V>(
        self,
        _name: &'static str,
        fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Self::Error>
    where
        V: Visitor<'de>,
    {
        if let Some(paths) = self.context.unknown_fields {
            paths
                .known
                .borrow_mut()
                .extend(fields.iter().map(|key| join_path(&self.path, key)));
        }
        self.deserialize_map(visitor)
    }

    fn deserialize_enum<V>(
        self,
        _name: &'static str,
        _variants: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Self::Error>
    where
        V: Visitor<'de>,
    {
        match self.value {
            Value::String(value) => visitor.visit_enum(value.as_str().into_deserializer()),
            Value::Object(map) if map.len() == 1 => visitor.visit_enum(MapAccessDeserializer::new(
                CoercingMapAccess::new(map.iter(), self.path, self.context),
            )),
            Value::Object(_) => Err(serde::de::Error::custom(
                "expected an externally tagged enum object with exactly one variant",
            )),
            _ => Err(self.invalid_type(&visitor)),
        }
    }

    fn deserialize_identifier<V>(self, visitor: V) -> Result<V::Value, Self::Error>
    where
        V: Visitor<'de>,
    {
        self.deserialize_string(visitor)
    }

    fn deserialize_ignored_any<V>(self, visitor: V) -> Result<V::Value, Self::Error>
    where
        V: Visitor<'de>,
    {
        if let Some(fields) = self.context.unknown_fields
            && !self.path.is_empty()
        {
            fields.ignored.borrow_mut().insert(self.path);
        }
        visitor.visit_unit()
    }
}
