use crate::loader::de::ValueDeError;

use serde::de::{DeserializeSeed, Error as _, IntoDeserializer, MapAccess, SeqAccess};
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
    I: Iterator<Item = (usize, &'a Value)>,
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
    I: Iterator<Item = (&'a String, &'a Value)>,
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
        seed.deserialize(key.as_str().into_deserializer()).map(Some)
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
}
