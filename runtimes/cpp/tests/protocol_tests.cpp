#include <string>

#include "check.hpp"
#include "wgq/artifacts.hpp"
#include "wgq/json.hpp"
#include "wgq/sandbox.hpp"
#include "wgq/sha256.hpp"
#include "wgq/wire.hpp"

using namespace wgq;

namespace {

std::span<const std::uint8_t> bytes_of(const std::string& s) {
    return {reinterpret_cast<const std::uint8_t*>(s.data()), s.size()};
}

std::string sha_hex(const std::string& text) { return Sha256Digest::compute(bytes_of(text)).to_hex(); }

StructuredValue sample_value() {
    return ValueTree::mapping({
                                  {"zeta", ValueTree::u64(7)},
                                  {"alpha", ValueTree::sequence({ValueTree::s32(-3), ValueTree::f64(1.5), ValueTree::boolean(true)})},
                                  {"name", ValueTree::string("h\xC3\xA9llo")},
                                  {"blob", ValueTree::blob({1, 2, 3})},
                                  {"tag", ValueTree::tagged("t", ValueTree::none())},
                              })
        .build();
}

} // namespace

TEST("sha256 matches the FIPS 180-4 vectors") {
    CHECK_EQ(sha_hex(""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
    CHECK_EQ(sha_hex("abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    CHECK_EQ(sha_hex("abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
             "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1");
    CHECK_EQ(sha_hex(std::string(1000, 'a')), "41edece42d63e8d9bf515a9ba6932e1c20cbc9f5a5d134645adb5db1b9737ea3");
}

TEST("digest hex and byte round trips") {
    Sha256Digest digest = Sha256Digest::compute(bytes_of("abc"));
    CHECK_EQ(Sha256Digest::parse_hex(digest.to_hex()), digest);
    CHECK_EQ(Sha256Digest::from_bytes(digest.to_bytes()), digest);
    bool threw = false;
    try {
        Sha256Digest::parse_hex("zz");
    } catch (const std::invalid_argument&) {
        threw = true;
    }
    CHECK(threw);
}

TEST("value tree builds canonical arenas with sorted keys") {
    StructuredValue value = sample_value();
    CHECK(!value.validate_canonical(65'536).has_value());
    CHECK_EQ(value.nodes[0].kind, ValueNode::Kind::Mapping);
    CHECK_EQ(value.nodes[0].mapping[0].key, "alpha");
    CHECK_EQ(value.nodes[0].mapping[4].key, "zeta");
    CHECK_EQ(value.get_u64(0, "zeta").value_or(0), 7u);
    CHECK_EQ(value.get_str(0, "name").value_or(""), "h\xC3\xA9llo");
    CHECK(!value.get_str(0, "missing").has_value());
}

TEST("validation rejects non canonical arenas") {
    StructuredValue backward;
    backward.nodes.push_back(ValueNode::of_sequence({0}));
    CHECK(backward.validate_canonical(16).has_value());

    StructuredValue aliased;
    aliased.nodes.push_back(ValueNode::of_sequence({1, 1}));
    aliased.nodes.push_back(ValueNode::of_scalar(ScalarValue::u32(1)));
    CHECK(aliased.validate_canonical(16).has_value());

    StructuredValue unreferenced;
    unreferenced.nodes.push_back(ValueNode::of_scalar(ScalarValue::u32(1)));
    unreferenced.nodes.push_back(ValueNode::of_scalar(ScalarValue::u32(2)));
    CHECK(unreferenced.validate_canonical(16).has_value());

    StructuredValue unsorted;
    unsorted.nodes.push_back(ValueNode::of_mapping({{"b", 1}, {"a", 2}}));
    unsorted.nodes.push_back(ValueNode::of_scalar(ScalarValue::u32(1)));
    unsorted.nodes.push_back(ValueNode::of_scalar(ScalarValue::u32(2)));
    CHECK(unsorted.validate_canonical(16).has_value());

    CHECK(sample_value().validate_canonical(2).has_value());
}

TEST("nan floats are canonicalized") {
    CHECK_EQ(ScalarValue::f32(std::numeric_limits<float>::quiet_NaN()).bits, kCanonicalQuietNanF32Bits);
    CHECK_EQ(ScalarValue::f64(-std::numeric_limits<double>::quiet_NaN()).bits, kCanonicalQuietNanF64Bits);
    CHECK_EQ(ScalarValue::f64(-0.0).bits, 0x8000000000000000ull);
}

TEST("command queue round trips with bundled artifacts") {
    ExecutionProfile profile;
    profile.fuel_per_call = std::nullopt;
    std::vector<CommandEnvelope> commands = {
        {0, 0, InitSessionCmd{"session", 42, profile, StructuredValue::empty()}},
        {1, 0, LoadLogicCmd{Sha256Digest::compute(bytes_of("logic"))}},
        {2, 5, LoadStaticDataCmd{"ns", {1, 2, 3}, Sha256Digest::compute(bytes_of("data")), DataLoadMode::Overlay}},
        {3, 6, RemoveStaticDataCmd{"ns"}},
        {4, 7, DomainCmd{std::string("actor"), "farm.plant", sample_value()}},
        {5, 8, AdvanceClockCmd{}},
        {6, 9, UpgradeLogicCmd{Sha256Digest::compute(bytes_of("next")), sample_value()}},
        {7, 10, CreateSnapshotCmd{}},
        {8, 11, RestoreSnapshotCmd{Sha256Digest::compute(bytes_of("snap"))}},
        {9, 12, AssertStateHashCmd{Sha256Digest::compute(bytes_of("state"))}},
    };
    std::vector<BundledArtifact> artifacts = {
        {BundledArtifactKind::WasmComponent, Sha256Digest::compute(bytes_of("x")), {'x'}},
    };

    auto encoded = WireCodec::encode_command_queue(commands, artifacts);
    auto decoded = WireCodec::decode_command_queue(encoded, 65'536);
    CHECK(decoded.commands == commands);
    CHECK(decoded.bundled_artifacts == artifacts);

    auto truncated = std::vector<std::uint8_t>(encoded.begin(), encoded.end() - 1);
    bool threw = false;
    try {
        WireCodec::decode_command_queue(truncated, 65'536);
    } catch (const WireFormatError&) {
        threw = true;
    }
    CHECK(threw);
}

TEST("response queue round trips") {
    ResponseEnvelope applied;
    applied.sequence = 3;
    applied.logical_tick = 99;
    applied.scheduled_steps.push_back({50, {{"crop.matured", sample_value()}}});
    applied.status = OutcomeStatus::Applied;
    applied.payload = DomainAppliedPayload{sample_value(), {{"crop.sold", StructuredValue::empty()}}};
    applied.next_event_tick = 120;
    applied.post_state_digest = Sha256Digest::compute(bytes_of("state"));
    applied.rolling_transcript_digest = Sha256Digest::compute(bytes_of("transcript"));

    ResponseEnvelope rejected = applied;
    rejected.status = OutcomeStatus::DomainRejected;
    rejected.payload = DomainRejectedPayload{{"NO_COINS", "Not enough coins.", sample_value()}};
    rejected.next_event_tick = std::nullopt;
    rejected.post_state_digest = std::nullopt;

    ResponseEnvelope ack = applied;
    ack.payload = ControlAckPayload{QueueCommandKind::LoadLogic, ComponentDescriptor{"game", {1, 0, 0}, {1, 0, 0}},
                                    Sha256Digest::compute(bytes_of("snap"))};

    ResponseEnvelope fault = applied;
    fault.status = OutcomeStatus::TrapFault;
    fault.payload = TrapFaultPayload{CanonicalTrapCode::OutOfFuel, 77};

    std::vector<ResponseEnvelope> responses = {applied, rejected, ack, fault};
    auto decoded = WireCodec::decode_response_queue(WireCodec::encode_response_queue(responses), 65'536);
    CHECK(decoded == responses);
}

TEST("snapshots verify their outer digest") {
    SnapshotEnvelope snapshot;
    snapshot.session_id = "s";
    snapshot.sequence = 12;
    snapshot.logical_tick = 345;
    snapshot.next_event_tick = 400;
    snapshot.logic_digest = Sha256Digest::compute(bytes_of("logic"));
    snapshot.logic_version = {1, 2, 3};
    snapshot.static_data_manifest.push_back({"ns", {1, 0, 0}, DataLoadMode::ReplaceAll, Sha256Digest::compute(bytes_of("d"))});
    snapshot.guest_snapshot.schema_version = {1, 0, 0};
    snapshot.guest_snapshot.tick = 345;
    snapshot.guest_snapshot.schedule = EventSchedule::after(55);
    snapshot.guest_snapshot.structured_state = sample_value();
    snapshot.guest_snapshot.auxiliary_blob = {9, 9};
    snapshot.snapshot_digest = CanonicalHasher::compute_snapshot_digest(snapshot);

    auto encoded = WireCodec::encode_snapshot(snapshot);
    CHECK(WireCodec::decode_snapshot(encoded) == snapshot);

    encoded[encoded.size() / 2] ^= 0x01;
    bool threw = false;
    try {
        WireCodec::decode_snapshot(encoded);
    } catch (const WireFormatError&) {
        threw = true;
    }
    CHECK(threw);
}

TEST("artifact store enforces the trusted catalog and verifies bundles") {
    ContentAddressedArtifactStore store(true);
    Sha256Digest trusted = store.register_logic_component({1, 2, 3}, true);
    Sha256Digest untrusted = store.register_logic_component({4, 5, 6}, false);
    CHECK(store.resolve_logic_component(trusted).is_ok());
    CHECK_EQ(store.resolve_logic_component(untrusted).error().code, "UntrustedLogicDigest");
    CHECK_EQ(store.resolve_logic_component(Sha256Digest{}).error().code, "UntrustedLogicDigest");

    BundledArtifact forged{BundledArtifactKind::WasmComponent, trusted, {7, 7, 7}};
    bool threw = false;
    try {
        store.import_bundled_artifacts(std::span<const BundledArtifact>(&forged, 1), true);
    } catch (const WireFormatError&) {
        threw = true;
    }
    CHECK(threw);
}

TEST("json parser handles escapes, surrogate pairs and errors") {
    JsonValue v = parse_json(R"({"a":[1,2.5,true,null],"s":"\u00e9\ud83c\udf3e\n","o":{"k":"v"}})");
    CHECK(v.is_object());
    CHECK_EQ(v.find("a")->items.size(), 4u);
    CHECK_EQ(v.find("a")->items[1].number, 2.5);
    CHECK_EQ(v.find("s")->string, "\xC3\xA9\xF0\x9F\x8C\xBE\n");
    CHECK_EQ(v.find("o")->find("k")->string, "v");

    bool threw = false;
    try {
        parse_json("{\"a\":");
    } catch (const JsonError&) {
        threw = true;
    }
    CHECK(threw);
}

TEST("deterministic validator rejects WASI imports and accepts clean modules") {
    std::vector<std::uint8_t> clean = {0x00, 'a', 's', 'm', 1, 0, 0, 0};
    CHECK(!WasmDeterministicValidator::validate(clean).has_value());

    std::vector<std::uint8_t> wasi = {0x00, 'a', 's', 'm', 1, 0, 0, 0, 0x01, 0x04, 0x01, 0x60, 0x00, 0x00, 0x02, 0x1c, 0x01, 0x16};
    std::string module = "wasi_snapshot_preview1";
    wasi.insert(wasi.end(), module.begin(), module.end());
    wasi.insert(wasi.end(), {0x01, 'x', 0x00, 0x00});
    auto failure = WasmDeterministicValidator::validate(wasi);
    CHECK(failure.has_value());
    CHECK_EQ(failure->code, "ForbiddenWasiImport");

    std::vector<std::uint8_t> shared_memory = {0x00, 'a', 's', 'm', 1, 0, 0, 0, 0x05, 0x04, 0x01, 0x03, 0x01, 0x01};
    CHECK_EQ(WasmDeterministicValidator::validate(shared_memory)->code, "ForbiddenSharedMemory");

    CHECK_EQ(WasmDeterministicValidator::validate(bytes_of("not wasm at all"))->code, "InvalidWasmMagic");
}
