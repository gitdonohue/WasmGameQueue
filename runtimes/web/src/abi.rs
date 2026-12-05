//! A small Canonical ABI engine (lifting and lowering with `string-encoding=utf8`) for calling
//! the core functions of a component from the host, without a Component Model implementation
//! in the browser.

use std::collections::HashMap;

/// Canonical ABI value types used by `wit/game-queue.wit`. `option`, `result` and `enum` are
/// expressed as variants.
#[derive(Clone, Debug)]
pub enum Ty {
    Bool,
    U8,
    U32,
    S32,
    U64,
    S64,
    F32,
    F64,
    String,
    List(Box<Ty>),
    Record(Vec<Ty>),
    Variant(Vec<Option<Ty>>),
}

impl Ty {
    pub fn list(elem: Ty) -> Ty {
        Ty::List(Box::new(elem))
    }

    pub fn option(payload: Ty) -> Ty {
        Ty::Variant(vec![None, Some(payload)])
    }

    pub fn result(ok: Option<Ty>, err: Option<Ty>) -> Ty {
        Ty::Variant(vec![ok, err])
    }

    pub fn enumeration(cases: usize) -> Ty {
        Ty::Variant(vec![None; cases])
    }
}

/// A lifted or to-be-lowered value. `F32`/`F64` carry raw bits so NaN payloads pass through
/// unchanged; `list<u8>` is carried as `Bytes`.
#[derive(Clone, Debug, PartialEq)]
pub enum Val {
    Bool(bool),
    U8(u8),
    U32(u32),
    S32(i32),
    U64(u64),
    S64(i64),
    F32(u32),
    F64(u64),
    String(String),
    Bytes(Vec<u8>),
    List(Vec<Val>),
    Record(Vec<Val>),
    Variant(u32, Option<Box<Val>>),
}

impl Val {
    pub fn case(index: u32, payload: Val) -> Val {
        Val::Variant(index, Some(Box::new(payload)))
    }

    pub fn unit_case(index: u32) -> Val {
        Val::Variant(index, None)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CoreTy {
    I32,
    I64,
    F32,
    F64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CoreVal {
    I32(i32),
    I64(i64),
    F32(f32),
    F64(f64),
}

pub const MAX_FLAT_PARAMS: usize = 16;
pub const MAX_FLAT_RESULTS: usize = 1;

fn align_to(offset: usize, align: usize) -> usize {
    offset.div_ceil(align) * align
}

fn discriminant_size(cases: usize) -> usize {
    match cases {
        0..=0x100 => 1,
        0x101..=0x1_0000 => 2,
        _ => 4,
    }
}

pub fn alignment(ty: &Ty) -> usize {
    match ty {
        Ty::Bool | Ty::U8 => 1,
        Ty::U32 | Ty::S32 | Ty::F32 | Ty::String | Ty::List(_) => 4,
        Ty::U64 | Ty::S64 | Ty::F64 => 8,
        Ty::Record(fields) => fields.iter().map(alignment).max().unwrap_or(1),
        Ty::Variant(cases) => cases
            .iter()
            .flatten()
            .map(alignment)
            .fold(discriminant_size(cases.len()), usize::max),
    }
}

pub fn size(ty: &Ty) -> usize {
    match ty {
        Ty::Bool | Ty::U8 => 1,
        Ty::U32 | Ty::S32 | Ty::F32 => 4,
        Ty::U64 | Ty::S64 | Ty::F64 | Ty::String | Ty::List(_) => 8,
        Ty::Record(fields) => {
            let mut s = 0;
            for f in fields {
                s = align_to(s, alignment(f)) + size(f);
            }
            align_to(s, alignment(ty))
        }
        Ty::Variant(cases) => {
            let payload = variant_payload_offset(cases);
            let max_case = cases.iter().flatten().map(size).max().unwrap_or(0);
            align_to(payload + max_case, alignment(ty))
        }
    }
}

fn variant_payload_offset(cases: &[Option<Ty>]) -> usize {
    let max_case_align = cases.iter().flatten().map(alignment).max().unwrap_or(1);
    align_to(discriminant_size(cases.len()), max_case_align)
}

fn field_offsets(fields: &[Ty]) -> Vec<usize> {
    let mut s = 0;
    fields
        .iter()
        .map(|f| {
            s = align_to(s, alignment(f));
            let at = s;
            s += size(f);
            at
        })
        .collect()
}

pub fn flatten(ty: &Ty, out: &mut Vec<CoreTy>) {
    match ty {
        Ty::Bool | Ty::U8 | Ty::U32 | Ty::S32 => out.push(CoreTy::I32),
        Ty::U64 | Ty::S64 => out.push(CoreTy::I64),
        Ty::F32 => out.push(CoreTy::F32),
        Ty::F64 => out.push(CoreTy::F64),
        Ty::String | Ty::List(_) => out.extend([CoreTy::I32, CoreTy::I32]),
        Ty::Record(fields) => fields.iter().for_each(|f| flatten(f, out)),
        Ty::Variant(cases) => {
            let mut joined: Vec<CoreTy> = Vec::new();
            for case in cases.iter().flatten() {
                let mut flat = Vec::new();
                flatten(case, &mut flat);
                for (i, t) in flat.into_iter().enumerate() {
                    if i < joined.len() {
                        joined[i] = join(joined[i], t);
                    } else {
                        joined.push(t);
                    }
                }
            }
            out.push(CoreTy::I32);
            out.extend(joined);
        }
    }
}

pub fn flatten_all(tys: &[Ty]) -> Vec<CoreTy> {
    let mut out = Vec::new();
    tys.iter().for_each(|t| flatten(t, &mut out));
    out
}

fn join(a: CoreTy, b: CoreTy) -> CoreTy {
    match (a, b) {
        _ if a == b => a,
        (CoreTy::I32, CoreTy::F32) | (CoreTy::F32, CoreTy::I32) => CoreTy::I32,
        _ => CoreTy::I64,
    }
}

fn coerce(v: CoreVal, want: CoreTy) -> CoreVal {
    match (v, want) {
        (CoreVal::I32(_), CoreTy::I32)
        | (CoreVal::I64(_), CoreTy::I64)
        | (CoreVal::F32(_), CoreTy::F32)
        | (CoreVal::F64(_), CoreTy::F64) => v,
        (CoreVal::F32(f), CoreTy::I32) => CoreVal::I32(f.to_bits() as i32),
        (CoreVal::I32(x), CoreTy::I64) => CoreVal::I64(x as u32 as i64),
        (CoreVal::F32(f), CoreTy::I64) => CoreVal::I64(f.to_bits() as i64),
        (CoreVal::F64(f), CoreTy::I64) => CoreVal::I64(f.to_bits() as i64),
        // Joining never produces any other combination.
        _ => v,
    }
}

fn zero(t: CoreTy) -> CoreVal {
    match t {
        CoreTy::I32 => CoreVal::I32(0),
        CoreTy::I64 => CoreVal::I64(0),
        CoreTy::F32 => CoreVal::F32(0.0),
        CoreTy::F64 => CoreVal::F64(0.0),
    }
}

#[derive(Debug)]
pub struct AbiError(pub String);

fn mismatch(ty: &Ty, val: &Val) -> AbiError {
    AbiError(format!("value {val:?} does not match type {ty:?}"))
}

/// Host side of lowering: allocates guest memory with `cabi_realloc` and writes bytes into it.
pub trait GuestMemory {
    fn realloc(&mut self, align: usize, size: usize) -> Result<u32, AbiError>;
    fn write(&mut self, ptr: u32, bytes: &[u8]) -> Result<(), AbiError>;
}

/// Lowers `val` into flat core values (`lower_flat` in the Canonical ABI explainer).
pub fn lower_flat(
    mem: &mut dyn GuestMemory,
    ty: &Ty,
    val: &Val,
    out: &mut Vec<CoreVal>,
) -> Result<(), AbiError> {
    match (ty, val) {
        (Ty::Bool, Val::Bool(b)) => out.push(CoreVal::I32(*b as i32)),
        (Ty::U8, Val::U8(x)) => out.push(CoreVal::I32(*x as i32)),
        (Ty::U32, Val::U32(x)) => out.push(CoreVal::I32(*x as i32)),
        (Ty::S32, Val::S32(x)) => out.push(CoreVal::I32(*x)),
        (Ty::U64, Val::U64(x)) => out.push(CoreVal::I64(*x as i64)),
        (Ty::S64, Val::S64(x)) => out.push(CoreVal::I64(*x)),
        (Ty::F32, Val::F32(bits)) => out.push(CoreVal::F32(f32::from_bits(*bits))),
        (Ty::F64, Val::F64(bits)) => out.push(CoreVal::F64(f64::from_bits(*bits))),
        (Ty::String, _) | (Ty::List(_), _) => {
            let (ptr, len) = store_list(mem, ty, val)?;
            out.push(CoreVal::I32(ptr as i32));
            out.push(CoreVal::I32(len as i32));
        }
        (Ty::Record(fields), Val::Record(vals)) if fields.len() == vals.len() => {
            for (f, v) in fields.iter().zip(vals) {
                lower_flat(mem, f, v, out)?;
            }
        }
        (Ty::Variant(cases), Val::Variant(index, payload)) => {
            let case = cases
                .get(*index as usize)
                .ok_or_else(|| mismatch(ty, val))?;
            let mut flat = Vec::new();
            flatten(ty, &mut flat);
            out.push(CoreVal::I32(*index as i32));
            let mut lowered = Vec::new();
            match (case, payload) {
                (Some(case_ty), Some(p)) => lower_flat(mem, case_ty, p, &mut lowered)?,
                (None, None) => {}
                _ => return Err(mismatch(ty, val)),
            }
            for (i, want) in flat[1..].iter().enumerate() {
                out.push(match lowered.get(i) {
                    Some(v) => coerce(*v, *want),
                    None => zero(*want),
                });
            }
        }
        _ => return Err(mismatch(ty, val)),
    }
    Ok(())
}

/// Allocates and fills the guest buffer for a `string` or `list`, returning `(ptr, len)`.
fn store_list(mem: &mut dyn GuestMemory, ty: &Ty, val: &Val) -> Result<(u32, u32), AbiError> {
    match (ty, val) {
        (Ty::String, Val::String(s)) => {
            let ptr = mem.realloc(1, s.len())?;
            mem.write(ptr, s.as_bytes())?;
            Ok((ptr, s.len() as u32))
        }
        (Ty::List(elem), Val::Bytes(bytes)) if matches!(**elem, Ty::U8) => {
            let ptr = mem.realloc(1, bytes.len())?;
            mem.write(ptr, bytes)?;
            Ok((ptr, bytes.len() as u32))
        }
        (Ty::List(elem), Val::List(items)) => {
            let elem_size = size(elem);
            let mut buf = vec![0u8; elem_size * items.len()];
            for (i, item) in items.iter().enumerate() {
                store(mem, elem, item, &mut buf, i * elem_size)?;
            }
            let ptr = mem.realloc(alignment(elem), buf.len())?;
            mem.write(ptr, &buf)?;
            Ok((ptr, items.len() as u32))
        }
        _ => Err(mismatch(ty, val)),
    }
}

/// Stores `val` into a host-side buffer laid out as guest memory (`store` in the explainer);
/// strings and lists are allocated in the guest and referenced by pointer.
pub fn store(
    mem: &mut dyn GuestMemory,
    ty: &Ty,
    val: &Val,
    buf: &mut [u8],
    at: usize,
) -> Result<(), AbiError> {
    match (ty, val) {
        (Ty::Bool, Val::Bool(b)) => buf[at] = *b as u8,
        (Ty::U8, Val::U8(x)) => buf[at] = *x,
        (Ty::U32, Val::U32(x)) => buf[at..at + 4].copy_from_slice(&x.to_le_bytes()),
        (Ty::S32, Val::S32(x)) => buf[at..at + 4].copy_from_slice(&x.to_le_bytes()),
        (Ty::F32, Val::F32(x)) => buf[at..at + 4].copy_from_slice(&x.to_le_bytes()),
        (Ty::U64, Val::U64(x)) => buf[at..at + 8].copy_from_slice(&x.to_le_bytes()),
        (Ty::S64, Val::S64(x)) => buf[at..at + 8].copy_from_slice(&x.to_le_bytes()),
        (Ty::F64, Val::F64(x)) => buf[at..at + 8].copy_from_slice(&x.to_le_bytes()),
        (Ty::String, _) | (Ty::List(_), _) => {
            let (ptr, len) = store_list(mem, ty, val)?;
            buf[at..at + 4].copy_from_slice(&ptr.to_le_bytes());
            buf[at + 4..at + 8].copy_from_slice(&len.to_le_bytes());
        }
        (Ty::Record(fields), Val::Record(vals)) if fields.len() == vals.len() => {
            for ((f, off), v) in fields.iter().zip(field_offsets(fields)).zip(vals) {
                store(mem, f, v, buf, at + off)?;
            }
        }
        (Ty::Variant(cases), Val::Variant(index, payload)) => {
            let case = cases
                .get(*index as usize)
                .ok_or_else(|| mismatch(ty, val))?;
            let disc = index.to_le_bytes();
            let n = discriminant_size(cases.len());
            buf[at..at + n].copy_from_slice(&disc[..n]);
            match (case, payload) {
                (Some(case_ty), Some(p)) => {
                    store(mem, case_ty, p, buf, at + variant_payload_offset(cases))?
                }
                (None, None) => {}
                _ => return Err(mismatch(ty, val)),
            }
        }
        _ => return Err(mismatch(ty, val)),
    }
    Ok(())
}

/// Reads guest memory in cached 64 KiB blocks so lifting a large value costs few host calls.
pub struct MemReader<F: FnMut(u32, &mut [u8])> {
    len: u64,
    read_block: F,
    blocks: HashMap<u32, Vec<u8>>,
}

const BLOCK: u64 = 64 * 1024;

impl<F: FnMut(u32, &mut [u8])> MemReader<F> {
    /// `read_block(offset, dst)` copies guest memory at `offset` into `dst`.
    pub fn new(len: u64, read_block: F) -> Self {
        Self {
            len,
            read_block,
            blocks: HashMap::new(),
        }
    }

    pub fn read(&mut self, ptr: u64, len: u64) -> Result<Vec<u8>, AbiError> {
        let end = ptr
            .checked_add(len)
            .filter(|end| *end <= self.len)
            .ok_or_else(|| AbiError(format!("read of {len} bytes at {ptr} is out of bounds")))?;
        let mut out = Vec::with_capacity(len as usize);
        let mut pos = ptr;
        while pos < end {
            let block = (pos / BLOCK) as u32;
            let block_start = block as u64 * BLOCK;
            let data = match self.blocks.get(&block) {
                Some(d) => d,
                None => {
                    let block_len = BLOCK.min(self.len - block_start) as usize;
                    let mut d = vec![0u8; block_len];
                    (self.read_block)(block_start as u32, &mut d);
                    self.blocks.entry(block).or_insert(d)
                }
            };
            let from = (pos - block_start) as usize;
            let to = ((end - block_start) as usize).min(data.len());
            out.extend_from_slice(&data[from..to]);
            pos = block_start + to as u64;
        }
        Ok(out)
    }

    fn array<const N: usize>(&mut self, ptr: u64) -> Result<[u8; N], AbiError> {
        Ok(self.read(ptr, N as u64)?.try_into().expect("read returns N bytes"))
    }
}

/// Lifts a value of type `ty` stored at `ptr` (`load` in the explainer).
pub fn load<F: FnMut(u32, &mut [u8])>(
    r: &mut MemReader<F>,
    ty: &Ty,
    ptr: u64,
) -> Result<Val, AbiError> {
    if ptr % alignment(ty) as u64 != 0 {
        return Err(AbiError(format!("misaligned pointer {ptr} for {ty:?}")));
    }
    Ok(match ty {
        Ty::Bool => Val::Bool(r.array::<1>(ptr)?[0] != 0),
        Ty::U8 => Val::U8(r.array::<1>(ptr)?[0]),
        Ty::U32 => Val::U32(u32::from_le_bytes(r.array(ptr)?)),
        Ty::S32 => Val::S32(i32::from_le_bytes(r.array(ptr)?)),
        Ty::F32 => Val::F32(u32::from_le_bytes(r.array(ptr)?)),
        Ty::U64 => Val::U64(u64::from_le_bytes(r.array(ptr)?)),
        Ty::S64 => Val::S64(i64::from_le_bytes(r.array(ptr)?)),
        Ty::F64 => Val::F64(u64::from_le_bytes(r.array(ptr)?)),
        Ty::String | Ty::List(_) => {
            let data = u32::from_le_bytes(r.array(ptr)?) as u64;
            let len = u32::from_le_bytes(r.array(ptr + 4)?) as u64;
            load_list(r, ty, data, len)?
        }
        Ty::Record(fields) => {
            let mut vals = Vec::with_capacity(fields.len());
            for (f, off) in fields.iter().zip(field_offsets(fields)) {
                vals.push(load(r, f, ptr + off as u64)?);
            }
            Val::Record(vals)
        }
        Ty::Variant(cases) => {
            let n = discriminant_size(cases.len());
            let mut disc = [0u8; 4];
            disc[..n].copy_from_slice(&r.read(ptr, n as u64)?);
            let index = u32::from_le_bytes(disc);
            let case = cases
                .get(index as usize)
                .ok_or_else(|| AbiError(format!("variant discriminant {index} out of range")))?;
            let payload = match case {
                Some(case_ty) => Some(Box::new(load(
                    r,
                    case_ty,
                    ptr + variant_payload_offset(cases) as u64,
                )?)),
                None => None,
            };
            Val::Variant(index, payload)
        }
    })
}

fn load_list<F: FnMut(u32, &mut [u8])>(
    r: &mut MemReader<F>,
    ty: &Ty,
    data: u64,
    len: u64,
) -> Result<Val, AbiError> {
    match ty {
        Ty::String => {
            let bytes = r.read(data, len)?;
            String::from_utf8(bytes)
                .map(Val::String)
                .map_err(|_| AbiError("string is not valid UTF-8".into()))
        }
        Ty::List(elem) if matches!(**elem, Ty::U8) => Ok(Val::Bytes(r.read(data, len)?)),
        Ty::List(elem) => {
            if data % alignment(elem) as u64 != 0 {
                return Err(AbiError(format!("misaligned list pointer {data}")));
            }
            let elem_size = size(elem) as u64;
            if len.saturating_mul(elem_size) > r.len {
                return Err(AbiError(format!("list length {len} is out of bounds")));
            }
            let mut items = Vec::with_capacity(len as usize);
            for i in 0..len {
                items.push(load(r, elem, data + i * elem_size)?);
            }
            Ok(Val::List(items))
        }
        _ => unreachable!("load_list is only called for strings and lists"),
    }
}

/// Lifts a single flat core result (`lift_flat` for results with one core value).
pub fn lift_flat_single(ty: &Ty, v: CoreVal) -> Result<Val, AbiError> {
    Ok(match (ty, v) {
        (Ty::Bool, CoreVal::I32(x)) => Val::Bool(x != 0),
        (Ty::U8, CoreVal::I32(x)) => Val::U8(x as u8),
        (Ty::U32, CoreVal::I32(x)) => Val::U32(x as u32),
        (Ty::S32, CoreVal::I32(x)) => Val::S32(x),
        (Ty::U64, CoreVal::I64(x)) => Val::U64(x as u64),
        (Ty::S64, CoreVal::I64(x)) => Val::S64(x),
        (Ty::F32, CoreVal::F32(x)) => Val::F32(x.to_bits()),
        (Ty::F64, CoreVal::F64(x)) => Val::F64(x.to_bits()),
        (Ty::Variant(cases), CoreVal::I32(x)) if cases.iter().all(Option::is_none) => {
            if x as u32 as usize >= cases.len() {
                return Err(AbiError(format!("enum discriminant {x} out of range")));
            }
            Val::Variant(x as u32, None)
        }
        _ => return Err(AbiError(format!("cannot lift {v:?} as {ty:?}"))),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct VecMemory {
        bytes: Vec<u8>,
    }

    impl GuestMemory for VecMemory {
        fn realloc(&mut self, align: usize, size: usize) -> Result<u32, AbiError> {
            let ptr = align_to(self.bytes.len(), align.max(1));
            self.bytes.resize(ptr + size, 0);
            Ok(ptr as u32)
        }

        fn write(&mut self, ptr: u32, bytes: &[u8]) -> Result<(), AbiError> {
            self.bytes[ptr as usize..ptr as usize + bytes.len()].copy_from_slice(bytes);
            Ok(())
        }
    }

    fn scalar() -> Ty {
        Ty::Variant(vec![
            None,
            Some(Ty::Bool),
            Some(Ty::S32),
            Some(Ty::S64),
            Some(Ty::U32),
            Some(Ty::U64),
            Some(Ty::F32),
            Some(Ty::F64),
            Some(Ty::String),
            Some(Ty::list(Ty::U8)),
        ])
    }

    #[test]
    fn layout_matches_canonical_abi() {
        assert_eq!((size(&scalar()), alignment(&scalar())), (16, 8));
        let schedule = Ty::Variant(vec![None, Some(Ty::U64)]);
        assert_eq!((size(&schedule), alignment(&schedule)), (16, 8));
        assert_eq!(flatten_all(&[schedule]), vec![CoreTy::I32, CoreTy::I64]);
        let opt_u32 = Ty::option(Ty::U32);
        assert_eq!((size(&opt_u32), alignment(&opt_u32)), (8, 4));
        let rec = Ty::Record(vec![Ty::String, Ty::option(Ty::U32)]);
        assert_eq!(size(&rec), 16);
        assert_eq!(flatten_all(&[scalar()]), vec![CoreTy::I32, CoreTy::I64, CoreTy::I32]);
    }

    #[test]
    fn store_then_load_round_trips() {
        let ty = Ty::Record(vec![
            Ty::String,
            Ty::list(Ty::Variant(vec![Some(scalar()), Some(Ty::list(Ty::U32))])),
            Ty::option(Ty::String),
            Ty::list(Ty::U8),
        ]);
        let val = Val::Record(vec![
            Val::String("hello".into()),
            Val::List(vec![
                Val::case(0, Val::case(7, Val::F64(1.5f64.to_bits()))),
                Val::case(0, Val::case(8, Val::String("x".into()))),
                Val::case(1, Val::List(vec![Val::U32(1), Val::U32(2)])),
            ]),
            Val::case(1, Val::String("actor".into())),
            Val::Bytes(vec![1, 2, 3]),
        ]);
        let mut mem = VecMemory { bytes: vec![0; 8] };
        let mut buf = vec![0u8; size(&ty)];
        store(&mut mem, &ty, &val, &mut buf, 0).unwrap();
        let ptr = mem.realloc(alignment(&ty), buf.len()).unwrap();
        mem.write(ptr, &buf).unwrap();

        let bytes = mem.bytes.clone();
        let mut reader = MemReader::new(bytes.len() as u64, |off, dst: &mut [u8]| {
            dst.copy_from_slice(&bytes[off as usize..off as usize + dst.len()])
        });
        assert_eq!(load(&mut reader, &ty, ptr as u64).unwrap(), val);
    }

    #[test]
    fn lower_flat_joins_variant_payloads() {
        let ty = Ty::Variant(vec![Some(Ty::F32), Some(Ty::U64)]);
        let mut mem = VecMemory { bytes: Vec::new() };
        let mut out = Vec::new();
        lower_flat(&mut mem, &ty, &Val::case(0, Val::F32(1.0f32.to_bits())), &mut out).unwrap();
        assert_eq!(out, vec![CoreVal::I32(0), CoreVal::I64(1.0f32.to_bits() as i64)]);
    }
}
