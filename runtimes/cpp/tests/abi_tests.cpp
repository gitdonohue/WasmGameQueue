#include <bit>
#include <cstring>

#include "canonical_abi.hpp"
#include "check.hpp"

using namespace wgq::abi;

namespace {

struct VecMemory : GuestMemory {
    std::vector<std::uint8_t> bytes = std::vector<std::uint8_t>(8, 0);

    std::uint32_t realloc(std::size_t align, std::size_t size) override {
        std::size_t ptr = (bytes.size() + align - 1) / align * align;
        bytes.resize(ptr + size, 0);
        return static_cast<std::uint32_t>(ptr);
    }
    void write(std::uint32_t ptr, const void* data, std::size_t length) override {
        if (length > 0) std::memcpy(bytes.data() + ptr, data, length);
    }
};

Ty scalar() {
    return Ty::variant({Ty::of(Ty::Kind::Unit), Ty::of(Ty::Kind::Bool), Ty::of(Ty::Kind::S32), Ty::of(Ty::Kind::S64),
                        Ty::of(Ty::Kind::U32), Ty::of(Ty::Kind::U64), Ty::of(Ty::Kind::F32), Ty::of(Ty::Kind::F64),
                        Ty::of(Ty::Kind::String), Ty::list(Ty::of(Ty::Kind::U8))});
}

bool same(const Val& a, const Val& b) {
    if (a.num != b.num || a.str != b.str || a.bytes != b.bytes || a.disc != b.disc || a.items.size() != b.items.size()) {
        return false;
    }
    for (std::size_t i = 0; i < a.items.size(); ++i) {
        if (!same(a.items[i], b.items[i])) return false;
    }
    return true;
}

} // namespace

TEST("canonical abi layout matches the specification") {
    CHECK_EQ(size(scalar()), 16u);
    CHECK_EQ(alignment(scalar()), 8u);

    Ty schedule = Ty::variant({Ty::of(Ty::Kind::Unit), Ty::of(Ty::Kind::U64)});
    CHECK_EQ(size(schedule), 16u);
    CHECK_EQ(alignment(schedule), 8u);
    auto flat = flatten_all({schedule});
    CHECK_EQ(flat.size(), 2u);
    CHECK(flat[0] == CoreTy::I32 && flat[1] == CoreTy::I64);

    Ty option_u32 = Ty::option(Ty::of(Ty::Kind::U32));
    CHECK_EQ(size(option_u32), 8u);
    CHECK_EQ(alignment(option_u32), 4u);

    Ty record = Ty::record({Ty::of(Ty::Kind::String), Ty::option(Ty::of(Ty::Kind::U32))});
    CHECK_EQ(size(record), 16u);

    auto scalar_flat = flatten_all({scalar()});
    CHECK_EQ(scalar_flat.size(), 3u);
    CHECK(scalar_flat[0] == CoreTy::I32 && scalar_flat[1] == CoreTy::I64 && scalar_flat[2] == CoreTy::I32);
}

TEST("canonical abi store then load round trips") {
    Ty ty = Ty::record({Ty::of(Ty::Kind::String),
                        Ty::list(Ty::variant({scalar(), Ty::list(Ty::of(Ty::Kind::U32))})),
                        Ty::option(Ty::of(Ty::Kind::String)), Ty::list(Ty::of(Ty::Kind::U8))});
    Val val = Val::record({
        Val::string("hello"),
        Val::list({
            Val::case_of(0, Val::case_of(7, Val::number(std::bit_cast<std::uint64_t>(1.5)))),
            Val::case_of(0, Val::case_of(8, Val::string("x"))),
            Val::case_of(1, Val::list({Val::number(1), Val::number(2)})),
        }),
        Val::case_of(1, Val::string("actor")),
        Val::blob({1, 2, 3}),
    });

    VecMemory mem;
    std::uint32_t ptr = mem.realloc(alignment(ty), size(ty));
    store(mem, ty, val, ptr);
    Val loaded = load(mem.bytes.data(), mem.bytes.size(), ty, ptr);
    CHECK(same(loaded, val));
}

TEST("canonical abi load rejects out of bounds pointers") {
    Ty ty = Ty::of(Ty::Kind::String);
    VecMemory mem;
    std::uint32_t ptr = mem.realloc(4, 8);
    std::uint32_t bogus_ptr = 1000, bogus_len = 10;
    std::memcpy(mem.bytes.data() + ptr, &bogus_ptr, 4);
    std::memcpy(mem.bytes.data() + ptr + 4, &bogus_len, 4);
    bool threw = false;
    try {
        load(mem.bytes.data(), mem.bytes.size(), ty, ptr);
    } catch (const AbiError&) {
        threw = true;
    }
    CHECK(threw);
}

TEST("canonical abi lowers variants with joined payload types") {
    Ty ty = Ty::variant({Ty::of(Ty::Kind::F32), Ty::of(Ty::Kind::U64)});
    VecMemory mem;
    std::vector<CoreVal> out;
    lower_flat(mem, ty, Val::case_of(0, Val::number(std::bit_cast<std::uint32_t>(1.0f))), out);
    CHECK_EQ(out.size(), 2u);
    CHECK(out[0].ty == CoreTy::I32 && out[0].bits == 0);
    CHECK(out[1].ty == CoreTy::I64 && out[1].bits == std::bit_cast<std::uint32_t>(1.0f));
}
