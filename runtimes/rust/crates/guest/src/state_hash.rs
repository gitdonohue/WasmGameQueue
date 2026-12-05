use sha2::{Digest, Sha256};

use crate::types::{ScalarValue, Sha256Digest, StructuredValue, ValueNode};

const VALUE_DOMAIN_PREFIX: &[u8] = b"WGQ-VAL\x01";

/// Canonical state digest of a guest's structured state.
///
/// Byte-identical to the host's `CanonicalHasher::hash_structured_value`, so a host can verify a
/// snapshot's `state_digest` from its `structured_state` alone.
pub fn hash_state(value: &StructuredValue) -> Sha256Digest {
    let mut h = Sha256::new();
    h.update(VALUE_DOMAIN_PREFIX);
    write_structured_value(&mut h, value);
    let bytes = h.finalize();
    let word = |i: usize| u64::from_le_bytes(bytes[i * 8..i * 8 + 8].try_into().unwrap());
    Sha256Digest {
        w0: word(0),
        w1: word(1),
        w2: word(2),
        w3: word(3),
    }
}

fn write_str(h: &mut Sha256, bytes: &[u8]) {
    h.update((bytes.len() as u32).to_le_bytes());
    h.update(bytes);
}

fn write_structured_value(h: &mut Sha256, value: &StructuredValue) {
    h.update((value.nodes.len() as u32).to_le_bytes());
    for node in &value.nodes {
        match node {
            ValueNode::Scalar(scalar) => {
                h.update([0u8]);
                match scalar {
                    ScalarValue::NoneVal => h.update([0u8]),
                    ScalarValue::BoolVal(b) => h.update([1u8, *b as u8]),
                    ScalarValue::S32Val(v) => {
                        h.update([2u8]);
                        h.update(v.to_le_bytes());
                    }
                    ScalarValue::S64Val(v) => {
                        h.update([3u8]);
                        h.update(v.to_le_bytes());
                    }
                    ScalarValue::U32Val(v) => {
                        h.update([4u8]);
                        h.update(v.to_le_bytes());
                    }
                    ScalarValue::U64Val(v) => {
                        h.update([5u8]);
                        h.update(v.to_le_bytes());
                    }
                    ScalarValue::F32Val(v) => {
                        h.update([6u8]);
                        h.update(v.to_bits().to_le_bytes());
                    }
                    ScalarValue::F64Val(v) => {
                        h.update([7u8]);
                        h.update(v.to_bits().to_le_bytes());
                    }
                    ScalarValue::StrVal(s) => {
                        h.update([8u8]);
                        write_str(h, s.as_bytes());
                    }
                    ScalarValue::BytesVal(b) => {
                        h.update([9u8]);
                        write_str(h, b);
                    }
                }
            }
            ValueNode::Sequence(seq) => {
                h.update([1u8]);
                h.update((seq.len() as u32).to_le_bytes());
                for idx in seq {
                    h.update(idx.to_le_bytes());
                }
            }
            ValueNode::Mapping(entries) => {
                h.update([2u8]);
                h.update((entries.len() as u32).to_le_bytes());
                for entry in entries {
                    write_str(h, entry.key.as_bytes());
                    h.update(entry.node_index.to_le_bytes());
                }
            }
            ValueNode::Tagged(tagged) => {
                h.update([3u8]);
                write_str(h, tagged.tag.as_bytes());
                match tagged.payload_index {
                    Some(idx) => {
                        h.update([1u8]);
                        h.update(idx.to_le_bytes());
                    }
                    None => h.update([0u8]),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::hash_state;
    use crate::types::{FieldEntry, ScalarValue, StructuredValue, TaggedEntry, ValueNode};
    use wasm_game_queue_protocol as host;

    #[test]
    fn matches_host_canonical_hasher() {
        let guest = StructuredValue {
            nodes: vec![
                ValueNode::Mapping(vec![
                    FieldEntry { key: "a".into(), node_index: 1 },
                    FieldEntry { key: "b".into(), node_index: 2 },
                ]),
                ValueNode::Sequence(vec![3, 4, 5, 6, 7, 8, 9, 10, 11, 12]),
                ValueNode::Tagged(TaggedEntry { tag: "t".into(), payload_index: Some(13) }),
                ValueNode::Scalar(ScalarValue::NoneVal),
                ValueNode::Scalar(ScalarValue::BoolVal(true)),
                ValueNode::Scalar(ScalarValue::S32Val(-7)),
                ValueNode::Scalar(ScalarValue::S64Val(-9)),
                ValueNode::Scalar(ScalarValue::U32Val(42)),
                ValueNode::Scalar(ScalarValue::U64Val(u64::MAX)),
                ValueNode::Scalar(ScalarValue::F32Val(1.5)),
                ValueNode::Scalar(ScalarValue::F64Val(-2.25)),
                ValueNode::Scalar(ScalarValue::StrVal("héllo".into())),
                ValueNode::Scalar(ScalarValue::BytesVal(vec![1, 2, 3])),
                ValueNode::Tagged(TaggedEntry { tag: "none".into(), payload_index: None }),
            ],
        };

        let host_value = host::StructuredValue {
            nodes: guest.nodes.iter().map(to_host).collect(),
        };
        let expected = host::CanonicalHasher::hash_structured_value(&host_value);
        let actual = hash_state(&guest);
        assert_eq!(
            [actual.w0, actual.w1, actual.w2, actual.w3],
            [expected.w0, expected.w1, expected.w2, expected.w3]
        );
    }

    fn to_host(node: &ValueNode) -> host::ValueNode {
        match node {
            ValueNode::Scalar(s) => host::ValueNode::Scalar(match s {
                ScalarValue::NoneVal => host::ScalarValue::NoneVal,
                ScalarValue::BoolVal(v) => host::ScalarValue::BoolVal(*v),
                ScalarValue::S32Val(v) => host::ScalarValue::S32Val(*v),
                ScalarValue::S64Val(v) => host::ScalarValue::S64Val(*v),
                ScalarValue::U32Val(v) => host::ScalarValue::U32Val(*v),
                ScalarValue::U64Val(v) => host::ScalarValue::U64Val(*v),
                ScalarValue::F32Val(v) => host::ScalarValue::F32Val(v.to_bits()),
                ScalarValue::F64Val(v) => host::ScalarValue::F64Val(v.to_bits()),
                ScalarValue::StrVal(v) => host::ScalarValue::StrVal(v.clone()),
                ScalarValue::BytesVal(v) => host::ScalarValue::BytesVal(v.clone()),
            }),
            ValueNode::Sequence(v) => host::ValueNode::Sequence(v.clone()),
            ValueNode::Mapping(v) => host::ValueNode::Mapping(
                v.iter()
                    .map(|e| host::FieldEntry { key: e.key.clone(), node_index: e.node_index })
                    .collect(),
            ),
            ValueNode::Tagged(t) => host::ValueNode::Tagged(host::TaggedEntry {
                tag: t.tag.clone(),
                payload_index: t.payload_index,
            }),
        }
    }
}