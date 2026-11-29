use thiserror::Error;

pub const CANONICAL_QUIET_NAN_F32_BITS: u32 = 0x7fc0_0000;
pub const CANONICAL_QUIET_NAN_F64_BITS: u64 = 0x7ff8_0000_0000_0000;

pub fn canonicalize_f32_bits(value: f32) -> u32 {
    if value.is_nan() {
        CANONICAL_QUIET_NAN_F32_BITS
    } else {
        value.to_bits()
    }
}

pub fn canonicalize_f64_bits(value: f64) -> u64 {
    if value.is_nan() {
        CANONICAL_QUIET_NAN_F64_BITS
    } else {
        value.to_bits()
    }
}

pub fn canonicalize_f32(value: f32) -> f32 {
    f32::from_bits(canonicalize_f32_bits(value))
}

pub fn canonicalize_f64(value: f64) -> f64 {
    f64::from_bits(canonicalize_f64_bits(value))
}

/// Primitive scalar value matching WIT `variant scalar-value`.
/// Floating-point NaNs are canonicalized to IEEE-754 positive quiet NaN bits.
#[derive(Clone, Debug)]
pub enum ScalarValue {
    NoneVal,
    BoolVal(bool),
    S32Val(i32),
    S64Val(i64),
    U32Val(u32),
    U64Val(u64),
    F32Val(u32),
    F64Val(u64),
    StrVal(String),
    BytesVal(Vec<u8>),
}

impl ScalarValue {
    pub fn f32(v: f32) -> Self {
        Self::F32Val(canonicalize_f32_bits(v))
    }

    pub fn f64(v: f64) -> Self {
        Self::F64Val(canonicalize_f64_bits(v))
    }

    pub fn as_f32(&self) -> Option<f32> {
        match self {
            Self::F32Val(bits) => Some(f32::from_bits(*bits)),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::F64Val(bits) => Some(f64::from_bits(*bits)),
            _ => None,
        }
    }
}

impl PartialEq for ScalarValue {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::NoneVal, Self::NoneVal) => true,
            (Self::BoolVal(a), Self::BoolVal(b)) => a == b,
            (Self::S32Val(a), Self::S32Val(b)) => a == b,
            (Self::S64Val(a), Self::S64Val(b)) => a == b,
            (Self::U32Val(a), Self::U32Val(b)) => a == b,
            (Self::U64Val(a), Self::U64Val(b)) => a == b,
            (Self::F32Val(a), Self::F32Val(b)) => a == b,
            (Self::F64Val(a), Self::F64Val(b)) => a == b,
            (Self::StrVal(a), Self::StrVal(b)) => a == b,
            (Self::BytesVal(a), Self::BytesVal(b)) => a == b,
            _ => false,
        }
    }
}

impl Eq for ScalarValue {}

/// Key-value field inside a mapping node matching WIT `record field-entry`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldEntry {
    pub key: String,
    pub node_index: u32,
}

/// Tagged union entry matching WIT `record tagged-entry`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaggedEntry {
    pub tag: String,
    pub payload_index: Option<u32>,
}

/// A single node in a flat, acyclic structured value arena matching WIT `variant value-node`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ValueNode {
    Scalar(ScalarValue),
    Sequence(Vec<u32>),
    Mapping(Vec<FieldEntry>),
    Tagged(TaggedEntry),
}

#[derive(Debug, Error)]
#[error("{0}")]
pub struct StructuredValueValidationError(pub String);

/// A structured value tree laid out as a contiguous forward-indexed node arena (root at `nodes[0]`),
/// matching WIT `record structured-value { nodes: list<value-node> }`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StructuredValue {
    pub nodes: Vec<ValueNode>,
}

impl StructuredValue {
    pub fn empty() -> Self {
        Self { nodes: Vec::new() }
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    pub fn from_scalar(scalar: ScalarValue) -> Self {
        Self {
            nodes: vec![ValueNode::Scalar(scalar)],
        }
    }

    pub fn new_validated(
        nodes: Vec<ValueNode>,
        max_arena_nodes: u32,
    ) -> Result<Self, StructuredValueValidationError> {
        let value = Self { nodes };
        value.validate_canonical(max_arena_nodes)?;
        Ok(value)
    }

    /// Validates all canonical invariants required by `docs/architecture.md` §4.2:
    /// node count cap, forward topological ordering (`child > parent`), strict tree reachability
    /// (every non-root node referenced exactly once), and strictly sorted unique UTF-8 map keys.
    pub fn validate_canonical(
        &self,
        max_arena_nodes: u32,
    ) -> Result<(), StructuredValueValidationError> {
        if self.nodes.is_empty() {
            return Ok(());
        }

        if self.nodes.len() > max_arena_nodes as usize {
            return Err(StructuredValueValidationError(format!(
                "StructuredValue node count {} exceeds maximum {max_arena_nodes}.",
                self.nodes.len()
            )));
        }

        let mut ref_counts = vec![0u32; self.nodes.len()];
        ref_counts[0] = 1;

        for (i, node) in self.nodes.iter().enumerate() {
            let parent_idx = i as u32;
            match node {
                ValueNode::Scalar(_) => {}
                ValueNode::Sequence(children) => {
                    for &child in children {
                        record_child_ref(parent_idx, child, &mut ref_counts)?;
                    }
                }
                ValueNode::Mapping(entries) => {
                    for (k, entry) in entries.iter().enumerate() {
                        if k > 0 && entries[k - 1].key.as_bytes() >= entry.key.as_bytes() {
                            return Err(StructuredValueValidationError(format!(
                                "Mapping keys at node {i} must be strictly sorted and unique in UTF-8 order ('{}' vs '{}').",
                                entries[k - 1].key, entry.key
                            )));
                        }
                        record_child_ref(parent_idx, entry.node_index, &mut ref_counts)?;
                    }
                }
                ValueNode::Tagged(tagged) => {
                    if let Some(payload_idx) = tagged.payload_index {
                        record_child_ref(parent_idx, payload_idx, &mut ref_counts)?;
                    }
                }
            }
        }

        for (i, &count) in ref_counts.iter().enumerate() {
            if count != 1 {
                return Err(StructuredValueValidationError(format!(
                    "Canonical tree violation at node {i}: expected reference count 1, actual {count}."
                )));
            }
        }

        Ok(())
    }

    // Convenience arena readers (root at node 0)

    pub fn get_field(&self, map_idx: u32, key: &str) -> Option<u32> {
        match self.nodes.get(map_idx as usize)? {
            ValueNode::Mapping(entries) => entries
                .binary_search_by(|e| e.key.as_bytes().cmp(key.as_bytes()))
                .ok()
                .map(|pos| entries[pos].node_index),
            _ => None,
        }
    }

    pub fn str_at(&self, idx: u32) -> Option<&str> {
        match self.nodes.get(idx as usize)? {
            ValueNode::Scalar(ScalarValue::StrVal(s)) => Some(s.as_str()),
            _ => None,
        }
    }

    pub fn bool_at(&self, idx: u32) -> Option<bool> {
        match self.nodes.get(idx as usize)? {
            ValueNode::Scalar(ScalarValue::BoolVal(b)) => Some(*b),
            _ => None,
        }
    }

    pub fn s32_at(&self, idx: u32) -> Option<i32> {
        match self.nodes.get(idx as usize)? {
            ValueNode::Scalar(ScalarValue::S32Val(v)) => Some(*v),
            _ => None,
        }
    }

    pub fn s64_at(&self, idx: u32) -> Option<i64> {
        match self.nodes.get(idx as usize)? {
            ValueNode::Scalar(ScalarValue::S64Val(v)) => Some(*v),
            _ => None,
        }
    }

    pub fn u32_at(&self, idx: u32) -> Option<u32> {
        match self.nodes.get(idx as usize)? {
            ValueNode::Scalar(ScalarValue::U32Val(v)) => Some(*v),
            _ => None,
        }
    }

    pub fn u64_at(&self, idx: u32) -> Option<u64> {
        match self.nodes.get(idx as usize)? {
            ValueNode::Scalar(ScalarValue::U64Val(v)) => Some(*v),
            _ => None,
        }
    }

    pub fn f64_at(&self, idx: u32) -> Option<f64> {
        match self.nodes.get(idx as usize)? {
            ValueNode::Scalar(ScalarValue::F64Val(bits)) => Some(f64::from_bits(*bits)),
            _ => None,
        }
    }

    pub fn seq_at(&self, idx: u32) -> Option<&[u32]> {
        match self.nodes.get(idx as usize)? {
            ValueNode::Sequence(items) => Some(items.as_slice()),
            _ => None,
        }
    }

    pub fn get_str(&self, map_idx: u32, key: &str) -> Option<&str> {
        self.get_field(map_idx, key).and_then(|i| self.str_at(i))
    }

    pub fn get_bool(&self, map_idx: u32, key: &str) -> bool {
        self.get_field(map_idx, key)
            .and_then(|i| self.bool_at(i))
            .unwrap_or(false)
    }

    pub fn get_s32(&self, map_idx: u32, key: &str) -> i32 {
        self.get_field(map_idx, key)
            .and_then(|i| self.s32_at(i))
            .unwrap_or(0)
    }

    pub fn get_u32(&self, map_idx: u32, key: &str) -> u32 {
        self.get_field(map_idx, key)
            .and_then(|i| self.u32_at(i))
            .unwrap_or(0)
    }

    pub fn get_u64(&self, map_idx: u32, key: &str) -> u64 {
        self.get_field(map_idx, key)
            .and_then(|i| self.u64_at(i))
            .unwrap_or(0)
    }

    pub fn get_f64(&self, map_idx: u32, key: &str) -> f64 {
        self.get_field(map_idx, key)
            .and_then(|i| self.f64_at(i))
            .unwrap_or(0.0)
    }
}

fn record_child_ref(
    parent_idx: u32,
    child_idx: u32,
    ref_counts: &mut [u32],
) -> Result<(), StructuredValueValidationError> {
    if child_idx <= parent_idx {
        return Err(StructuredValueValidationError(format!(
            "Topological order violation: node {parent_idx} references child {child_idx} (must satisfy child > parent)."
        )));
    }
    if child_idx as usize >= ref_counts.len() {
        return Err(StructuredValueValidationError(format!(
            "Out-of-bounds child reference: node {parent_idx} references child {child_idx} (arena length {}).",
            ref_counts.len()
        )));
    }
    ref_counts[child_idx as usize] += 1;
    if ref_counts[child_idx as usize] > 1 {
        return Err(StructuredValueValidationError(format!(
            "Aliasing violation: node {child_idx} is referenced multiple times."
        )));
    }
    Ok(())
}

/// Ergonomic builder that constructs a canonical forward-indexed `StructuredValue`
/// with map keys automatically sorted in UTF-8 byte order.
#[derive(Clone, Debug)]
pub enum ValueTree {
    Scalar(ScalarValue),
    Sequence(Vec<ValueTree>),
    Mapping(Vec<(String, ValueTree)>),
    Tagged(String, Option<Box<ValueTree>>),
}

impl ValueTree {
    pub fn none() -> Self {
        Self::Scalar(ScalarValue::NoneVal)
    }
    pub fn bool(v: bool) -> Self {
        Self::Scalar(ScalarValue::BoolVal(v))
    }
    pub fn s32(v: i32) -> Self {
        Self::Scalar(ScalarValue::S32Val(v))
    }
    pub fn s64(v: i64) -> Self {
        Self::Scalar(ScalarValue::S64Val(v))
    }
    pub fn u32(v: u32) -> Self {
        Self::Scalar(ScalarValue::U32Val(v))
    }
    pub fn u64(v: u64) -> Self {
        Self::Scalar(ScalarValue::U64Val(v))
    }
    pub fn f32(v: f32) -> Self {
        Self::Scalar(ScalarValue::f32(v))
    }
    pub fn f64(v: f64) -> Self {
        Self::Scalar(ScalarValue::f64(v))
    }
    pub fn str(v: impl Into<String>) -> Self {
        Self::Scalar(ScalarValue::StrVal(v.into()))
    }
    pub fn bytes(v: impl Into<Vec<u8>>) -> Self {
        Self::Scalar(ScalarValue::BytesVal(v.into()))
    }
    pub fn seq(items: Vec<ValueTree>) -> Self {
        Self::Sequence(items)
    }
    pub fn map(entries: Vec<(&str, ValueTree)>) -> Self {
        let mut owned: Vec<(String, ValueTree)> = entries
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect();
        owned.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
        Self::Mapping(owned)
    }
    pub fn tagged(tag: impl Into<String>, payload: Option<ValueTree>) -> Self {
        Self::Tagged(tag.into(), payload.map(Box::new))
    }

    pub fn build(self) -> StructuredValue {
        let mut nodes = Vec::new();
        self.emit(&mut nodes);
        let value = StructuredValue { nodes };
        value
            .validate_canonical(65_536)
            .expect("ValueTree must always build canonical StructuredValue");
        value
    }

    fn emit(self, out: &mut Vec<ValueNode>) -> u32 {
        let idx = out.len() as u32;
        out.push(ValueNode::Scalar(ScalarValue::NoneVal));
        match self {
            ValueTree::Scalar(s) => out[idx as usize] = ValueNode::Scalar(s),
            ValueTree::Sequence(items) => {
                let mut child_indices = Vec::with_capacity(items.len());
                for item in items {
                    child_indices.push(item.emit(out));
                }
                out[idx as usize] = ValueNode::Sequence(child_indices);
            }
            ValueTree::Mapping(mut entries) => {
                entries.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
                let mut fields = Vec::with_capacity(entries.len());
                for (key, val) in entries {
                    let child_idx = val.emit(out);
                    fields.push(FieldEntry {
                        key,
                        node_index: child_idx,
                    });
                }
                out[idx as usize] = ValueNode::Mapping(fields);
            }
            ValueTree::Tagged(tag, payload) => {
                let payload_index = payload.map(|p| p.emit(out));
                out[idx as usize] = ValueNode::Tagged(TaggedEntry { tag, payload_index });
            }
        }
        idx
    }
}
