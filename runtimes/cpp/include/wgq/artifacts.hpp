#pragma once

#include <filesystem>
#include <functional>
#include <map>
#include <memory>
#include <set>
#include <stdexcept>
#include <string>
#include <vector>

#include "wgq/protocol.hpp"
#include "wgq/result.hpp"

namespace wgq {

using ByteBuffer = std::vector<std::uint8_t>;
using SharedBytes = std::shared_ptr<const ByteBuffer>;

// Content-addressed resolver of logic components, static data packs and snapshots.
class ArtifactStore {
public:
    virtual ~ArtifactStore() = default;

    virtual Result<SharedBytes, LifecycleFailure> resolve_logic_component(const Sha256Digest& digest) const = 0;
    virtual Result<StructuredValue, LifecycleFailure> resolve_static_data(const Sha256Digest& digest) const = 0;
    virtual Result<SnapshotEnvelope, LifecycleFailure> resolve_snapshot(const Sha256Digest& digest) const = 0;
    // Returns an error message when the snapshot cannot be stored.
    virtual std::optional<std::string> store_snapshot(SnapshotEnvelope snapshot) = 0;
};

// In-memory SHA-256 content-addressed store. It serves both server-enforced trusted catalogs and
// self-contained replay archive bundles.
class ContentAddressedArtifactStore : public ArtifactStore {
public:
    explicit ContentAddressedArtifactStore(bool enforce_trusted_catalog = false)
        : enforce_trusted_catalog_(enforce_trusted_catalog) {}

    bool enforce_trusted_catalog() const { return enforce_trusted_catalog_; }

    Sha256Digest register_logic_component(ByteBuffer wasm_bytes, bool mark_trusted);
    // Returns the digest, or an error message when the payload is not canonical.
    Result<Sha256Digest, std::string> register_static_data(StructuredValue payload, bool mark_trusted);
    void allowlist_digest(const Sha256Digest& digest) { trusted_catalog_.insert(digest); }

    // Verifies every bundled artifact against its digest. Throws WireFormatError on a mismatch.
    void import_bundled_artifacts(std::span<const BundledArtifact> artifacts, bool mark_trusted);

    Result<SharedBytes, LifecycleFailure> resolve_logic_component(const Sha256Digest& digest) const override;
    Result<StructuredValue, LifecycleFailure> resolve_static_data(const Sha256Digest& digest) const override;
    Result<SnapshotEnvelope, LifecycleFailure> resolve_snapshot(const Sha256Digest& digest) const override;
    std::optional<std::string> store_snapshot(SnapshotEnvelope snapshot) override;

private:
    std::map<Sha256Digest, SharedBytes> components_;
    std::map<Sha256Digest, StructuredValue> static_data_;
    std::map<Sha256Digest, SnapshotEnvelope> snapshots_;
    std::set<Sha256Digest> trusted_catalog_;
    bool enforce_trusted_catalog_;
};

class CatalogError : public std::runtime_error {
public:
    using std::runtime_error::runtime_error;
};

struct CatalogLogicArtifact {
    std::string relative_file;
    Sha256Digest digest;
    SharedBytes wasm_bytes;
};

struct CatalogStaticDataPack {
    std::string id;
    std::string ns;
    SemVer schema_version;
    DataLoadMode mode = DataLoadMode::ReplaceAll;
    std::string relative_file;
    Sha256Digest digest;
    ByteBuffer encoded_payload_bytes;
    StructuredValue payload;
    std::map<std::string, std::string> metadata;

    std::string metadata_or(const std::string& key, const std::string& fallback) const;
    QueueCommandPayload to_load_command() const;
    StaticDataPack to_static_data_pack() const;
};

// Game-agnostic loader of `catalog.json` together with its `.wasm` component and canonical `.wgqv`
// static data packs. Every SHA-256 digest and structured value invariant is verified.
class ArtifactCatalog {
public:
    static constexpr const char* kDefaultManifestFile = "catalog.json";

    using FetchBytes = std::function<ByteBuffer(const std::string& relative_path)>;

    std::string game_id;
    CatalogLogicArtifact logic;
    std::vector<CatalogStaticDataPack> bootstrap_packs;
    std::vector<CatalogStaticDataPack> live_ops_overlays;

    // Throws CatalogError.
    static ArtifactCatalog load(const FetchBytes& fetch_bytes, const std::string& manifest_file = kDefaultManifestFile,
                                std::uint32_t max_arena_nodes = 65'536);
    static ArtifactCatalog load_from_directory(const std::filesystem::path& artifacts_dir);

    const std::vector<CatalogStaticDataPack>& all_static_data_packs() const { return all_packs_; }
    const CatalogStaticDataPack* find_pack_by_id(const std::string& id) const;
    const CatalogStaticDataPack* find_overlay_by_id(const std::string& id) const;
    const CatalogStaticDataPack* find_pack_by_digest(const Sha256Digest& digest) const;
    const CatalogStaticDataPack* find_overlay_by_digest(const Sha256Digest& digest) const;

    std::shared_ptr<ContentAddressedArtifactStore> create_artifact_store(bool enforce_trusted_catalog,
                                                                         bool mark_trusted) const;
    std::vector<QueueCommandPayload> create_bootstrap_static_data_commands() const;
    std::vector<BundledArtifact> build_bundled_artifacts() const;

private:
    std::vector<CatalogStaticDataPack> all_packs_;
};

} // namespace wgq
