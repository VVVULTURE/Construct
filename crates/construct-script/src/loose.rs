//! Reads the values of a script into the model's own types. A number is taken where the model
//! has text, as every size in it is an expression: `10` and `"10"` are the same size.

use serde::de::{DeserializeOwned, DeserializeSeed, Deserializer, EnumAccess, Error as _, IntoDeserializer, VariantAccess, Visitor, value::MapDeserializer, value::SeqDeserializer};
use serde_json::{Error, Value};

pub fn read<T: DeserializeOwned>(v: Value) -> Result<T, String> {
    T::deserialize(Loose(v)).map_err(|e| e.to_string())
}

struct Loose(Value);

impl<'de> IntoDeserializer<'de, Error> for Loose {
    type Deserializer = Self;
    fn into_deserializer(self) -> Self {
        self
    }
}

impl<'de> Deserializer<'de> for Loose {
    type Error = Error;

    fn deserialize_any<V: Visitor<'de>>(self, v: V) -> Result<V::Value, Error> {
        match self.0 {
            Value::Array(a) => {
                let mut seq = SeqDeserializer::new(a.into_iter().map(Loose));
                let out = v.visit_seq(&mut seq)?;
                seq.end()?;
                Ok(out)
            }
            Value::Object(o) => {
                let mut map = MapDeserializer::new(o.into_iter().map(|(k, x)| (k, Loose(x))));
                let out = v.visit_map(&mut map)?;
                map.end()?;
                Ok(out)
            }
            plain => plain.deserialize_any(v),
        }
    }
    fn deserialize_str<V: Visitor<'de>>(self, v: V) -> Result<V::Value, Error> {
        self.deserialize_string(v)
    }
    fn deserialize_string<V: Visitor<'de>>(self, v: V) -> Result<V::Value, Error> {
        match self.0 {
            Value::Number(n) => v.visit_string(n.as_f64().filter(|_| n.is_f64()).map_or_else(|| n.to_string(), |f| f.to_string())),
            x => Loose(x).deserialize_any(v),
        }
    }
    fn deserialize_option<V: Visitor<'de>>(self, v: V) -> Result<V::Value, Error> {
        if self.0.is_null() { v.visit_none() } else { v.visit_some(self) }
    }
    fn deserialize_newtype_struct<V: Visitor<'de>>(self, _: &'static str, v: V) -> Result<V::Value, Error> {
        v.visit_newtype_struct(self)
    }
    fn deserialize_enum<V: Visitor<'de>>(self, _: &'static str, _: &'static [&'static str], v: V) -> Result<V::Value, Error> {
        match self.0 {
            Value::String(s) => v.visit_enum(One(s, None)),
            Value::Object(o) if o.len() == 1 => {
                let (k, x) = o.into_iter().next().unwrap_or_default();
                v.visit_enum(One(k, Some(x)))
            }
            _ => Err(Error::custom("expected a name, or a map with one name and what belongs to it")),
        }
    }
    serde::forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char bytes byte_buf unit unit_struct
        seq tuple tuple_struct map struct identifier ignored_any
    }
}

/// A choice and what belongs to it.
struct One(String, Option<Value>);

impl<'de> EnumAccess<'de> for One {
    type Error = Error;
    type Variant = Rest;
    fn variant_seed<S: DeserializeSeed<'de>>(self, seed: S) -> Result<(S::Value, Rest), Error> {
        let name: serde::de::value::StringDeserializer<Error> = self.0.into_deserializer();
        Ok((seed.deserialize(name)?, Rest(self.1)))
    }
}

struct Rest(Option<Value>);

impl<'de> VariantAccess<'de> for Rest {
    type Error = Error;
    fn unit_variant(self) -> Result<(), Error> {
        match self.0 {
            None | Some(Value::Null) => Ok(()),
            Some(_) => Err(Error::custom("nothing belongs to this name")),
        }
    }
    fn newtype_variant_seed<S: DeserializeSeed<'de>>(self, seed: S) -> Result<S::Value, Error> {
        seed.deserialize(Loose(self.0.ok_or_else(|| Error::custom("something belongs to this name"))?))
    }
    fn tuple_variant<V: Visitor<'de>>(self, _: usize, v: V) -> Result<V::Value, Error> {
        match self.0 {
            Some(x @ Value::Array(_)) => Loose(x).deserialize_any(v),
            _ => Err(Error::custom("a list belongs to this name")),
        }
    }
    fn struct_variant<V: Visitor<'de>>(self, _: &'static [&'static str], v: V) -> Result<V::Value, Error> {
        match self.0 {
            Some(x @ Value::Object(_)) => Loose(x).deserialize_any(v),
            None => Loose(Value::Object(Default::default())).deserialize_any(v),
            _ => Err(Error::custom("a map belongs to this name")),
        }
    }
}
