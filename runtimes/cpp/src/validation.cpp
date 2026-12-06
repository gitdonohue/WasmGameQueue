#include <algorithm>
#include <cctype>
#include <cstring>
#include <format>

#include "wgq/sandbox.hpp"

namespace wgq {

namespace {

using Bytes = std::span<const std::uint8_t>;
using Failure = std::optional<LifecycleFailure>;

constexpr std::uint8_t kWasmMagic[4] = {0x00, 'a', 's', 'm'};
constexpr std::uint8_t kCoreVersion[4] = {0x01, 0x00, 0x00, 0x00};
constexpr std::uint8_t kComponentVersion[4] = {0x0d, 0x00, 0x01, 0x00};

bool equals(Bytes a, const std::uint8_t (&b)[4]) { return a.size() >= 4 && std::memcmp(a.data(), b, 4) == 0; }

LifecycleFailure fail(const char* code, std::string message) { return LifecycleFailure{code, std::move(message)}; }

std::optional<std::uint32_t> read_leb128_u32(Bytes span, std::size_t& offset) {
    std::uint32_t result = 0;
    std::uint32_t shift = 0;
    for (int i = 0; i < 5; ++i) {
        if (offset >= span.size()) return std::nullopt;
        std::uint8_t b = span[offset++];
        result |= static_cast<std::uint32_t>(b & 0x7f) << shift;
        if ((b & 0x80) == 0) return result;
        shift += 7;
    }
    return std::nullopt;
}

std::optional<std::string> read_utf8_name(Bytes span, std::size_t& offset) {
    auto len = read_leb128_u32(span, offset);
    if (!len) return std::nullopt;
    if (*len > span.size() - offset) return std::nullopt;
    std::string s(reinterpret_cast<const char*>(span.data() + offset), *len);
    offset += *len;
    return s;
}

bool is_forbidden_ambient_namespace(const std::string& module_name) {
    std::string lower = module_name;
    std::transform(lower.begin(), lower.end(), lower.begin(), [](unsigned char c) { return std::tolower(c); });
    return lower.starts_with("wasi:") || lower == "wasi_snapshot_preview1" || lower == "wasi_unstable";
}

Failure skip_limits(Bytes section, std::size_t& offset) {
    auto flags = read_leb128_u32(section, offset);
    if (!flags) return fail("MalformedWasmBinary", "Invalid limits flags.");
    if (*flags & 0x02) {
        return fail("ForbiddenSharedMemory", "Shared linear memory (WASM threads) is prohibited in deterministic execution.");
    }
    if (*flags & 0x04) {
        return fail("ForbiddenMemory64", "64-bit linear memory (memory64) is outside the deterministic execution profile.");
    }
    if (!read_leb128_u32(section, offset)) return fail("MalformedWasmBinary", "Invalid limits minimum.");
    if ((*flags & 0x01) && !read_leb128_u32(section, offset)) return fail("MalformedWasmBinary", "Invalid limits maximum.");
    return std::nullopt;
}

Failure validate_core_imports(Bytes section) {
    std::size_t offset = 0;
    auto count = read_leb128_u32(section, offset);
    if (!count) return fail("MalformedWasmBinary", "Invalid core import count.");

    for (std::uint32_t i = 0; i < *count; ++i) {
        auto module_name = read_utf8_name(section, offset);
        if (!module_name) return fail("MalformedWasmBinary", "Invalid core import module name.");
        auto field_name = read_utf8_name(section, offset);
        if (!field_name) return fail("MalformedWasmBinary", "Invalid core import field name.");
        if (offset >= section.size()) return fail("MalformedWasmBinary", "Invalid core import entry.");

        if (is_forbidden_ambient_namespace(*module_name)) {
            return fail("ForbiddenWasiImport", std::format("Forbidden ambient/WASI import '{}::{}'.", *module_name, *field_name));
        }

        std::uint8_t kind = section[offset++];
        switch (kind) {
        case 0x00:
            if (!read_leb128_u32(section, offset)) return fail("MalformedWasmBinary", "Invalid func import index.");
            break;
        case 0x01:
            if (offset >= section.size()) return fail("MalformedWasmBinary", "Invalid table import.");
            offset += 1; // reftype
            if (auto f = skip_limits(section, offset)) return f;
            break;
        case 0x02:
            if (auto f = skip_limits(section, offset)) return f;
            break;
        case 0x03:
            offset += 2;
            if (offset > section.size()) return fail("MalformedWasmBinary", "Invalid global import.");
            break;
        default: return std::nullopt;
        }
    }
    return std::nullopt;
}

Failure validate_core_memories(Bytes section) {
    std::size_t offset = 0;
    auto count = read_leb128_u32(section, offset);
    if (!count) return fail("MalformedWasmBinary", "Invalid memory count.");
    for (std::uint32_t i = 0; i < *count; ++i) {
        if (auto f = skip_limits(section, offset)) return f;
    }
    return std::nullopt;
}

Failure validate_core_module_sections(Bytes body, bool check_imports) {
    std::size_t offset = 0;
    while (offset < body.size()) {
        std::uint8_t section_id = body[offset++];
        auto size = read_leb128_u32(body, offset);
        if (!size) return fail("MalformedWasmBinary", "Invalid section size in core WebAssembly module.");
        if (*size > body.size() - offset) return fail("MalformedWasmBinary", "Invalid section bounds in core WebAssembly module.");
        Bytes section = body.subspan(offset, *size);
        offset += *size;

        if (section_id == 2 && check_imports) {
            if (auto f = validate_core_imports(section)) return f;
        } else if (section_id == 5) {
            if (auto f = validate_core_memories(section)) return f;
        }
    }
    return std::nullopt;
}

Failure validate_root_component_imports(Bytes payload) {
    std::size_t offset = 0;
    auto count = read_leb128_u32(payload, offset);
    if (!count) return fail("MalformedComponentBinary", "Invalid component import count.");
    if (*count == 0) return std::nullopt;

    auto peek_name = [&]() -> std::optional<std::string> {
        if (offset >= payload.size()) return std::nullopt;
        std::uint8_t discriminant = payload[offset++];
        if (discriminant != 0x00 && discriminant != 0x01) return std::nullopt;
        return read_utf8_name(payload, offset);
    };

    // wit-component emits one pure type-only instance import for `use types.{...}`; any other import is forbidden.
    std::optional<std::string> first = peek_name();
    if (*count == 1 && first && (*first == "wasm-game-queue:core/types@0.1.0" || *first == "wasm-game-queue:core/types")) {
        return std::nullopt;
    }
    if (*count == 1) {
        return fail("ForbiddenHostImport",
                    std::format("Guest component declares forbidden host import '{}'; game-component world permits zero host "
                                "function imports.",
                                first.value_or("<unknown>")));
    }
    return fail("ForbiddenHostImport",
                std::format("Guest component declares {} host imports (first: '{}'); game-component world permits zero host "
                            "function imports.",
                            *count, first.value_or("<unknown>")));
}

Failure validate_component_sections(Bytes body, bool is_root) {
    std::size_t offset = 0;
    while (offset < body.size()) {
        std::uint8_t section_id = body[offset++];
        auto size = read_leb128_u32(body, offset);
        if (!size) return fail("MalformedComponentBinary", "Invalid section size in WebAssembly Component.");
        if (*size > body.size() - offset) return fail("MalformedComponentBinary", "Invalid section bounds in WebAssembly Component.");
        Bytes payload = body.subspan(offset, *size);
        offset += *size;

        switch (section_id) {
        case 1:
            if (payload.size() < 8 || !equals(payload, kWasmMagic) || !equals(payload.subspan(4), kCoreVersion)) {
                return fail("MalformedWasmBinary", "Invalid embedded core WebAssembly module.");
            }
            if (auto f = validate_core_module_sections(payload.subspan(8), false)) return f;
            break;
        case 4:
            if (payload.size() < 8 || !equals(payload, kWasmMagic) || !equals(payload.subspan(4), kComponentVersion)) {
                return fail("MalformedComponentBinary", "Invalid nested WebAssembly Component.");
            }
            if (auto f = validate_component_sections(payload.subspan(8), false)) return f;
            break;
        case 10:
            if (is_root) {
                if (auto f = validate_root_component_imports(payload)) return f;
            }
            break;
        default: break;
        }
    }
    return std::nullopt;
}

} // namespace

std::optional<LifecycleFailure> WasmDeterministicValidator::validate(std::span<const std::uint8_t> wasm_bytes) {
    if (wasm_bytes.size() < 8 || !equals(wasm_bytes, kWasmMagic)) {
        return fail("InvalidWasmMagic", "Binary does not start with the \\0asm WebAssembly header.");
    }
    Bytes version = wasm_bytes.subspan(4, 4);
    if (equals(version, kComponentVersion)) return validate_component_sections(wasm_bytes.subspan(8), true);
    if (equals(version, kCoreVersion)) return validate_core_module_sections(wasm_bytes.subspan(8), true);
    return fail("UnsupportedWasmHeaderVersion",
                std::format("Unsupported WebAssembly header version bytes: {:02x}{:02x}{:02x}{:02x}.", version[0],
                            version[1], version[2], version[3]));
}

Result<std::vector<std::span<const std::uint8_t>>, LifecycleFailure>
extract_core_modules(std::span<const std::uint8_t> component) {
    using R = Result<std::vector<std::span<const std::uint8_t>>, LifecycleFailure>;
    if (component.size() < 8 || !equals(component.subspan(4), kComponentVersion)) {
        return R::err(fail("ComponentInstantiationFailed", "The logic artifact is not a WebAssembly component."));
    }
    std::vector<Bytes> modules;
    std::size_t offset = 8;
    while (offset < component.size()) {
        std::uint8_t id = component[offset++];
        auto size = read_leb128_u32(component, offset);
        if (!size || *size > component.size() - offset) {
            return R::err(fail("ComponentInstantiationFailed", "Component section exceeds the binary."));
        }
        // Nested components hold no code of their own; the validator has already rejected core imports.
        if (id == 1) modules.push_back(component.subspan(offset, *size));
        offset += *size;
    }
    return R::ok(std::move(modules));
}

} // namespace wgq
