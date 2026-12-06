#include "wgq/artifacts.hpp"

#include <algorithm>
#include <format>
#include <fstream>
#include <sstream>

#include "wgq/json.hpp"
#include "wgq/wire.hpp"

namespace wgq {

// --- ContentAddressedArtifactStore ---------------------------------------------------------------

Sha256Digest ContentAddressedArtifactStore::register_logic_component(ByteBuffer wasm_bytes, bool mark_trusted) {
    Sha256Digest digest = CanonicalHasher::hash_wasm_bytes(wasm_bytes);
    components_[digest] = std::make_shared<const ByteBuffer>(std::move(wasm_bytes));
    if (mark_trusted) trusted_catalog_.insert(digest);
    return digest;
}

Result<Sha256Digest, std::string> ContentAddressedArtifactStore::register_static_data(StructuredValue payload,
                                                                                      bool mark_trusted) {
    if (auto err = payload.validate_canonical(65'536)) return Result<Sha256Digest, std::string>::err(*err);
    Sha256Digest digest = CanonicalHasher::hash_structured_value(payload);
    static_data_[digest] = std::move(payload);
    if (mark_trusted) trusted_catalog_.insert(digest);
    return Result<Sha256Digest, std::string>::ok(digest);
}

void ContentAddressedArtifactStore::import_bundled_artifacts(std::span<const BundledArtifact> artifacts,
                                                             bool mark_trusted) {
    for (const BundledArtifact& artifact : artifacts) {
        switch (artifact.kind) {
        case BundledArtifactKind::WasmComponent: {
            Sha256Digest actual = CanonicalHasher::hash_wasm_bytes(artifact.payload_bytes);
            if (actual != artifact.digest) {
                throw WireFormatError(std::format("Bundled WASM component digest mismatch: expected {}, computed {}.",
                                                  artifact.digest.to_hex(), actual.to_hex()));
            }
            components_[actual] = std::make_shared<const ByteBuffer>(artifact.payload_bytes);
            if (mark_trusted) trusted_catalog_.insert(actual);
            break;
        }
        case BundledArtifactKind::StaticDataValue: {
            StructuredValue value = WireCodec::decode_structured_value_payload(artifact.payload_bytes, 65'536);
            Sha256Digest actual = CanonicalHasher::hash_structured_value(value);
            if (actual != artifact.digest) {
                throw WireFormatError(std::format("Bundled static data digest mismatch: expected {}, computed {}.",
                                                  artifact.digest.to_hex(), actual.to_hex()));
            }
            static_data_[actual] = std::move(value);
            if (mark_trusted) trusted_catalog_.insert(actual);
            break;
        }
        case BundledArtifactKind::Snapshot: {
            SnapshotEnvelope snapshot = WireCodec::decode_snapshot(artifact.payload_bytes);
            if (snapshot.snapshot_digest != artifact.digest) {
                throw WireFormatError(std::format("Bundled snapshot digest mismatch: expected {}, computed {}.",
                                                  artifact.digest.to_hex(), snapshot.snapshot_digest.to_hex()));
            }
            snapshots_[snapshot.snapshot_digest] = std::move(snapshot);
            break;
        }
        }
    }
}

Result<SharedBytes, LifecycleFailure>
ContentAddressedArtifactStore::resolve_logic_component(const Sha256Digest& digest) const {
    using R = Result<SharedBytes, LifecycleFailure>;
    if (enforce_trusted_catalog_ && !trusted_catalog_.contains(digest)) {
        return R::err({"UntrustedLogicDigest", std::format("Logic digest {} is not in the trusted catalog.", digest.to_hex())});
    }
    auto it = components_.find(digest);
    if (it == components_.end()) {
        return R::err({"MissingLogicArtifact", std::format("Logic component {} was not found.", digest.to_hex())});
    }
    return R::ok(it->second);
}

Result<StructuredValue, LifecycleFailure>
ContentAddressedArtifactStore::resolve_static_data(const Sha256Digest& digest) const {
    using R = Result<StructuredValue, LifecycleFailure>;
    if (enforce_trusted_catalog_ && !trusted_catalog_.contains(digest)) {
        return R::err({"UntrustedStaticDataDigest",
                       std::format("Static data digest {} is not in the trusted catalog.", digest.to_hex())});
    }
    auto it = static_data_.find(digest);
    if (it == static_data_.end()) {
        return R::err({"MissingStaticDataArtifact", std::format("Static data pack {} was not found.", digest.to_hex())});
    }
    return R::ok(it->second);
}

Result<SnapshotEnvelope, LifecycleFailure>
ContentAddressedArtifactStore::resolve_snapshot(const Sha256Digest& digest) const {
    using R = Result<SnapshotEnvelope, LifecycleFailure>;
    auto it = snapshots_.find(digest);
    if (it == snapshots_.end()) {
        return R::err({"MissingSnapshotArtifact", std::format("Snapshot {} was not found.", digest.to_hex())});
    }
    return R::ok(it->second);
}

std::optional<std::string> ContentAddressedArtifactStore::store_snapshot(SnapshotEnvelope snapshot) {
    Sha256Digest computed = CanonicalHasher::compute_snapshot_digest(snapshot);
    if (computed != snapshot.snapshot_digest) {
        return std::format("Snapshot digest mismatch: expected {}, got {}.", computed.to_hex(),
                           snapshot.snapshot_digest.to_hex());
    }
    Sha256Digest key = snapshot.snapshot_digest;
    snapshots_[key] = std::move(snapshot);
    return std::nullopt;
}

// --- Catalog -----------------------------------------------------------------------------------

std::string CatalogStaticDataPack::metadata_or(const std::string& key, const std::string& fallback) const {
    auto it = metadata.find(key);
    return it == metadata.end() ? fallback : it->second;
}

QueueCommandPayload CatalogStaticDataPack::to_load_command() const {
    return LoadStaticDataCmd{ns, schema_version, digest, mode};
}

StaticDataPack CatalogStaticDataPack::to_static_data_pack() const {
    return StaticDataPack{ns, schema_version, digest, mode, payload};
}

namespace {

std::string require_str(const JsonValue& obj, const std::string& key, const std::string& context) {
    const JsonValue* v = obj.find(key);
    if (!v || !v->is_string() || v->string.empty()) {
        throw CatalogError(std::format("Missing required string property '{}' in {}.", key, context));
    }
    return v->string;
}

Sha256Digest parse_digest(const std::string& hex, const std::string& context) {
    try {
        return Sha256Digest::parse_hex(hex);
    } catch (const std::invalid_argument& e) {
        throw CatalogError(std::format("Invalid SHA-256 digest in '{}': {}", context, e.what()));
    }
}

std::vector<CatalogStaticDataPack> parse_pack_array(const JsonValue& section, const std::string& section_name,
                                                    const ArtifactCatalog::FetchBytes& fetch_bytes,
                                                    std::uint32_t max_arena_nodes) {
    if (!section.is_array()) {
        throw CatalogError(std::format("Catalog section '{}' must be a JSON array.", section_name));
    }
    static const char* kReserved[] = {"id", "namespace", "schemaVersion", "mode", "file", "sha256", "metadata"};

    std::vector<CatalogStaticDataPack> out;
    for (const JsonValue& item : section.items) {
        if (!item.is_object()) {
            throw CatalogError(std::format("Catalog section '{}' entries must be JSON objects.", section_name));
        }
        CatalogStaticDataPack pack;
        pack.id = require_str(item, "id", section_name);
        pack.ns = require_str(item, "namespace", pack.id);
        try {
            pack.schema_version = SemVer::parse(require_str(item, "schemaVersion", pack.id));
            pack.mode = parse_data_load_mode(require_str(item, "mode", pack.id));
        } catch (const std::invalid_argument& e) {
            throw CatalogError(e.what());
        }
        pack.relative_file = require_str(item, "file", pack.id);
        Sha256Digest expected = parse_digest(require_str(item, "sha256", pack.id), pack.id + ".sha256");

        for (const auto& [key, value] : item.members) {
            if (key == "metadata") {
                if (value.is_object()) {
                    for (const auto& [mk, mv] : value.members) {
                        if (mv.is_string()) pack.metadata[mk] = mv.string;
                    }
                }
            } else if (value.is_string() && std::none_of(std::begin(kReserved), std::end(kReserved),
                                                         [&](const char* r) { return key == r; })) {
                pack.metadata[key] = value.string;
            }
        }

        pack.encoded_payload_bytes = fetch_bytes(pack.relative_file);
        try {
            pack.payload = WireCodec::decode_structured_value_payload(pack.encoded_payload_bytes, max_arena_nodes);
        } catch (const WireFormatError& e) {
            throw CatalogError(std::format("Wire format error: {}", e.what()));
        }
        pack.digest = CanonicalHasher::hash_structured_value(pack.payload);
        if (pack.digest != expected) {
            throw CatalogError(std::format(
                "Static data pack '{}' digest mismatch for '{}': catalog expected {}, computed {}.", pack.id,
                pack.relative_file, expected.to_hex(), pack.digest.to_hex()));
        }
        out.push_back(std::move(pack));
    }
    return out;
}

ByteBuffer read_safe_relative_file(const std::filesystem::path& root, const std::string& relative_path) {
    namespace fs = std::filesystem;
    if (relative_path.find_first_not_of(" \t\r\n") == std::string::npos) {
        throw CatalogError("Catalog artifact path must not be empty.");
    }
    fs::path rel(relative_path);
    if (rel.is_absolute() || rel.has_root_name() || rel.has_root_directory()) {
        throw CatalogError(std::format("Catalog artifact path '{}' must be relative.", relative_path));
    }
    for (const fs::path& part : rel) {
        if (part == "..") {
            throw CatalogError(std::format("Catalog artifact path '{}' escapes root directory.", relative_path));
        }
    }

    std::error_code ec;
    fs::path canonical = fs::canonical(root / rel, ec);
    if (ec) {
        throw CatalogError(std::format("Catalog artifact file '{}' could not be opened: {}", relative_path, ec.message()));
    }
    auto [root_end, canonical_end] = std::mismatch(root.begin(), root.end(), canonical.begin(), canonical.end());
    if (root_end != root.end()) {
        throw CatalogError(std::format("Catalog artifact path '{}' escapes root directory.", relative_path));
    }

    std::ifstream in(canonical, std::ios::binary);
    if (!in) throw CatalogError(std::format("I/O error: could not read '{}'.", relative_path));
    return ByteBuffer(std::istreambuf_iterator<char>(in), std::istreambuf_iterator<char>());
}

} // namespace

ArtifactCatalog ArtifactCatalog::load(const FetchBytes& fetch_bytes, const std::string& manifest_file,
                                      std::uint32_t max_arena_nodes) {
    ByteBuffer manifest_bytes = fetch_bytes(manifest_file);
    JsonValue root;
    try {
        root = parse_json(std::string_view(reinterpret_cast<const char*>(manifest_bytes.data()), manifest_bytes.size()));
    } catch (const JsonError& e) {
        throw CatalogError(std::format("JSON parse error: {}", e.what()));
    }
    if (!root.is_object()) throw CatalogError("Catalog manifest root must be a JSON object.");

    ArtifactCatalog catalog;
    catalog.game_id = require_str(root, "gameId", "catalog manifest");

    const JsonValue* logic = root.find("logic");
    if (!logic || !logic->is_object()) throw CatalogError("Catalog manifest missing 'logic' object.");
    std::string logic_file = require_str(*logic, "file", "logic");
    Sha256Digest expected_logic = parse_digest(require_str(*logic, "sha256", "logic"), "logic.sha256");
    ByteBuffer wasm_bytes = fetch_bytes(logic_file);
    Sha256Digest actual_logic = CanonicalHasher::hash_wasm_bytes(wasm_bytes);
    if (actual_logic != expected_logic) {
        throw CatalogError(std::format("WASM logic digest mismatch for '{}': catalog expected {}, computed {}.",
                                       logic_file, expected_logic.to_hex(), actual_logic.to_hex()));
    }
    catalog.logic = {logic_file, actual_logic, std::make_shared<const ByteBuffer>(std::move(wasm_bytes))};

    if (const JsonValue* v = root.find("bootstrapPacks")) {
        catalog.bootstrap_packs = parse_pack_array(*v, "bootstrapPacks", fetch_bytes, max_arena_nodes);
    }
    if (const JsonValue* v = root.find("liveOpsOverlays")) {
        catalog.live_ops_overlays = parse_pack_array(*v, "liveOpsOverlays", fetch_bytes, max_arena_nodes);
    }

    catalog.all_packs_ = catalog.bootstrap_packs;
    catalog.all_packs_.insert(catalog.all_packs_.end(), catalog.live_ops_overlays.begin(), catalog.live_ops_overlays.end());

    std::set<std::string> ids;
    for (const auto& pack : catalog.all_packs_) {
        if (!ids.insert(pack.id).second) {
            throw CatalogError(std::format("Duplicate static data pack id '{}' in catalog manifest.", pack.id));
        }
    }
    return catalog;
}

ArtifactCatalog ArtifactCatalog::load_from_directory(const std::filesystem::path& artifacts_dir) {
    std::error_code ec;
    std::filesystem::path root = std::filesystem::canonical(artifacts_dir, ec);
    if (ec || !std::filesystem::is_directory(root)) {
        throw CatalogError(std::format("Artifact catalog path '{}' is not a directory.", artifacts_dir.string()));
    }
    return load([&root](const std::string& rel) { return read_safe_relative_file(root, rel); });
}

const CatalogStaticDataPack* ArtifactCatalog::find_pack_by_id(const std::string& id) const {
    for (const auto& pack : all_packs_) {
        if (pack.id == id) return &pack;
    }
    return nullptr;
}

const CatalogStaticDataPack* ArtifactCatalog::find_overlay_by_id(const std::string& id) const {
    for (const auto& pack : live_ops_overlays) {
        if (pack.id == id) return &pack;
    }
    return nullptr;
}

const CatalogStaticDataPack* ArtifactCatalog::find_pack_by_digest(const Sha256Digest& digest) const {
    for (const auto& pack : all_packs_) {
        if (pack.digest == digest) return &pack;
    }
    return nullptr;
}

const CatalogStaticDataPack* ArtifactCatalog::find_overlay_by_digest(const Sha256Digest& digest) const {
    for (const auto& pack : live_ops_overlays) {
        if (pack.digest == digest) return &pack;
    }
    return nullptr;
}

std::shared_ptr<ContentAddressedArtifactStore> ArtifactCatalog::create_artifact_store(bool enforce_trusted_catalog,
                                                                                    bool mark_trusted) const {
    auto store = std::make_shared<ContentAddressedArtifactStore>(enforce_trusted_catalog);
    store->register_logic_component(*logic.wasm_bytes, mark_trusted);
    for (const auto& pack : all_packs_) {
        auto registered = store->register_static_data(pack.payload, mark_trusted);
        if (registered.is_err()) throw CatalogError("Verified catalog pack must be canonical: " + registered.error());
    }
    return store;
}

std::vector<QueueCommandPayload> ArtifactCatalog::create_bootstrap_static_data_commands() const {
    std::vector<QueueCommandPayload> out;
    for (const auto& pack : bootstrap_packs) out.push_back(pack.to_load_command());
    return out;
}

std::vector<BundledArtifact> ArtifactCatalog::build_bundled_artifacts() const {
    std::vector<BundledArtifact> out;
    out.push_back({BundledArtifactKind::WasmComponent, logic.digest, *logic.wasm_bytes});
    for (const auto& pack : all_packs_) {
        out.push_back({BundledArtifactKind::StaticDataValue, pack.digest, pack.encoded_payload_bytes});
    }
    return out;
}

} // namespace wgq
