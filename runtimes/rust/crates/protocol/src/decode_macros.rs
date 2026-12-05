//! Declarative helpers for decoding Rust view structs from a [`StructuredValue`] arena.
//!
//! [`StructuredValue`]: crate::StructuredValue

/// Reads one field from a `StructuredValue` node; the key is the field name.
///
/// `kind` is one of `str`, `u32`, `u64`, `s32`, `f64`, `bool`.
#[macro_export]
macro_rules! decode_field {
    ($value:expr, $idx:expr, str, $key:ident) => {
        $value.get_str($idx, stringify!($key)).unwrap_or_default().to_string()
    };
    ($value:expr, $idx:expr, u32, $key:ident) => {
        $value.get_u32($idx, stringify!($key))
    };
    ($value:expr, $idx:expr, u64, $key:ident) => {
        $value.get_u64($idx, stringify!($key))
    };
    ($value:expr, $idx:expr, s32, $key:ident) => {
        $value.get_s32($idx, stringify!($key))
    };
    ($value:expr, $idx:expr, f64, $key:ident) => {
        $value.get_f64($idx, stringify!($key))
    };
    ($value:expr, $idx:expr, bool, $key:ident) => {
        $value.get_bool($idx, stringify!($key))
    };
}

/// Builds a struct whose fields are decoded from node `$idx`, followed by
/// optional `; extra, ...` fields taken from local variables of the same name.
#[macro_export]
macro_rules! decode_struct {
    ($value:expr, $idx:expr, $ty:ident { $($field:ident : $kind:ident),* $(,)? } $(; $($extra:ident),* $(,)?)?) => {
        $ty {
            $($field: $crate::decode_field!($value, $idx, $kind, $field),)*
            $($($extra,)*)?
        }
    };
}
