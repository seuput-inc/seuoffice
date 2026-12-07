//! Declarative macros for the generated Word model types.
//!
//! Each macro expands to the exact `FieldKey`, `Serialize`, and `Deserialize`
//! implementations that `tools/docx-diff/model-gen.ts` previously emitted
//! inline, keeping JSON key order, strict/lenient decoding, and wire format
//! byte-for-byte identical.

macro_rules! wire_deref {
    ($name:ident, $field:ident, $target:ty) => {
        impl std::ops::Deref for $name {
            type Target = $target;

            fn deref(&self) -> &$target {
                &self.$field
            }
        }

        impl std::ops::DerefMut for $name {
            fn deref_mut(&mut self) -> &mut $target {
                &mut self.$field
            }
        }
    };
}

macro_rules! wire_keys {
    ($key:ident, $schema:literal, [$($variant:ident => $wire:literal),* $(,)?]) => {
        #[doc = concat!("The keys of `", $schema, "`, in declaration order.")]
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum $key {
            $($variant,)*
        }

        impl FieldKey for $key {
            const NAMES: &'static [&'static str] = &[$($wire),*];

            fn from_name(name: &str) -> Option<Self> {
                match name {
                    $($wire => Some(Self::$variant),)*
                    _ => None,
                }
            }

            fn index(self) -> usize {
                self as usize
            }
        }

        const _: () = assert!($key::NAMES.len() <= wire::MAX_KEYS);
    };
}

macro_rules! wire_enum {
    (
        $name:ident, $schema:literal, {
            $($variant:ident => $wire:literal),* $(,)?
        }
    ) => {
        #[doc = concat!(
            "`",
            $schema,
            "`. `Unlisted` is a string the type does not name: the ",
            "TypeScript keeps whatever an attribute held, so a reading in ",
            "`jscompat::reading_leniently` keeps it too; a strict reading refuses it."
        )]
        #[derive(Debug, Clone, PartialEq, Eq, Hash)]
        pub enum $name {
            $($variant,)*
            Unlisted(std::sync::Arc<String>),
        }

        impl $name {
            /// The string the TypeScript holds.
            pub fn as_str(&self) -> &str {
                match self {
                    $(Self::$variant => $wire,)*
                    Self::Unlisted(text) => text,
                }
            }
        }

        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.serialize_str(self.as_str())
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                wire::string_enum(deserializer, $schema, Self::Unlisted, |text| match text {
                    $($wire => Some(Self::$variant),)*
                    _ => None,
                })
            }
        }
    };
}

macro_rules! wire_field_ty {
    (opt, $ty:ty) => { Option<$ty> };
    (opt_raw, $ty:ty) => { Option<$ty> };
    (req, $ty:ty) => { $ty };
    (req_def, $ty:ty) => { $ty };
    (req_num, $ty:ty) => { $ty };
    (req_opt, $ty:ty) => { $ty };
}

macro_rules! wire_ser_field {
    (opt, $map:expr, $key:literal, $val:expr) => {
        if let Some(value) = $val {
            $map.serialize_entry($key, value)?;
        }
    };
    (opt_raw, $map:expr, $key:literal, $val:expr) => {
        if let Some(value) = $val {
            $map.serialize_entry($key, value)?;
        }
    };
    (req, $map:expr, $key:literal, $val:expr) => {
        $map.serialize_entry($key, $val)?;
    };
    (req_def, $map:expr, $key:literal, $val:expr) => {
        $map.serialize_entry($key, $val)?;
    };
    (req_num, $map:expr, $key:literal, $val:expr) => {
        $map.serialize_entry($key, $val)?;
    };
    (req_opt, $map:expr, $key:literal, $val:expr) => {
        $map.serialize_entry($key, $val)?;
    };
}

macro_rules! wire_de_field {
    (opt, $map:expr, $ty:ty) => {
        $map.next_value::<wire::OrAbsent<$ty>>()?.0
    };
    (opt_raw, $map:expr, $ty:ty) => {
        Some($map.next_value::<$ty>()?)
    };
    (req, $map:expr, $ty:ty) => {
        $map.next_value::<wire::OrAbsent<$ty>>()?.0
    };
    (req_def, $map:expr, $ty:ty) => {
        $map.next_value::<wire::OrAbsent<$ty>>()?.0
    };
    (req_num, $map:expr, $ty:ty) => {
        Some($map.next_value::<$ty>()?)
    };
    (req_opt, $map:expr, $ty:ty) => {
        Some($map.next_value::<$ty>()?)
    };
}

macro_rules! wire_finish_field {
    (opt, $val:expr, $key:literal, $err:ty) => {
        $val
    };
    (opt_raw, $val:expr, $key:literal, $err:ty) => {
        $val
    };
    (req, $val:expr, $key:literal, $err:ty) => {
        $val.ok_or_else(|| <$err>::missing_field($key))?
    };
    (req_def, $val:expr, $key:literal, $err:ty) => {
        $val.map_or_else(|| wire::absent($key).map(|()| Default::default()), Ok)?
    };
    (req_num, $val:expr, $key:literal, $err:ty) => {
        $val.map_or_else(|| wire::absent($key).map(|()| JsNum(f64::NAN)), Ok)?
    };
    (req_opt, $val:expr, $key:literal, $err:ty) => {
        $val.map_or_else(|| wire::absent($key).map(|()| None), Ok)?
    };
}

macro_rules! wire_struct {
    (
        $(#[$meta:meta])*
        pub struct $name:ident / $key:ident ($schema:literal) {
            $($kind:ident $field:ident / $variant:ident ($wire:literal): $ty:ty),* $(,)?
        }
    ) => {
        #[doc = concat!("`", $schema, "`")]
        $(#[$meta])*
        pub struct $name {
            $(pub $field: wire_field_ty!($kind, $ty),)*
        }

        wire_keys!($key, $schema, [$($variant => $wire),*]);

        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                let mut map = serializer.serialize_map(None)?;
                $(wire_ser_field!($kind, map, $wire, &self.$field);)*
                map.end()
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                struct Fields;
                impl<'de> Visitor<'de> for Fields {
                    type Value = $name;

                    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
                        formatter.write_str(concat!("an object: ", $schema))
                    }

                    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<$name, A::Error> {
                        let mut seen = Seen::default();
                        $(let mut $field = None;)*
                        while let Some(Key(key)) = map.next_key::<Key<$key>>()? {
                            let Some(key) = key else {
                                map.next_value::<serde::de::IgnoredAny>()?;
                                continue;
                            };
                            if !seen.insert(key.index()) {
                                return Err(A::Error::duplicate_field(key.name()));
                            }
                            match key {
                                $($key::$variant => $field = wire_de_field!($kind, map, $ty),)*
                            }
                        }
                        Ok($name {
                            $($field: wire_finish_field!($kind, $field, $wire, A::Error),)*
                        })
                    }
                }
                deserializer.deserialize_map(Fields)
            }
        }
    };
}

macro_rules! wire_de_slot {
    (opt, $map:expr, $slot:expr, $ty:ty) => {
        if let Some(value) = $map.next_value::<wire::OrAbsent<$ty>>()?.0 {
            $slot.set(value);
        }
    };
    (req, $map:expr, $slot:expr, $ty:ty) => {
        if let Some(value) = $map.next_value::<wire::OrAbsent<$ty>>()?.0 {
            $slot.set(value);
        }
    };
    (opt_raw, $map:expr, $slot:expr, $ty:ty) => {
        $slot.set($map.next_value::<$ty>()?)
    };
    (req_raw, $map:expr, $slot:expr, $ty:ty) => {
        $slot.set($map.next_value::<$ty>()?)
    };
}

macro_rules! wire_check_slot {
    (opt, $slot:expr, $key:literal, $err:ty) => {};
    (opt_raw, $slot:expr, $key:literal, $err:ty) => {};
    (req, $slot:expr, $key:literal, $err:ty) => {
        if !$slot.has_key() && !jscompat::lenient() {
            return Err(<$err>::missing_field($key));
        }
    };
    (req_raw, $slot:expr, $key:literal, $err:ty) => {
        if !$slot.has_key() && !jscompat::lenient() {
            return Err(<$err>::missing_field($key));
        }
    };
}

macro_rules! wire_js_object {
    (
        pub struct $name:ident / $key:ident ($schema:literal) {
            $($kind:ident $field:ident / $variant:ident ($wire:literal): $ty:ty),* $(,)?
        }
    ) => {
        jscompat::js_object! {
            #[doc = concat!("`", $schema, "`: the keys go out in the order they were set")]
            #[derive(Debug, Clone, PartialEq)]
            pub struct $name {
                $(pub $field: $ty,)*
            }
        }

        wire_keys!($key, $schema, [$($variant => $wire),*]);

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                struct Fields;
                impl<'de> Visitor<'de> for Fields {
                    type Value = $name;

                    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
                        formatter.write_str(concat!("an object: ", $schema))
                    }

                    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<$name, A::Error> {
                        let mut seen = Seen::default();
                        let mut b_0 = $name::default();
                        while let Some(Key(key)) = map.next_key::<Key<$key>>()? {
                            let Some(key) = key else {
                                map.next_value::<serde::de::IgnoredAny>()?;
                                continue;
                            };
                            if !seen.insert(key.index()) {
                                return Err(A::Error::duplicate_field(key.name()));
                            }
                            match key {
                                $($key::$variant => wire_de_slot!($kind, map, b_0.$field, $ty),)*
                            }
                        }
                        $(wire_check_slot!($kind, b_0.$field, $wire, A::Error);)*
                        Ok(b_0)
                    }
                }
                deserializer.deserialize_map(Fields)
            }
        }
    };
}
