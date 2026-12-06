using System.Security.Cryptography;

namespace WasmGameQueue.Protocol;

/// <summary>
/// Kind of an HMAC-SHA256 signed record (<c>WGQH</c>). Part of the signed bytes, so a MAC cannot be
/// replayed on another kind of record.
/// </summary>
public enum SignedRecordKind : byte
{
    SessionAnchor = 1,
    ValidationReceipt = 2,
    CatalogSignature = 3,
}

/// <summary>Why a signed record was rejected.</summary>
public enum SignatureFailure
{
    Malformed,
    UnknownKey,
    BadMac,
    WrongKind,
}

public sealed class SignatureException(SignatureFailure failure, string message) : Exception(message)
{
    public SignatureFailure Failure { get; } = failure;
}

/// <summary>
/// A named HMAC-SHA256 secret (at least 32 bytes). The key id travels in every signed record so
/// verifiers can rotate keys without invalidating records signed with an older one.
/// </summary>
public sealed class HmacKey
{
    public const int MinSecretLength = 32;
    public const int MaxKeyIdLength = 64;

    private readonly byte[] _secret;

    public HmacKey(string keyId, ReadOnlySpan<byte> secret)
    {
        ArgumentNullException.ThrowIfNull(keyId);
        int idBytes = System.Text.Encoding.UTF8.GetByteCount(keyId);
        if (idBytes is 0 or > MaxKeyIdLength)
        {
            throw new ArgumentException($"HMAC key id must be 1..{MaxKeyIdLength} bytes.", nameof(keyId));
        }
        if (secret.Length < MinSecretLength)
        {
            throw new ArgumentException(
                $"HMAC secret '{keyId}' must be at least {MinSecretLength} bytes, got {secret.Length}.", nameof(secret));
        }
        KeyId = keyId;
        _secret = secret.ToArray();
    }

    public string KeyId { get; }

    internal byte[] ComputeMac(ReadOnlySpan<byte> signedBytes)
    {
        using var hmac = IncrementalHash.CreateHMAC(HashAlgorithmName.SHA256, _secret);
        hmac.AppendData(SignedRecords.SignatureDomainPrefix);
        hmac.AppendData(signedBytes);
        return hmac.GetHashAndReset();
    }

    public override string ToString() => $"HmacKey({KeyId}, <redacted>)";
}

/// <summary>A record whose MAC was verified.</summary>
public sealed record VerifiedRecord(SignedRecordKind Kind, string KeyId, byte[] Body);

/// <summary>
/// The server's keys: one active key signs, every key still in the ring verifies.
/// </summary>
public sealed class HmacKeyRing
{
    private readonly Dictionary<string, HmacKey> _keys = new(StringComparer.Ordinal);

    public HmacKeyRing(HmacKey active)
    {
        ArgumentNullException.ThrowIfNull(active);
        _keys[active.KeyId] = active;
        ActiveKeyId = active.KeyId;
    }

    public string ActiveKeyId { get; private set; }

    /// <summary>Adds a key that verifies records but does not sign new ones.</summary>
    public void AddVerificationKey(HmacKey key) => _keys[key.KeyId] = key;

    /// <summary>Makes <paramref name="key"/> the signing key; the previous one keeps verifying until retired.</summary>
    public void RotateTo(HmacKey key)
    {
        _keys[key.KeyId] = key;
        ActiveKeyId = key.KeyId;
    }

    /// <summary>Stops accepting records signed with <paramref name="keyId"/>. The active key cannot be retired.</summary>
    public bool Retire(string keyId) => keyId != ActiveKeyId && _keys.Remove(keyId);

    public byte[] Sign(SignedRecordKind kind, ReadOnlySpan<byte> body)
    {
        HmacKey key = _keys[ActiveKeyId];
        var writer = new DeterministicBinaryWriter(body.Length + 128);
        writer.WriteRawBytes(SignedRecords.Magic);
        writer.WriteU16(WireCodec.SpecVersion);
        writer.WriteByte((byte)kind);
        writer.WriteString(key.KeyId);
        writer.WriteLengthPrefixedBytes(body);
        writer.WriteRawBytes(key.ComputeMac(writer.WrittenSpan));
        return writer.ToArray();
    }

    public VerifiedRecord Verify(ReadOnlySpan<byte> record)
    {
        if (record.Length < SignedRecords.MacLength)
        {
            throw new SignatureException(SignatureFailure.Malformed, "Malformed signed record: record is shorter than its MAC.");
        }
        ReadOnlySpan<byte> signed = record[..^SignedRecords.MacLength];
        ReadOnlySpan<byte> tag = record[^SignedRecords.MacLength..];
        SignedRecordKind kind;
        string keyId;
        byte[] body;
        try
        {
            var reader = new DeterministicBinaryReader(signed);
            if (!reader.ReadRawBytes(4).SequenceEqual(SignedRecords.Magic))
            {
                throw new WireFormatException("missing WGQH magic");
            }
            ushort version = reader.ReadU16();
            if (version != WireCodec.SpecVersion)
            {
                throw new WireFormatException($"unsupported WGQH version {version}");
            }
            byte kindByte = reader.ReadByte();
            if (kindByte is < 1 or > 3)
            {
                throw new WireFormatException($"Unknown SignedRecordKind {kindByte}.");
            }
            kind = (SignedRecordKind)kindByte;
            keyId = reader.ReadString(HmacKey.MaxKeyIdLength);
            body = reader.ReadLengthPrefixedBytes(SignedRecords.MaxBodyBytes);
            if (reader.Remaining != 0)
            {
                throw new WireFormatException("trailing bytes before the MAC");
            }
        }
        catch (WireFormatException ex)
        {
            throw new SignatureException(SignatureFailure.Malformed, $"Malformed signed record: {ex.Message}");
        }

        if (!_keys.TryGetValue(keyId, out HmacKey? key))
        {
            throw new SignatureException(SignatureFailure.UnknownKey, $"Signed record uses unknown key id '{keyId}'.");
        }
        if (!CryptographicOperations.FixedTimeEquals(key.ComputeMac(signed), tag))
        {
            throw new SignatureException(SignatureFailure.BadMac, "Signed record MAC does not match its contents.");
        }
        return new VerifiedRecord(kind, keyId, body);
    }

    private byte[] VerifyKind(ReadOnlySpan<byte> record, SignedRecordKind expected)
    {
        VerifiedRecord verified = Verify(record);
        if (verified.Kind != expected)
        {
            throw new SignatureException(SignatureFailure.WrongKind, $"Expected a {expected} record, found {verified.Kind}.");
        }
        return verified.Body;
    }

    public byte[] SignAnchor(SessionAnchor anchor) => Sign(SignedRecordKind.SessionAnchor, anchor.EncodeBody());
    public SessionAnchor VerifyAnchor(ReadOnlySpan<byte> record) => SessionAnchor.DecodeBody(VerifyKind(record, SignedRecordKind.SessionAnchor));

    public byte[] SignReceipt(ValidationReceipt receipt) => Sign(SignedRecordKind.ValidationReceipt, receipt.EncodeBody());
    public ValidationReceipt VerifyReceipt(ReadOnlySpan<byte> record) => ValidationReceipt.DecodeBody(VerifyKind(record, SignedRecordKind.ValidationReceipt));

    public byte[] SignCatalog(CatalogSignature catalog) => Sign(SignedRecordKind.CatalogSignature, catalog.EncodeBody());
    public CatalogSignature VerifyCatalog(ReadOnlySpan<byte> record) => CatalogSignature.DecodeBody(VerifyKind(record, SignedRecordKind.CatalogSignature));
}

/// <summary>
/// Layout constants of HMAC-SHA256 signed records, identical to the Rust <c>signing</c> module:
/// <c>"WGQH" | u16 version | u8 kind | key_id | body | mac[32]</c>, where
/// <c>mac = HMAC-SHA256(secret, "WGQ-SIG\x01" || every byte before mac)</c>.
/// </summary>
public static class SignedRecords
{
    public const int MacLength = 32;
    internal const int MaxBodyBytes = 1024 * 1024;
    internal const int MaxStringBytes = 64 * 1024;
    internal static ReadOnlySpan<byte> Magic => "WGQH"u8;
    internal static ReadOnlySpan<byte> SignatureDomainPrefix => "WGQ-SIG\x01"u8;

    /// <summary>Digest that names a signed record (MAC included), used to chain receipts to anchors.</summary>
    public static Sha256Digest Digest(ReadOnlySpan<byte> record) => Sha256Digest.Compute(record);

    internal static T Decode<T>(byte[] body, string what, DecodeBody<T> decode)
    {
        try
        {
            var reader = new DeterministicBinaryReader(body);
            T value = decode(ref reader);
            if (reader.Remaining != 0)
            {
                throw new WireFormatException($"trailing bytes after {what}");
            }
            return value;
        }
        catch (WireFormatException ex)
        {
            throw new SignatureException(SignatureFailure.Malformed, $"Malformed signed record: {ex.Message}");
        }
    }

    internal delegate T DecodeBody<T>(ref DeterministicBinaryReader reader);
}

/// <summary>
/// The server-attested point a client continues its session from. The genesis anchor has no
/// snapshot (the segment must start with <c>InitSession</c>); later anchors point at a checkpoint
/// the server captured after validating the previous segment.
/// </summary>
public sealed record SessionAnchor(
    string SessionId,
    ulong NextSequence,
    ulong AnchorTick,
    Sha256Digest? StateDigest,
    Sha256Digest TranscriptDigest,
    Sha256Digest? SnapshotDigest,
    string? Principal,
    ulong IssuedAtUnixMs,
    ulong? ExpiresAtUnixMs)
{
    public static SessionAnchor Genesis(string sessionId, string? principal, ulong issuedAtUnixMs) =>
        new(sessionId, 0, 0, null, Sha256Digest.Zero, null, principal, issuedAtUnixMs, null);

    public bool IsGenesis => SnapshotDigest is null;

    public byte[] EncodeBody()
    {
        var w = new DeterministicBinaryWriter(192);
        w.WriteString(SessionId);
        w.WriteU64(NextSequence);
        w.WriteU64(AnchorTick);
        w.WriteOptionalDigest(StateDigest);
        w.WriteDigest(TranscriptDigest);
        w.WriteOptionalDigest(SnapshotDigest);
        w.WriteOptionalString(Principal);
        w.WriteU64(IssuedAtUnixMs);
        w.WriteOptionalU64(ExpiresAtUnixMs);
        return w.ToArray();
    }

    public static SessionAnchor DecodeBody(byte[] body) =>
        SignedRecords.Decode(body, nameof(SessionAnchor), static (ref DeterministicBinaryReader r) => new SessionAnchor(
            r.ReadString(SignedRecords.MaxStringBytes),
            r.ReadU64(),
            r.ReadU64(),
            r.ReadOptionalDigest(),
            r.ReadDigest(),
            r.ReadOptionalDigest(),
            r.ReadOptionalString(),
            r.ReadU64(),
            r.ReadOptionalU64()));
}

public enum ValidationVerdict : byte
{
    Accepted = 1,
    Rejected = 2,
}

/// <summary>The server's signed verdict on one uploaded segment.</summary>
public sealed record ValidationReceipt(
    string SessionId,
    Sha256Digest AnchorDigest,
    ulong FirstSequence,
    ulong EndSequence,
    ulong FinalTick,
    ValidationVerdict Verdict,
    string RejectionCode,
    string RejectionMessage,
    Sha256Digest? FinalStateDigest,
    Sha256Digest FinalTranscriptDigest,
    Sha256Digest? NextAnchorDigest,
    ulong IssuedAtUnixMs)
{
    public bool IsAccepted => Verdict == ValidationVerdict.Accepted;

    public byte[] EncodeBody()
    {
        var w = new DeterministicBinaryWriter(256);
        w.WriteString(SessionId);
        w.WriteDigest(AnchorDigest);
        w.WriteU64(FirstSequence);
        w.WriteU64(EndSequence);
        w.WriteU64(FinalTick);
        w.WriteByte((byte)Verdict);
        w.WriteString(RejectionCode);
        w.WriteString(RejectionMessage);
        w.WriteOptionalDigest(FinalStateDigest);
        w.WriteDigest(FinalTranscriptDigest);
        w.WriteOptionalDigest(NextAnchorDigest);
        w.WriteU64(IssuedAtUnixMs);
        return w.ToArray();
    }

    public static ValidationReceipt DecodeBody(byte[] body) =>
        SignedRecords.Decode(body, nameof(ValidationReceipt), static (ref DeterministicBinaryReader r) => new ValidationReceipt(
            r.ReadString(SignedRecords.MaxStringBytes),
            r.ReadDigest(),
            r.ReadU64(),
            r.ReadU64(),
            r.ReadU64(),
            r.ReadByte() switch
            {
                1 => ValidationVerdict.Accepted,
                2 => ValidationVerdict.Rejected,
                byte v => throw new WireFormatException($"unknown verdict {v}"),
            },
            r.ReadString(SignedRecords.MaxStringBytes),
            r.ReadString(SignedRecords.MaxStringBytes),
            r.ReadOptionalDigest(),
            r.ReadDigest(),
            r.ReadOptionalDigest(),
            r.ReadU64()));
}

/// <summary>
/// Binds the exact bytes of a published <c>catalog.json</c>. The manifest lists the SHA-256 of every
/// artifact, so a valid signature covers the logic components and data packs too.
/// </summary>
public sealed record CatalogSignature(string GameId, Sha256Digest ManifestDigest, ulong IssuedAtUnixMs)
{
    public static CatalogSignature ForManifest(string gameId, ReadOnlySpan<byte> manifestBytes, ulong issuedAtUnixMs) =>
        new(gameId, Sha256Digest.Compute(manifestBytes), issuedAtUnixMs);

    public byte[] EncodeBody()
    {
        var w = new DeterministicBinaryWriter(96);
        w.WriteString(GameId);
        w.WriteDigest(ManifestDigest);
        w.WriteU64(IssuedAtUnixMs);
        return w.ToArray();
    }

    public static CatalogSignature DecodeBody(byte[] body) =>
        SignedRecords.Decode(body, nameof(CatalogSignature), static (ref DeterministicBinaryReader r) => new CatalogSignature(
            r.ReadString(SignedRecords.MaxStringBytes),
            r.ReadDigest(),
            r.ReadU64()));
}

/// <summary>
/// What a client uploads on reconnect (<c>WGQU</c>): the signed anchor it started from, the commands
/// it ran since, and the state and transcript digests it claims they produced.
/// </summary>
public sealed record SegmentUpload(
    byte[] AnchorRecord,
    Sha256Digest ClaimedStateDigest,
    Sha256Digest ClaimedTranscriptDigest,
    IReadOnlyList<CommandEnvelope> Commands)
{
    private static ReadOnlySpan<byte> Magic => "WGQU"u8;

    public byte[] Encode()
    {
        var w = new DeterministicBinaryWriter(1024);
        w.WriteRawBytes(Magic);
        w.WriteU16(WireCodec.SpecVersion);
        w.WriteLengthPrefixedBytes(AnchorRecord);
        w.WriteDigest(ClaimedStateDigest);
        w.WriteDigest(ClaimedTranscriptDigest);
        w.WriteLengthPrefixedBytes(WireCodec.EncodeCommandQueue(Commands));
        return w.ToArray();
    }

    public static SegmentUpload Decode(ReadOnlySpan<byte> data, uint maxArenaNodes = 65_536)
    {
        var r = new DeterministicBinaryReader(data);
        if (!r.ReadRawBytes(4).SequenceEqual(Magic))
        {
            throw new WireFormatException("Missing WGQU magic.");
        }
        ushort version = r.ReadU16();
        if (version != WireCodec.SpecVersion)
        {
            throw new WireFormatException($"Unsupported WGQU version {version}.");
        }
        byte[] anchor = r.ReadLengthPrefixedBytes(SignedRecords.MaxBodyBytes);
        Sha256Digest state = r.ReadDigest();
        Sha256Digest transcript = r.ReadDigest();
        byte[] queue = r.ReadLengthPrefixedBytes(256 * 1024 * 1024);
        if (r.Remaining != 0)
        {
            throw new WireFormatException("Trailing bytes after WGQU upload.");
        }
        DecodedCommandQueue decoded = WireCodec.DecodeCommandQueue(queue, maxArenaNodes);
        if (decoded.BundledArtifacts.Count != 0)
        {
            throw new WireFormatException("WGQU uploads may not bundle artifacts.");
        }
        return new SegmentUpload(anchor, state, transcript, decoded.Commands);
    }
}
