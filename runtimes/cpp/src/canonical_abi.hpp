#pragma once

// A small Canonical ABI engine (lifting and lowering with string-encoding=utf8) for calling the
// core functions of a component from the host, without a Component Model implementation.

#include <cstdint>
#include <stdexcept>
#include <string>
#include <vector>

namespace wgq::abi {

class AbiError : public std::runtime_error {
public:
    using std::runtime_error::runtime_error;
};

// Canonical ABI value types used by wit/game-queue.wit. option, result and enum are variants with
// a `role`. Record fields and variant cases carry their WIT names, which the Component Model value
// API (the native Wasmtime sandbox) needs; the host-side Canonical ABI engine ignores them.
struct Ty {
    enum class Kind { Unit, Bool, U8, U32, S32, U64, S64, F32, F64, String, List, Record, Variant };
    enum class Role { Plain, Option, Result, Enum };

    Kind kind = Kind::Unit;
    Role role = Role::Plain;
    // List: [element]. Record: fields. Variant: cases (Kind::Unit marks a case without payload).
    std::vector<Ty> children;
    // Record: field names. Variant: case names. Empty when the names are not needed.
    std::vector<std::string> names;

    static Ty of(Kind kind) {
        Ty t;
        t.kind = kind;
        return t;
    }
    static Ty list(Ty element) {
        Ty t = of(Kind::List);
        t.children.push_back(std::move(element));
        return t;
    }
    static Ty record(std::vector<Ty> fields, std::vector<std::string> names = {}) {
        Ty t = of(Kind::Record);
        t.children = std::move(fields);
        t.names = std::move(names);
        return t;
    }
    static Ty variant(std::vector<Ty> cases, std::vector<std::string> names = {}) {
        Ty t = of(Kind::Variant);
        t.children = std::move(cases);
        t.names = std::move(names);
        return t;
    }
    static Ty option(Ty payload) {
        Ty t = variant({of(Kind::Unit), std::move(payload)}, {"none", "some"});
        t.role = Role::Option;
        return t;
    }
    static Ty result(Ty ok, Ty err) {
        Ty t = variant({std::move(ok), std::move(err)}, {"ok", "error"});
        t.role = Role::Result;
        return t;
    }
    static Ty enumeration(std::vector<std::string> names) {
        std::size_t count = names.size();
        Ty t = variant(std::vector<Ty>(count, of(Kind::Unit)), std::move(names));
        t.role = Role::Enum;
        return t;
    }
};

// A value of some Ty. Numbers (floats as raw bits) live in `num`, list<u8> in `bytes`, record
// fields and list elements in `items`; a variant has its case in `disc` and its payload, if any,
// as items[0].
struct Val {
    std::uint64_t num = 0;
    std::string str;
    std::vector<std::uint8_t> bytes;
    std::vector<Val> items;
    std::uint32_t disc = 0;

    static Val boolean(bool v) { return number(v ? 1 : 0); }
    static Val number(std::uint64_t v) {
        Val r;
        r.num = v;
        return r;
    }
    static Val string(std::string s) {
        Val r;
        r.str = std::move(s);
        return r;
    }
    static Val blob(std::vector<std::uint8_t> b) {
        Val r;
        r.bytes = std::move(b);
        return r;
    }
    static Val list(std::vector<Val> items) {
        Val r;
        r.items = std::move(items);
        return r;
    }
    static Val record(std::vector<Val> fields) { return list(std::move(fields)); }
    static Val unit_case(std::uint32_t disc) {
        Val r;
        r.disc = disc;
        return r;
    }
    static Val case_of(std::uint32_t disc, Val payload) {
        Val r;
        r.disc = disc;
        r.items.push_back(std::move(payload));
        return r;
    }

    bool has_payload() const { return !items.empty(); }
};

enum class CoreTy { I32, I64, F32, F64 };

// A flat core value: the raw bits of an i32/f32 (zero-extended) or an i64/f64.
struct CoreVal {
    CoreTy ty = CoreTy::I32;
    std::uint64_t bits = 0;
};

constexpr std::size_t kMaxFlatParams = 16;
constexpr std::size_t kMaxFlatResults = 1;

std::size_t alignment(const Ty& ty);
std::size_t size(const Ty& ty);
void flatten(const Ty& ty, std::vector<CoreTy>& out);
std::vector<CoreTy> flatten_all(const std::vector<Ty>& tys);

// Host side of lowering: allocates guest memory with cabi_realloc and writes bytes into it.
class GuestMemory {
public:
    virtual ~GuestMemory() = default;
    virtual std::uint32_t realloc(std::size_t align, std::size_t size) = 0;
    virtual void write(std::uint32_t ptr, const void* data, std::size_t length) = 0;
};

void lower_flat(GuestMemory& mem, const Ty& ty, const Val& val, std::vector<CoreVal>& out);
void store(GuestMemory& mem, const Ty& ty, const Val& val, std::uint32_t ptr);

// Lifts the value of type `ty` stored at `ptr` in `memory` (the whole guest memory).
Val load(const std::uint8_t* memory, std::size_t memory_size, const Ty& ty, std::uint64_t ptr);
Val lift_flat_single(const Ty& ty, const CoreVal& value);

} // namespace wgq::abi
