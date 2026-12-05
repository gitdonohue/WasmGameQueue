use sha2::{Digest, Sha256};
use std::fmt;

pub const WASM_PAGE_SIZE_BYTES: usize = 65_536;

/// A 256-bit SHA-256 digest stored inline as four little-endian 64-bit words,
/// matching WIT `record sha256-digest { w0: u64, w1: u64, w2: u64, w3: u64 }`.
#[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Sha256Digest {
    pub w0: u64,
    pub w1: u64,
    pub w2: u64,
    pub w3: u64,
}

impl Sha256Digest {
    pub const BYTE_LENGTH: usize = 32;
    pub const ZERO: Self = Self {
        w0: 0,
        w1: 0,
        w2: 0,
        w3: 0,
    };

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() != Self::BYTE_LENGTH {
            return Err(format!(
                "SHA-256 digest must be exactly {} bytes, got {}.",
                Self::BYTE_LENGTH,
                bytes.len()
            ));
        }

        Ok(Self {
            w0: u64::from_le_bytes(bytes[0..8].try_into().unwrap()),
            w1: u64::from_le_bytes(bytes[8..16].try_into().unwrap()),
            w2: u64::from_le_bytes(bytes[16..24].try_into().unwrap()),
            w3: u64::from_le_bytes(bytes[24..32].try_into().unwrap()),
        })
    }

    pub fn compute(data: &[u8]) -> Self {
        let hash = Sha256::digest(data);
        Self::from_bytes(&hash).expect("SHA-256 always yields 32 bytes")
    }

    pub fn to_bytes(self) -> [u8; 32] {
        let mut out = [0u8; 32];
        out[0..8].copy_from_slice(&self.w0.to_le_bytes());
        out[8..16].copy_from_slice(&self.w1.to_le_bytes());
        out[16..24].copy_from_slice(&self.w2.to_le_bytes());
        out[24..32].copy_from_slice(&self.w3.to_le_bytes());
        out
    }

    pub fn to_hex(self) -> String {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let bytes = self.to_bytes();
        let mut out = String::with_capacity(64);
        for b in bytes {
            out.push(HEX[(b >> 4) as usize] as char);
            out.push(HEX[(b & 0x0f) as usize] as char);
        }
        out
    }

    pub fn parse_hex(hex: &str) -> Result<Self, String> {
        if hex.len() != 64 {
            return Err(format!(
                "Expected 64 hex characters for SHA-256 digest, got {}.",
                hex.len()
            ));
        }
        let raw = hex.as_bytes();
        let mut bytes = [0u8; 32];
        for i in 0..32 {
            let hi = decode_nibble(raw[i * 2])?;
            let lo = decode_nibble(raw[i * 2 + 1])?;
            bytes[i] = (hi << 4) | lo;
        }
        Self::from_bytes(&bytes)
    }
}

fn decode_nibble(b: u8) -> Result<u8, String> {
    match b {
        b'0'..=b'9' => Ok(b - b'0'),
        b'a'..=b'f' => Ok(b - b'a' + 10),
        b'A'..=b'F' => Ok(b - b'A' + 10),
        _ => Err(format!("Invalid hex character '{}'.", b as char)),
    }
}

impl Ord for Sha256Digest {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.to_bytes().cmp(&other.to_bytes())
    }
}

impl PartialOrd for Sha256Digest {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Display for Sha256Digest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_hex())
    }
}

impl fmt::Debug for Sha256Digest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_hex())
    }
}

/// Semantic version identifier matching WIT `record semver`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SemVer {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

impl SemVer {
    pub const fn new(major: u32, minor: u32, patch: u32) -> Self {
        Self {
            major,
            minor,
            patch,
        }
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        let parts: Vec<&str> = text.split('.').collect();
        if parts.len() != 3 {
            return Err(format!("Invalid semantic version '{text}'."));
        }
        let major = parts[0]
            .parse::<u32>()
            .map_err(|_| format!("Invalid major version in '{text}'."))?;
        let minor = parts[1]
            .parse::<u32>()
            .map_err(|_| format!("Invalid minor version in '{text}'."))?;
        let patch = parts[2]
            .parse::<u32>()
            .map_err(|_| format!("Invalid patch version in '{text}'."))?;
        Ok(Self {
            major,
            minor,
            patch,
        })
    }
}

impl fmt::Display for SemVer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

/// Deterministic logical clock coordinates matching WIT `record logical-clock`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct LogicalClock {
    pub tick: u64,
    pub sequence: u64,
}

impl LogicalClock {
    pub const fn new(tick: u64, sequence: u64) -> Self {
        Self { tick, sequence }
    }
}

/// Mandatory next-event horizon returned by guest logic after every state transition,
/// matching WIT `variant event-schedule { none-scheduled, after-ticks(u64) }`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum EventSchedule {
    #[default]
    NoneScheduled,
    AfterTicks(u64),
}

impl EventSchedule {
    /// Resolves the absolute target tick from `current_tick` with checked `u64` addition.
    pub fn try_resolve_target_tick(self, current_tick: u64) -> Option<Option<u64>> {
        match self {
            EventSchedule::NoneScheduled => Some(None),
            EventSchedule::AfterTicks(delta) => current_tick.checked_add(delta).map(Some),
        }
    }
}

impl fmt::Display for EventSchedule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EventSchedule::NoneScheduled => f.write_str("none-scheduled"),
            EventSchedule::AfterTicks(delta) => write!(f, "after-ticks({delta})"),
        }
    }
}

/// Static data application mode matching WIT `enum data-load-mode`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum DataLoadMode {
    ReplaceAll = 0,
    Overlay = 1,
}

impl DataLoadMode {
    pub fn from_byte(b: u8) -> Result<Self, String> {
        match b {
            0 => Ok(Self::ReplaceAll),
            1 => Ok(Self::Overlay),
            _ => Err(format!("Invalid DataLoadMode byte {b}.")),
        }
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        match text {
            "replace-all" => Ok(Self::ReplaceAll),
            "overlay" => Ok(Self::Overlay),
            _ => Err(format!("Unknown DataLoadMode '{text}'.")),
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ReplaceAll => "replace-all",
            Self::Overlay => "overlay",
        }
    }
}

/// Deterministic resource and execution limits pinned per session in `InitSession`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExecutionProfile {
    pub max_linear_memory_pages: u32,
    pub max_table_elements: u32,
    pub max_value_arena_nodes: u32,
    pub max_wasm_stack_bytes: i32,
    pub max_zero_tick_cascades: u32,
    pub max_events_per_advance: u32,
    pub fuel_per_call: Option<u64>,
    pub enable_simd: bool,
}

impl Default for ExecutionProfile {
    fn default() -> Self {
        Self {
            max_linear_memory_pages: 1024,
            max_table_elements: 16_384,
            max_value_arena_nodes: 65_536,
            max_wasm_stack_bytes: 512 * 1024,
            max_zero_tick_cascades: 64,
            max_events_per_advance: 10_000,
            fuel_per_call: Some(10_000_000),
            enable_simd: true,
        }
    }
}
