use crate::loader::de::ValueDeError;

use serde::de::{
    DeserializeSeed, Deserializer, Error as _, IntoDeserializer, MapAccess, SeqAccess, Unexpected,
    Visitor,
};
use serde_json::Value;

use crate::path::join_path;

use super::model::DeserializationContext;

pub(super) struct CoercingSeqAccess<'a, I> {
    iter: I,
    parent_path: String,
    context: DeserializationContext<'a>,
}

impl<'a, I> CoercingSeqAccess<'a, I> {
    pub(super) fn new(iter: I, parent_path: String, context: DeserializationContext<'a>) -> Self {
        Self {
            iter,
            parent_path,
            context,
        }
    }
}

impl<'de, 'a, I> SeqAccess<'de> for CoercingSeqAccess<'a, I>
where
    'a: 'de,
    I: ExactSizeIterator<Item = (usize, &'a Value)>,
{
    type Error = ValueDeError;

    fn next_element_seed<T>(&mut self, seed: T) -> Result<Option<T::Value>, Self::Error>
    where
        T: DeserializeSeed<'de>,
    {
        let Some((index, value)) = self.iter.next() else {
            return Ok(None);
        };
        let path = join_path(&self.parent_path, &index.to_string());
        seed.deserialize(self.context.at(value, path)).map(Some)
    }

    fn size_hint(&self) -> Option<usize> {
        Some(self.iter.len())
    }
}

pub(super) struct CoercingMapAccess<'a, I> {
    iter: I,
    current: Option<(&'a str, &'a Value)>,
    parent_path: String,
    context: DeserializationContext<'a>,
}

impl<'a, I> CoercingMapAccess<'a, I> {
    pub(super) fn new(iter: I, parent_path: String, context: DeserializationContext<'a>) -> Self {
        Self {
            iter,
            current: None,
            parent_path,
            context,
        }
    }
}

impl<'de, 'a, I> MapAccess<'de> for CoercingMapAccess<'a, I>
where
    'a: 'de,
    I: ExactSizeIterator<Item = (&'a String, &'a Value)>,
{
    type Error = ValueDeError;

    fn next_key_seed<K>(&mut self, seed: K) -> Result<Option<K::Value>, Self::Error>
    where
        K: DeserializeSeed<'de>,
    {
        let Some((key, value)) = self.iter.next() else {
            return Ok(None);
        };
        self.current = Some((key.as_str(), value));
        seed.deserialize(MapKey(key)).map(Some)
    }

    fn next_value_seed<V>(&mut self, seed: V) -> Result<V::Value, Self::Error>
    where
        V: DeserializeSeed<'de>,
    {
        let Some((key, value)) = self.current.take() else {
            return Err(ValueDeError::custom(
                "map value requested before key was deserialized",
            ));
        };
        let path = join_path(&self.parent_path, key);
        seed.deserialize(self.context.at(value, path))
    }

    fn size_hint(&self) -> Option<usize> {
        Some(self.iter.len())
    }
}

// JSON object keys are strings on the wire. Only interpret them as scalars
// when a typed map asks for one, independently of value coercion rules.
struct MapKey<'a>(&'a str);

macro_rules! scalar_key {
    ($method:ident, $visit:ident) => {
        fn $method<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
            if self.0.trim() != self.0 {
                return Err(ValueDeError::invalid_type(
                    Unexpected::Str(self.0),
                    &visitor,
                ));
            }
            let value = serde_json::from_str(self.0)
                .map_err(|_| ValueDeError::invalid_type(Unexpected::Str(self.0), &visitor))?;
            visitor.$visit(value)
        }
    };
}

impl<'de> Deserializer<'de> for MapKey<'de> {
    type Error = ValueDeError;

    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        visitor.visit_borrowed_str(self.0)
    }

    scalar_key!(deserialize_bool, visit_bool);
    scalar_key!(deserialize_i8, visit_i8);
    scalar_key!(deserialize_i16, visit_i16);
    scalar_key!(deserialize_i32, visit_i32);
    scalar_key!(deserialize_i64, visit_i64);
    scalar_key!(deserialize_i128, visit_i128);
    scalar_key!(deserialize_u8, visit_u8);
    scalar_key!(deserialize_u16, visit_u16);
    scalar_key!(deserialize_u32, visit_u32);
    scalar_key!(deserialize_u64, visit_u64);
    scalar_key!(deserialize_u128, visit_u128);
    scalar_key!(deserialize_f32, visit_f32);
    scalar_key!(deserialize_f64, visit_f64);

    fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        visitor.visit_some(self)
    }

    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        _: &'static str,
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        visitor.visit_newtype_struct(self)
    }

    fn deserialize_enum<V: Visitor<'de>>(
        self,
        _: &'static str,
        _: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        visitor.visit_enum(self.0.into_deserializer())
    }

    serde::forward_to_deserialize_any! {
        char str string bytes byte_buf unit unit_struct seq tuple tuple_struct
        map struct identifier ignored_any
    }
}
