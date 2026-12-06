#include "canonical_abi.hpp"

#include <algorithm>
#include <cstring>
#include <format>

namespace wgq::abi {

namespace {

std::size_t align_to(std::size_t offset, std::size_t align) { return (offset + align - 1) / align * align; }

std::size_t discriminant_size(std::size_t cases) {
    if (cases <= 0x100) return 1;
    if (cases <= 0x10000) return 2;
    return 4;
}

std::size_t variant_payload_offset(const Ty& variant) {
    std::size_t max_case_align = 1;
    for (const Ty& c : variant.children) max_case_align = std::max(max_case_align, alignment(c));
    return align_to(discriminant_size(variant.children.size()), max_case_align);
}

std::vector<std::size_t> field_offsets(const std::vector<Ty>& fields) {
    std::vector<std::size_t> offsets;
    std::size_t s = 0;
    for (const Ty& f : fields) {
        s = align_to(s, alignment(f));
        offsets.push_back(s);
        s += size(f);
    }
    return offsets;
}

CoreTy join(CoreTy a, CoreTy b) {
    if (a == b) return a;
    if ((a == CoreTy::I32 && b == CoreTy::F32) || (a == CoreTy::F32 && b == CoreTy::I32)) return CoreTy::I32;
    return CoreTy::I64;
}

[[noreturn]] void mismatch(const char* what) { throw AbiError(std::format("value does not match type ({})", what)); }

void write_le(GuestMemory& mem, std::uint32_t ptr, std::uint64_t value, std::size_t bytes) {
    std::uint8_t buf[8];
    for (std::size_t i = 0; i < bytes; ++i) buf[i] = static_cast<std::uint8_t>(value >> (8 * i));
    mem.write(ptr, buf, bytes);
}

std::uint32_t alloc_checked(GuestMemory& mem, std::size_t align, std::size_t length) {
    if (length > UINT32_MAX) throw AbiError("allocation exceeds the 32-bit address space");
    return mem.realloc(align, length);
}

// Allocates and fills the guest buffer for a string or list, returning (ptr, len).
std::pair<std::uint32_t, std::uint32_t> store_list(GuestMemory& mem, const Ty& ty, const Val& val) {
    if (ty.kind == Ty::Kind::String) {
        std::uint32_t ptr = alloc_checked(mem, 1, val.str.size());
        mem.write(ptr, val.str.data(), val.str.size());
        return {ptr, static_cast<std::uint32_t>(val.str.size())};
    }
    const Ty& elem = ty.children[0];
    if (elem.kind == Ty::Kind::U8) {
        std::uint32_t ptr = alloc_checked(mem, 1, val.bytes.size());
        mem.write(ptr, val.bytes.data(), val.bytes.size());
        return {ptr, static_cast<std::uint32_t>(val.bytes.size())};
    }
    std::size_t elem_size = size(elem);
    std::uint32_t ptr = alloc_checked(mem, alignment(elem), elem_size * val.items.size());
    for (std::size_t i = 0; i < val.items.size(); ++i) {
        store(mem, elem, val.items[i], static_cast<std::uint32_t>(ptr + i * elem_size));
    }
    return {ptr, static_cast<std::uint32_t>(val.items.size())};
}

class Reader {
public:
    Reader(const std::uint8_t* memory, std::size_t size) : memory_(memory), size_(size) {}

    const std::uint8_t* read(std::uint64_t ptr, std::uint64_t length) const {
        if (ptr > size_ || length > size_ - ptr) {
            throw AbiError(std::format("read of {} bytes at {} is out of bounds", length, ptr));
        }
        return memory_ + ptr;
    }

    std::uint64_t read_le(std::uint64_t ptr, std::size_t bytes) const {
        const std::uint8_t* p = read(ptr, bytes);
        std::uint64_t v = 0;
        for (std::size_t i = bytes; i-- > 0;) v = (v << 8) | p[i];
        return v;
    }

    std::size_t memory_size() const { return size_; }

    Val load(const Ty& ty, std::uint64_t ptr) const;

private:
    Val load_list(const Ty& ty, std::uint64_t data, std::uint64_t len) const;

    const std::uint8_t* memory_;
    std::size_t size_;
};

Val Reader::load(const Ty& ty, std::uint64_t ptr) const {
    if (ptr % alignment(ty) != 0) throw AbiError(std::format("misaligned pointer {}", ptr));
    switch (ty.kind) {
    case Ty::Kind::Unit: return {};
    case Ty::Kind::Bool: return Val::boolean(read_le(ptr, 1) != 0);
    case Ty::Kind::U8: return Val::number(read_le(ptr, 1));
    case Ty::Kind::U32:
    case Ty::Kind::S32:
    case Ty::Kind::F32: return Val::number(read_le(ptr, 4));
    case Ty::Kind::U64:
    case Ty::Kind::S64:
    case Ty::Kind::F64: return Val::number(read_le(ptr, 8));
    case Ty::Kind::String:
    case Ty::Kind::List: return load_list(ty, read_le(ptr, 4), read_le(ptr + 4, 4));
    case Ty::Kind::Record: {
        std::vector<Val> vals;
        auto offsets = field_offsets(ty.children);
        for (std::size_t i = 0; i < ty.children.size(); ++i) vals.push_back(load(ty.children[i], ptr + offsets[i]));
        return Val::record(std::move(vals));
    }
    case Ty::Kind::Variant: {
        std::size_t n = discriminant_size(ty.children.size());
        std::uint32_t disc = static_cast<std::uint32_t>(read_le(ptr, n));
        if (disc >= ty.children.size()) throw AbiError(std::format("variant discriminant {} out of range", disc));
        const Ty& case_ty = ty.children[disc];
        if (case_ty.kind == Ty::Kind::Unit) return Val::unit_case(disc);
        return Val::case_of(disc, load(case_ty, ptr + variant_payload_offset(ty)));
    }
    }
    throw AbiError("unknown type");
}

Val Reader::load_list(const Ty& ty, std::uint64_t data, std::uint64_t len) const {
    if (ty.kind == Ty::Kind::String) {
        const std::uint8_t* p = read(data, len);
        return Val::string(std::string(reinterpret_cast<const char*>(p), len));
    }
    const Ty& elem = ty.children[0];
    if (elem.kind == Ty::Kind::U8) {
        const std::uint8_t* p = read(data, len);
        return Val::blob(std::vector<std::uint8_t>(p, p + len));
    }
    if (data % alignment(elem) != 0) throw AbiError(std::format("misaligned list pointer {}", data));
    std::uint64_t elem_size = size(elem);
    if (elem_size != 0 && len > size_ / elem_size) throw AbiError(std::format("list length {} is out of bounds", len));
    std::vector<Val> items;
    items.reserve(len);
    for (std::uint64_t i = 0; i < len; ++i) items.push_back(load(elem, data + i * elem_size));
    return Val::list(std::move(items));
}

} // namespace

std::size_t alignment(const Ty& ty) {
    switch (ty.kind) {
    case Ty::Kind::Unit:
    case Ty::Kind::Bool:
    case Ty::Kind::U8: return 1;
    case Ty::Kind::U32:
    case Ty::Kind::S32:
    case Ty::Kind::F32:
    case Ty::Kind::String:
    case Ty::Kind::List: return 4;
    case Ty::Kind::U64:
    case Ty::Kind::S64:
    case Ty::Kind::F64: return 8;
    case Ty::Kind::Record: {
        std::size_t a = 1;
        for (const Ty& f : ty.children) a = std::max(a, alignment(f));
        return a;
    }
    case Ty::Kind::Variant: {
        std::size_t a = discriminant_size(ty.children.size());
        for (const Ty& c : ty.children) a = std::max(a, alignment(c));
        return a;
    }
    }
    return 1;
}

std::size_t size(const Ty& ty) {
    switch (ty.kind) {
    case Ty::Kind::Unit: return 0;
    case Ty::Kind::Bool:
    case Ty::Kind::U8: return 1;
    case Ty::Kind::U32:
    case Ty::Kind::S32:
    case Ty::Kind::F32: return 4;
    case Ty::Kind::U64:
    case Ty::Kind::S64:
    case Ty::Kind::F64:
    case Ty::Kind::String:
    case Ty::Kind::List: return 8;
    case Ty::Kind::Record: {
        std::size_t s = 0;
        for (const Ty& f : ty.children) s = align_to(s, alignment(f)) + size(f);
        return align_to(s, alignment(ty));
    }
    case Ty::Kind::Variant: {
        std::size_t max_case = 0;
        for (const Ty& c : ty.children) max_case = std::max(max_case, size(c));
        return align_to(variant_payload_offset(ty) + max_case, alignment(ty));
    }
    }
    return 0;
}

void flatten(const Ty& ty, std::vector<CoreTy>& out) {
    switch (ty.kind) {
    case Ty::Kind::Unit: break;
    case Ty::Kind::Bool:
    case Ty::Kind::U8:
    case Ty::Kind::U32:
    case Ty::Kind::S32: out.push_back(CoreTy::I32); break;
    case Ty::Kind::U64:
    case Ty::Kind::S64: out.push_back(CoreTy::I64); break;
    case Ty::Kind::F32: out.push_back(CoreTy::F32); break;
    case Ty::Kind::F64: out.push_back(CoreTy::F64); break;
    case Ty::Kind::String:
    case Ty::Kind::List:
        out.push_back(CoreTy::I32);
        out.push_back(CoreTy::I32);
        break;
    case Ty::Kind::Record:
        for (const Ty& f : ty.children) flatten(f, out);
        break;
    case Ty::Kind::Variant: {
        std::vector<CoreTy> joined;
        for (const Ty& c : ty.children) {
            std::vector<CoreTy> flat;
            flatten(c, flat);
            for (std::size_t i = 0; i < flat.size(); ++i) {
                if (i < joined.size()) {
                    joined[i] = join(joined[i], flat[i]);
                } else {
                    joined.push_back(flat[i]);
                }
            }
        }
        out.push_back(CoreTy::I32);
        out.insert(out.end(), joined.begin(), joined.end());
        break;
    }
    }
}

std::vector<CoreTy> flatten_all(const std::vector<Ty>& tys) {
    std::vector<CoreTy> out;
    for (const Ty& t : tys) flatten(t, out);
    return out;
}

void lower_flat(GuestMemory& mem, const Ty& ty, const Val& val, std::vector<CoreVal>& out) {
    switch (ty.kind) {
    case Ty::Kind::Unit: break;
    case Ty::Kind::Bool:
    case Ty::Kind::U8:
    case Ty::Kind::U32:
    case Ty::Kind::S32: out.push_back({CoreTy::I32, val.num & 0xffffffffu}); break;
    case Ty::Kind::U64:
    case Ty::Kind::S64: out.push_back({CoreTy::I64, val.num}); break;
    case Ty::Kind::F32: out.push_back({CoreTy::F32, val.num & 0xffffffffu}); break;
    case Ty::Kind::F64: out.push_back({CoreTy::F64, val.num}); break;
    case Ty::Kind::String:
    case Ty::Kind::List: {
        auto [ptr, len] = store_list(mem, ty, val);
        out.push_back({CoreTy::I32, ptr});
        out.push_back({CoreTy::I32, len});
        break;
    }
    case Ty::Kind::Record:
        if (val.items.size() != ty.children.size()) mismatch("record arity");
        for (std::size_t i = 0; i < ty.children.size(); ++i) lower_flat(mem, ty.children[i], val.items[i], out);
        break;
    case Ty::Kind::Variant: {
        if (val.disc >= ty.children.size()) mismatch("variant case");
        const Ty& case_ty = ty.children[val.disc];
        std::vector<CoreTy> flat;
        flatten(ty, flat);
        out.push_back({CoreTy::I32, val.disc});
        std::vector<CoreVal> lowered;
        if (case_ty.kind != Ty::Kind::Unit) {
            if (!val.has_payload()) mismatch("missing variant payload");
            lower_flat(mem, case_ty, val.items[0], lowered);
        }
        // Payload values are widened to the joined core types: the bits of an i32/f32 stay as they are
        // and are zero-extended into an i64.
        for (std::size_t i = 1; i < flat.size(); ++i) {
            std::uint64_t bits = (i - 1 < lowered.size()) ? lowered[i - 1].bits : 0;
            out.push_back({flat[i], bits});
        }
        break;
    }
    }
}

void store(GuestMemory& mem, const Ty& ty, const Val& val, std::uint32_t ptr) {
    switch (ty.kind) {
    case Ty::Kind::Unit: break;
    case Ty::Kind::Bool:
    case Ty::Kind::U8: write_le(mem, ptr, val.num, 1); break;
    case Ty::Kind::U32:
    case Ty::Kind::S32:
    case Ty::Kind::F32: write_le(mem, ptr, val.num, 4); break;
    case Ty::Kind::U64:
    case Ty::Kind::S64:
    case Ty::Kind::F64: write_le(mem, ptr, val.num, 8); break;
    case Ty::Kind::String:
    case Ty::Kind::List: {
        auto [data, len] = store_list(mem, ty, val);
        write_le(mem, ptr, data, 4);
        write_le(mem, ptr + 4, len, 4);
        break;
    }
    case Ty::Kind::Record: {
        if (val.items.size() != ty.children.size()) mismatch("record arity");
        auto offsets = field_offsets(ty.children);
        for (std::size_t i = 0; i < ty.children.size(); ++i) {
            store(mem, ty.children[i], val.items[i], static_cast<std::uint32_t>(ptr + offsets[i]));
        }
        break;
    }
    case Ty::Kind::Variant: {
        if (val.disc >= ty.children.size()) mismatch("variant case");
        write_le(mem, ptr, val.disc, discriminant_size(ty.children.size()));
        const Ty& case_ty = ty.children[val.disc];
        if (case_ty.kind != Ty::Kind::Unit) {
            if (!val.has_payload()) mismatch("missing variant payload");
            store(mem, case_ty, val.items[0], static_cast<std::uint32_t>(ptr + variant_payload_offset(ty)));
        }
        break;
    }
    }
}

Val load(const std::uint8_t* memory, std::size_t memory_size, const Ty& ty, std::uint64_t ptr) {
    return Reader(memory, memory_size).load(ty, ptr);
}

Val lift_flat_single(const Ty& ty, const CoreVal& value) {
    switch (ty.kind) {
    case Ty::Kind::Bool: return Val::boolean(value.bits != 0);
    case Ty::Kind::U8: return Val::number(value.bits & 0xff);
    case Ty::Kind::U32:
    case Ty::Kind::S32:
    case Ty::Kind::F32: return Val::number(value.bits & 0xffffffffu);
    case Ty::Kind::U64:
    case Ty::Kind::S64:
    case Ty::Kind::F64: return Val::number(value.bits);
    case Ty::Kind::Variant: {
        bool is_enum = std::all_of(ty.children.begin(), ty.children.end(), [](const Ty& c) { return c.kind == Ty::Kind::Unit; });
        std::uint32_t disc = static_cast<std::uint32_t>(value.bits);
        if (!is_enum || disc >= ty.children.size()) throw AbiError("cannot lift core value as variant");
        return Val::unit_case(disc);
    }
    default: throw AbiError("cannot lift core value as this type");
    }
}

} // namespace wgq::abi
