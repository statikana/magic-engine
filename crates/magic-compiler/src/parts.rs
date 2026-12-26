//! Which parts of the card language a card uses: "EffectOp::grant", "EffectOp::grant.duration",
//! "TokenSpec.tapped". A field counts when it says more than its default. Serde knows every type's
//! name and its fields, so this is a serializer that writes down nothing but those.

use std::collections::BTreeSet;
use std::fmt::Display;

use serde::Serialize;
use serde::ser;

/// Whether something said more than nothing, false, zero or empty.
type Says = bool;

#[derive(Debug)]
pub struct Never(String);
impl Display for Never {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Never {}
impl ser::Error for Never {
    fn custom<T: Display>(m: T) -> Self {
        Never(m.to_string())
    }
}

pub fn used_by<T: Serialize + ?Sized>(what: &T) -> BTreeSet<String> {
    let mut parts = BTreeSet::new();
    // Nothing here fails, and a card that couldn't be written wouldn't get this far.
    let _ = what.serialize(Parts(&mut parts));
    parts
}

struct Parts<'a>(&'a mut BTreeSet<String>);

struct Inside<'a> {
    parts: &'a mut BTreeSet<String>,
    of: String,
    says: Says,
}

impl<'a> Parts<'a> {
    fn inside(self, of: String) -> Inside<'a> {
        Inside {
            parts: self.0,
            of,
            says: false,
        }
    }
}

macro_rules! plain {
    ($($name:ident: $t:ty),*) => {$(
        fn $name(self, v: $t) -> Result<Says, Never> { Ok(v != <$t>::default()) }
    )*};
}

impl<'a> ser::Serializer for Parts<'a> {
    type Ok = Says;
    type Error = Never;
    type SerializeSeq = Inside<'a>;
    type SerializeTuple = Inside<'a>;
    type SerializeTupleStruct = Inside<'a>;
    type SerializeTupleVariant = Inside<'a>;
    type SerializeMap = Inside<'a>;
    type SerializeStruct = Inside<'a>;
    type SerializeStructVariant = Inside<'a>;

    plain!(serialize_bool: bool, serialize_i8: i8, serialize_i16: i16, serialize_i32: i32,
        serialize_i64: i64, serialize_u8: u8, serialize_u16: u16, serialize_u32: u32,
        serialize_u64: u64, serialize_f32: f32, serialize_f64: f64, serialize_char: char);

    fn serialize_str(self, v: &str) -> Result<Says, Never> {
        Ok(!v.is_empty())
    }
    fn serialize_bytes(self, v: &[u8]) -> Result<Says, Never> {
        Ok(!v.is_empty())
    }
    fn serialize_none(self) -> Result<Says, Never> {
        Ok(false)
    }
    fn serialize_some<T: Serialize + ?Sized>(self, v: &T) -> Result<Says, Never> {
        v.serialize(self)?;
        Ok(true)
    }
    fn serialize_unit(self) -> Result<Says, Never> {
        Ok(false)
    }
    fn serialize_unit_struct(self, _: &'static str) -> Result<Says, Never> {
        Ok(true)
    }
    fn serialize_unit_variant(
        self,
        of: &'static str,
        _: u32,
        variant: &'static str,
    ) -> Result<Says, Never> {
        self.0.insert(format!("{of}::{variant}"));
        Ok(true)
    }
    fn serialize_newtype_struct<T: Serialize + ?Sized>(
        self,
        _: &'static str,
        v: &T,
    ) -> Result<Says, Never> {
        v.serialize(self)
    }
    fn serialize_newtype_variant<T: Serialize + ?Sized>(
        self,
        of: &'static str,
        _: u32,
        variant: &'static str,
        v: &T,
    ) -> Result<Says, Never> {
        self.0.insert(format!("{of}::{variant}"));
        v.serialize(self)?;
        Ok(true)
    }
    fn serialize_seq(self, _: Option<usize>) -> Result<Inside<'a>, Never> {
        Ok(self.inside(String::new()))
    }
    fn serialize_tuple(self, _: usize) -> Result<Inside<'a>, Never> {
        Ok(self.inside(String::new()))
    }
    fn serialize_tuple_struct(self, _: &'static str, _: usize) -> Result<Inside<'a>, Never> {
        Ok(self.inside(String::new()))
    }
    fn serialize_tuple_variant(
        self,
        of: &'static str,
        _: u32,
        variant: &'static str,
        _: usize,
    ) -> Result<Inside<'a>, Never> {
        self.0.insert(format!("{of}::{variant}"));
        Ok(self.inside(String::new()))
    }
    fn serialize_map(self, _: Option<usize>) -> Result<Inside<'a>, Never> {
        Ok(self.inside(String::new()))
    }
    fn serialize_struct(self, of: &'static str, _: usize) -> Result<Inside<'a>, Never> {
        Ok(self.inside(of.to_string()))
    }
    fn serialize_struct_variant(
        self,
        of: &'static str,
        _: u32,
        variant: &'static str,
        _: usize,
    ) -> Result<Inside<'a>, Never> {
        let of = format!("{of}::{variant}");
        self.0.insert(of.clone());
        Ok(self.inside(of))
    }
    fn is_human_readable(&self) -> bool {
        false
    }
}

impl Inside<'_> {
    fn item<T: Serialize + ?Sized>(&mut self, v: &T) -> Result<(), Never> {
        v.serialize(Parts(self.parts))?;
        self.says = true;
        Ok(())
    }
    fn field<T: Serialize + ?Sized>(&mut self, name: &str, v: &T) -> Result<(), Never> {
        if v.serialize(Parts(self.parts))? {
            self.parts.insert(format!("{}.{name}", self.of));
            self.says = true;
        }
        Ok(())
    }
}

macro_rules! items {
    ($($trait:ident $f:ident),*) => {$(
        impl ser::$trait for Inside<'_> {
            type Ok = Says;
            type Error = Never;
            fn $f<T: Serialize + ?Sized>(&mut self, v: &T) -> Result<(), Never> { self.item(v) }
            fn end(self) -> Result<Says, Never> { Ok(self.says) }
        }
    )*};
}
items!(SerializeSeq serialize_element, SerializeTuple serialize_element,
    SerializeTupleStruct serialize_field, SerializeTupleVariant serialize_field);

impl ser::SerializeMap for Inside<'_> {
    type Ok = Says;
    type Error = Never;
    fn serialize_key<T: Serialize + ?Sized>(&mut self, _: &T) -> Result<(), Never> {
        Ok(())
    }
    fn serialize_value<T: Serialize + ?Sized>(&mut self, v: &T) -> Result<(), Never> {
        self.item(v)
    }
    fn end(self) -> Result<Says, Never> {
        Ok(self.says)
    }
}
impl ser::SerializeStruct for Inside<'_> {
    type Ok = Says;
    type Error = Never;
    fn serialize_field<T: Serialize + ?Sized>(
        &mut self,
        name: &'static str,
        v: &T,
    ) -> Result<(), Never> {
        self.field(name, v)
    }
    fn end(self) -> Result<Says, Never> {
        Ok(self.says)
    }
}
impl ser::SerializeStructVariant for Inside<'_> {
    type Ok = Says;
    type Error = Never;
    fn serialize_field<T: Serialize + ?Sized>(
        &mut self,
        name: &'static str,
        v: &T,
    ) -> Result<(), Never> {
        self.field(name, v)
    }
    // Which one it is says something by itself.
    fn end(self) -> Result<Says, Never> {
        Ok(true)
    }
}
