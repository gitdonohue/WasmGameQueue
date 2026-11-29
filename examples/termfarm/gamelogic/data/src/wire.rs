use sha2::{Digest, Sha256};

const VALUE_DOMAIN_PREFIX: &[u8] = b"WGQ-VAL\x01";
const CANONICAL_NAN_F32_BITS: u32 = 0x7fc0_0000;
const CANONICAL_NAN_F64_BITS: u64 = 0x7ff8_0000_0000_0000;

/// ValueNodeKind discriminants matching `WasmGameQueue.Protocol.ValueNodeKind`.
const NODE_KIND_SCALAR: u8 = 0;
const NODE_KIND_SEQUENCE: u8 = 1;
const NODE_KIND_MAPPING: u8 = 2;
const NODE_KIND_TAGGED: u8 = 3;

/// ScalarKind discriminants matching `WasmGameQueue.Protocol.ScalarKind`.
const SCALAR_NONE: u8 = 0;
const SCALAR_BOOL: u8 = 1;
const SCALAR_S32: u8 = 2;
const SCALAR_S64: u8 = 3;
const SCALAR_U32: u8 = 4;
const SCALAR_U64: u8 = 5;
const SCALAR_F32: u8 = 6;
const SCALAR_F64: u8 = 7;
const SCALAR_STR: u8 = 8;
const SCALAR_BYTES: u8 = 9;

#[derive(Clone, Debug)]
pub enum Scalar {
    None,
    Bool(bool),
    S32(i32),
    S64(i64),
    U32(u32),
    U64(u64),
    F32(f32),
    F64(f64),
    Str(String),
    Bytes(Vec<u8>),
}

#[derive(Clone, Debug)]
pub enum WireNode {
    Scalar(Scalar),
    Sequence(Vec<u32>),
    Mapping(Vec<(String, u32)>),
    Tagged(String, Option<u32>),
}

/// Canonical pre-order `StructuredValue` builder (automatically sorts mapping keys in UTF-8 order
/// and lays out children in strict forward topological order `child > parent`).
#[derive(Clone, Debug)]
pub enum ValueTree {
    None,
    Bool(bool),
    S32(i32),
    S64(i64),
    U32(u32),
    U64(u64),
    F32(f32),
    F64(f64),
    Str(String),
    Bytes(Vec<u8>),
    Seq(Vec<ValueTree>),
    Map(Vec<(String, ValueTree)>),
    Tagged(String, Option<Box<ValueTree>>),
}

impl ValueTree {
    pub fn str(s: impl Into<String>) -> Self {
        Self::Str(s.into())
    }

    pub fn map(entries: Vec<(&str, ValueTree)>) -> Self {
        let mut owned: Vec<(String, ValueTree)> = entries
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect();
        owned.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
        Self::Map(owned)
    }

    pub fn build_arena(self) -> Vec<WireNode> {
        let mut nodes = Vec::new();
        self.emit(&mut nodes);
        nodes
    }

    fn emit(self, out: &mut Vec<WireNode>) -> u32 {
        let idx = out.len() as u32;
        out.push(WireNode::Scalar(Scalar::None));

        match self {
            ValueTree::None => out[idx as usize] = WireNode::Scalar(Scalar::None),
            ValueTree::Bool(b) => out[idx as usize] = WireNode::Scalar(Scalar::Bool(b)),
            ValueTree::S32(v) => out[idx as usize] = WireNode::Scalar(Scalar::S32(v)),
            ValueTree::S64(v) => out[idx as usize] = WireNode::Scalar(Scalar::S64(v)),
            ValueTree::U32(v) => out[idx as usize] = WireNode::Scalar(Scalar::U32(v)),
            ValueTree::U64(v) => out[idx as usize] = WireNode::Scalar(Scalar::U64(v)),
            ValueTree::F32(v) => out[idx as usize] = WireNode::Scalar(Scalar::F32(v)),
            ValueTree::F64(v) => out[idx as usize] = WireNode::Scalar(Scalar::F64(v)),
            ValueTree::Str(s) => out[idx as usize] = WireNode::Scalar(Scalar::Str(s)),
            ValueTree::Bytes(b) => out[idx as usize] = WireNode::Scalar(Scalar::Bytes(b)),
            ValueTree::Seq(items) => {
                let mut child_indices = Vec::with_capacity(items.len());
                for item in items {
                    child_indices.push(item.emit(out));
                }
                out[idx as usize] = WireNode::Sequence(child_indices);
            }
            ValueTree::Map(mut entries) => {
                entries.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
                // Verify strictly unique keys
                for pair in entries.windows(2) {
                    assert_ne!(
                        pair[0].0.as_bytes(),
                        pair[1].0.as_bytes(),
                        "Duplicate mapping key '{}'",
                        pair[0].0
                    );
                }
                let mut fields = Vec::with_capacity(entries.len());
                for (k, v) in entries {
                    let child_idx = v.emit(out);
                    fields.push((k, child_idx));
                }
                out[idx as usize] = WireNode::Mapping(fields);
            }
            ValueTree::Tagged(tag, payload) => {
                let payload_idx = payload.map(|p| p.emit(out));
                out[idx as usize] = WireNode::Tagged(tag, payload_idx);
            }
        }

        idx
    }

    /// Encodes this tree into the canonical WasmGameQueue `StructuredValue` binary payload
    /// (`WireCodec.EncodeStructuredValuePayload`) and returns `(payload_bytes, sha256_hex)`.
    pub fn encode_and_hash(self) -> (Vec<u8>, String) {
        let arena = self.build_arena();
        let bytes = encode_arena(&arena);
        let digest_hex = hash_structured_value_payload(&bytes);
        (bytes, digest_hex)
    }
}

/// Encodes a validated node arena in canonical little-endian wire format matching
/// `WasmGameQueue.Protocol.WireCodec.EncodeStructuredValuePayload`.
pub fn encode_arena(nodes: &[WireNode]) -> Vec<u8> {
    let mut out = Vec::new();
    write_u32(&mut out, nodes.len() as u32);

    for node in nodes {
        match node {
            WireNode::Scalar(scalar) => {
                out.push(NODE_KIND_SCALAR);
                match scalar {
                    Scalar::None => out.push(SCALAR_NONE),
                    Scalar::Bool(b) => {
                        out.push(SCALAR_BOOL);
                        out.push(if *b { 1 } else { 0 });
                    }
                    Scalar::S32(v) => {
                        out.push(SCALAR_S32);
                        out.extend_from_slice(&v.to_le_bytes());
                    }
                    Scalar::S64(v) => {
                        out.push(SCALAR_S64);
                        out.extend_from_slice(&v.to_le_bytes());
                    }
                    Scalar::U32(v) => {
                        out.push(SCALAR_U32);
                        write_u32(&mut out, *v);
                    }
                    Scalar::U64(v) => {
                        out.push(SCALAR_U64);
                        out.extend_from_slice(&v.to_le_bytes());
                    }
                    Scalar::F32(v) => {
                        out.push(SCALAR_F32);
                        let bits = if v.is_nan() {
                            CANONICAL_NAN_F32_BITS
                        } else {
                            v.to_bits()
                        };
                        write_u32(&mut out, bits);
                    }
                    Scalar::F64(v) => {
                        out.push(SCALAR_F64);
                        let bits = if v.is_nan() {
                            CANONICAL_NAN_F64_BITS
                        } else {
                            v.to_bits()
                        };
                        out.extend_from_slice(&bits.to_le_bytes());
                    }
                    Scalar::Str(s) => {
                        out.push(SCALAR_STR);
                        write_str(&mut out, s);
                    }
                    Scalar::Bytes(b) => {
                        out.push(SCALAR_BYTES);
                        write_u32(&mut out, b.len() as u32);
                        out.extend_from_slice(b);
                    }
                }
            }
            WireNode::Sequence(items) => {
                out.push(NODE_KIND_SEQUENCE);
                write_u32(&mut out, items.len() as u32);
                for &idx in items {
                    write_u32(&mut out, idx);
                }
            }
            WireNode::Mapping(entries) => {
                out.push(NODE_KIND_MAPPING);
                write_u32(&mut out, entries.len() as u32);
                for (k, idx) in entries {
                    write_str(&mut out, k);
                    write_u32(&mut out, *idx);
                }
            }
            WireNode::Tagged(tag, payload_idx) => {
                out.push(NODE_KIND_TAGGED);
                write_str(&mut out, tag);
                match payload_idx {
                    Some(idx) => {
                        out.push(1);
                        write_u32(&mut out, *idx);
                    }
                    None => out.push(0),
                }
            }
        }
    }

    out
}

/// Computes the domain-separated `WGQ-VAL\x01` SHA-256 digest matching
/// `WasmGameQueue.Protocol.CanonicalHasher.HashStructuredValue`.
pub fn hash_structured_value_payload(encoded_payload: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(VALUE_DOMAIN_PREFIX);
    hasher.update(encoded_payload);
    to_lower_hex(&hasher.finalize())
}

/// Computes the raw SHA-256 digest of a `.wasm` component matching
/// `WasmGameQueue.Protocol.CanonicalHasher.HashWasmBytes`.
pub fn hash_raw_bytes(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    to_lower_hex(&hasher.finalize())
}

fn write_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn write_str(out: &mut Vec<u8>, value: &str) {
    write_u32(out, value.len() as u32);
    out.extend_from_slice(value.as_bytes());
}

fn to_lower_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}
