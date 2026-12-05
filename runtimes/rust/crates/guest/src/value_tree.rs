use crate::canonicalize_f64;
use crate::types::{FieldEntry, ScalarValue, StructuredValue, ValueNode};

/// Canonical pre-order StructuredValue tree builder (sorts map keys in UTF-8 order).
pub enum VTree {
    Bool(bool),
    S32(i32),
    S64(i64),
    U32(u32),
    U64(u64),
    F64(f64),
    Str(String),
    Seq(Vec<VTree>),
    Map(Vec<(String, VTree)>),
}

impl VTree {
    pub fn map(entries: Vec<(&str, VTree)>) -> Self {
        let mut owned: Vec<(String, VTree)> = entries
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect();
        owned.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
        VTree::Map(owned)
    }

    pub fn into_structured_value(self) -> StructuredValue {
        let mut nodes = Vec::new();
        self.emit(&mut nodes);
        StructuredValue { nodes }
    }

    fn emit(self, out: &mut Vec<ValueNode>) -> u32 {
        let idx = out.len() as u32;
        out.push(ValueNode::Scalar(ScalarValue::NoneVal));
        match self {
            VTree::Bool(b) => out[idx as usize] = ValueNode::Scalar(ScalarValue::BoolVal(b)),
            VTree::S32(v) => out[idx as usize] = ValueNode::Scalar(ScalarValue::S32Val(v)),
            VTree::S64(v) => out[idx as usize] = ValueNode::Scalar(ScalarValue::S64Val(v)),
            VTree::U32(v) => out[idx as usize] = ValueNode::Scalar(ScalarValue::U32Val(v)),
            VTree::U64(v) => out[idx as usize] = ValueNode::Scalar(ScalarValue::U64Val(v)),
            VTree::F64(v) => {
                out[idx as usize] = ValueNode::Scalar(ScalarValue::F64Val(canonicalize_f64(v)))
            }
            VTree::Str(s) => out[idx as usize] = ValueNode::Scalar(ScalarValue::StrVal(s)),
            VTree::Seq(items) => {
                let mut children = Vec::with_capacity(items.len());
                for item in items {
                    children.push(item.emit(out));
                }
                out[idx as usize] = ValueNode::Sequence(children);
            }
            VTree::Map(mut entries) => {
                entries.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
                let mut fields = Vec::with_capacity(entries.len());
                for (k, v) in entries {
                    let child_idx = v.emit(out);
                    fields.push(FieldEntry {
                        key: k,
                        node_index: child_idx,
                    });
                }
                out[idx as usize] = ValueNode::Mapping(fields);
            }
        }
        idx
    }
}

/// Helper readers over StructuredValue arenas.
pub struct ArenaView<'a>(pub &'a StructuredValue);

impl<'a> ArenaView<'a> {
    pub fn get_field(&self, map_idx: u32, key: &str) -> Option<u32> {
        let node = self.0.nodes.get(map_idx as usize)?;
        if let ValueNode::Mapping(entries) = node {
            entries
                .binary_search_by(|e| e.key.as_bytes().cmp(key.as_bytes()))
                .ok()
                .map(|pos| entries[pos].node_index)
        } else {
            None
        }
    }

    pub fn str_at(&self, idx: u32) -> Option<&'a str> {
        match self.0.nodes.get(idx as usize)? {
            ValueNode::Scalar(ScalarValue::StrVal(s)) => Some(s.as_str()),
            _ => None,
        }
    }

    pub fn u32_at(&self, idx: u32) -> Option<u32> {
        match self.0.nodes.get(idx as usize)? {
            ValueNode::Scalar(ScalarValue::U32Val(v)) => Some(*v),
            ValueNode::Scalar(ScalarValue::S32Val(v)) if *v >= 0 => Some(*v as u32),
            ValueNode::Scalar(ScalarValue::U64Val(v)) => u32::try_from(*v).ok(),
            _ => None,
        }
    }

    pub fn u64_at(&self, idx: u32) -> Option<u64> {
        match self.0.nodes.get(idx as usize)? {
            ValueNode::Scalar(ScalarValue::U64Val(v)) => Some(*v),
            ValueNode::Scalar(ScalarValue::U32Val(v)) => Some(*v as u64),
            ValueNode::Scalar(ScalarValue::S64Val(v)) if *v >= 0 => Some(*v as u64),
            _ => None,
        }
    }

    pub fn s32_at(&self, idx: u32) -> Option<i32> {
        match self.0.nodes.get(idx as usize)? {
            ValueNode::Scalar(ScalarValue::S32Val(v)) => Some(*v),
            _ => None,
        }
    }

    pub fn s64_at(&self, idx: u32) -> Option<i64> {
        match self.0.nodes.get(idx as usize)? {
            ValueNode::Scalar(ScalarValue::S64Val(v)) => Some(*v),
            ValueNode::Scalar(ScalarValue::S32Val(v)) => Some(*v as i64),
            _ => None,
        }
    }

    pub fn f64_at(&self, idx: u32) -> Option<f64> {
        match self.0.nodes.get(idx as usize)? {
            ValueNode::Scalar(ScalarValue::F64Val(v)) => Some(canonicalize_f64(*v)),
            ValueNode::Scalar(ScalarValue::F32Val(v)) => Some(canonicalize_f64(*v as f64)),
            _ => None,
        }
    }

    pub fn bool_at(&self, idx: u32) -> Option<bool> {
        match self.0.nodes.get(idx as usize)? {
            ValueNode::Scalar(ScalarValue::BoolVal(b)) => Some(*b),
            _ => None,
        }
    }

    pub fn seq_at(&self, idx: u32) -> Option<&'a [u32]> {
        match self.0.nodes.get(idx as usize)? {
            ValueNode::Sequence(items) => Some(items.as_slice()),
            _ => None,
        }
    }
}

pub fn empty_value() -> StructuredValue {
    StructuredValue { nodes: Vec::new() }
}
