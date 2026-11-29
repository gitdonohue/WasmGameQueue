use wasm_game_queue_protocol::LifecycleFailure;

const WASM_MAGIC: &[u8; 4] = b"\0asm";
const CORE_VERSION: &[u8; 4] = &[0x01, 0x00, 0x00, 0x00];
const COMPONENT_VERSION: &[u8; 4] = &[0x0d, 0x00, 0x01, 0x00];

/// Pre-instantiation binary inspector enforcing WasmGameQueue's deterministic WebAssembly subset
/// (zero ambient/WASI host imports, no shared memories, no memory64).
pub struct WasmDeterministicValidator;

impl WasmDeterministicValidator {
    pub fn validate(wasm_bytes: &[u8]) -> Result<(), LifecycleFailure> {
        if wasm_bytes.len() < 8 || &wasm_bytes[0..4] != WASM_MAGIC {
            return Err(LifecycleFailure::new(
                "InvalidWasmMagic",
                "Binary does not start with the \\0asm WebAssembly header.",
            ));
        }

        let version = &wasm_bytes[4..8];
        if version == COMPONENT_VERSION {
            return validate_component_sections(&wasm_bytes[8..], true);
        }
        if version == CORE_VERSION {
            return validate_core_module_sections(&wasm_bytes[8..], true);
        }

        Err(LifecycleFailure::new(
            "UnsupportedWasmHeaderVersion",
            format!(
                "Unsupported WebAssembly header version bytes: {:02x}{:02x}{:02x}{:02x}.",
                version[0], version[1], version[2], version[3]
            ),
        ))
    }
}

fn validate_component_sections(body: &[u8], is_root_component: bool) -> Result<(), LifecycleFailure> {
    let mut offset = 0usize;
    while offset < body.len() {
        let section_id = body[offset];
        offset += 1;
        let section_size = read_leb128_u32(body, &mut offset).ok_or_else(|| {
            LifecycleFailure::new(
                "MalformedComponentBinary",
                "Invalid section size in WebAssembly Component.",
            )
        })? as usize;

        if offset.checked_add(section_size).is_none_or(|end| end > body.len()) {
            return Err(LifecycleFailure::new(
                "MalformedComponentBinary",
                "Invalid section bounds in WebAssembly Component.",
            ));
        }

        let payload = &body[offset..offset + section_size];
        offset += section_size;

        match section_id {
            1 => {
                // Embedded Core Module section: internal imports cannot reach host directly;
                // host imports are strictly gated at root section 10. Validate core memories/structure.
                if payload.len() < 8 || &payload[0..4] != WASM_MAGIC || &payload[4..8] != CORE_VERSION
                {
                    return Err(LifecycleFailure::new(
                        "MalformedWasmBinary",
                        "Invalid embedded core WebAssembly module.",
                    ));
                }
                validate_core_module_sections(&payload[8..], false)?;
            }
            4 => {
                // Nested Component section (may declare internal sub-component imports satisfied by composition)
                if payload.len() < 8
                    || &payload[0..4] != WASM_MAGIC
                    || &payload[4..8] != COMPONENT_VERSION
                {
                    return Err(LifecycleFailure::new(
                        "MalformedComponentBinary",
                        "Invalid nested WebAssembly Component.",
                    ));
                }
                validate_component_sections(&payload[8..], false)?;
            }
            10 if is_root_component => {
                validate_root_component_imports(payload)?;
            }
            _ => {}
        }
    }

    Ok(())
}

fn validate_core_module_sections(body: &[u8], check_imports: bool) -> Result<(), LifecycleFailure> {
    let mut offset = 0usize;
    while offset < body.len() {
        let section_id = body[offset];
        offset += 1;
        let section_size = read_leb128_u32(body, &mut offset).ok_or_else(|| {
            LifecycleFailure::new(
                "MalformedWasmBinary",
                "Invalid section size in core WebAssembly module.",
            )
        })? as usize;

        if offset.checked_add(section_size).is_none_or(|end| end > body.len()) {
            return Err(LifecycleFailure::new(
                "MalformedWasmBinary",
                "Invalid section bounds in core WebAssembly module.",
            ));
        }

        let section = &body[offset..offset + section_size];
        offset += section_size;

        match section_id {
            2 if check_imports => validate_core_imports(section)?,
            5 => validate_core_memories(section)?,
            _ => {}
        }
    }

    Ok(())
}

fn validate_core_imports(section: &[u8]) -> Result<(), LifecycleFailure> {
    let mut offset = 0usize;
    let count = read_leb128_u32(section, &mut offset).ok_or_else(|| {
        LifecycleFailure::new("MalformedWasmBinary", "Invalid core import count.")
    })?;

    for _ in 0..count {
        let module_name = read_utf8_name(section, &mut offset).ok_or_else(|| {
            LifecycleFailure::new("MalformedWasmBinary", "Invalid core import module name.")
        })?;
        let field_name = read_utf8_name(section, &mut offset).ok_or_else(|| {
            LifecycleFailure::new("MalformedWasmBinary", "Invalid core import field name.")
        })?;
        if offset >= section.len() {
            return Err(LifecycleFailure::new(
                "MalformedWasmBinary",
                "Invalid core import entry.",
            ));
        }

        if is_forbidden_ambient_namespace(&module_name) {
            return Err(LifecycleFailure::new(
                "ForbiddenWasiImport",
                format!("Forbidden ambient/WASI import '{module_name}::{field_name}'."),
            ));
        }

        let desc_kind = section[offset];
        offset += 1;
        match desc_kind {
            0x00 => {
                read_leb128_u32(section, &mut offset).ok_or_else(|| {
                    LifecycleFailure::new("MalformedWasmBinary", "Invalid func import index.")
                })?;
            }
            0x01 => {
                if offset >= section.len() {
                    return Err(LifecycleFailure::new(
                        "MalformedWasmBinary",
                        "Invalid table import.",
                    ));
                }
                offset += 1; // reftype
                skip_limits(section, &mut offset, false)?;
            }
            0x02 => {
                skip_limits(section, &mut offset, false)?;
            }
            0x03 => {
                offset += 2;
                if offset > section.len() {
                    return Err(LifecycleFailure::new(
                        "MalformedWasmBinary",
                        "Invalid global import.",
                    ));
                }
            }
            _ => return Ok(()),
        }
    }

    Ok(())
}

fn validate_core_memories(section: &[u8]) -> Result<(), LifecycleFailure> {
    let mut offset = 0usize;
    let count = read_leb128_u32(section, &mut offset)
        .ok_or_else(|| LifecycleFailure::new("MalformedWasmBinary", "Invalid memory count."))?;
    for _ in 0..count {
        skip_limits(section, &mut offset, false)?;
    }
    Ok(())
}

fn skip_limits(section: &[u8], offset: &mut usize, allow_shared: bool) -> Result<(), LifecycleFailure> {
    let flags = read_leb128_u32(section, offset)
        .ok_or_else(|| LifecycleFailure::new("MalformedWasmBinary", "Invalid limits flags."))?;

    let is_shared = (flags & 0x02) != 0;
    let is_memory64 = (flags & 0x04) != 0;

    if !allow_shared && is_shared {
        return Err(LifecycleFailure::new(
            "ForbiddenSharedMemory",
            "Shared linear memory (WASM threads) is prohibited in deterministic execution.",
        ));
    }
    if is_memory64 {
        return Err(LifecycleFailure::new(
            "ForbiddenMemory64",
            "64-bit linear memory (memory64) is outside the deterministic execution profile.",
        ));
    }

    read_leb128_u32(section, offset)
        .ok_or_else(|| LifecycleFailure::new("MalformedWasmBinary", "Invalid limits minimum."))?;
    if (flags & 0x01) != 0 {
        read_leb128_u32(section, offset).ok_or_else(|| {
            LifecycleFailure::new("MalformedWasmBinary", "Invalid limits maximum.")
        })?;
    }

    Ok(())
}

fn is_forbidden_ambient_namespace(module_name: &str) -> bool {
    let lower = module_name.to_ascii_lowercase();
    lower.starts_with("wasi:") || lower == "wasi_snapshot_preview1" || lower == "wasi_unstable"
}

fn validate_root_component_imports(section_payload: &[u8]) -> Result<(), LifecycleFailure> {
    let mut offset = 0usize;
    let import_count = read_leb128_u32(section_payload, &mut offset).ok_or_else(|| {
        LifecycleFailure::new("MalformedComponentBinary", "Invalid component import count.")
    })?;

    if import_count == 0 {
        return Ok(());
    }

    // wit-component emits a single pure type-only instance import for `use types.{...}`:
    // `wasm-game-queue:core/types@0.1.0` (zero host functions). Any other import is forbidden.
    if import_count == 1 {
        let import_name = try_peek_component_extern_name(section_payload, &mut offset);
        if matches!(
            import_name.as_deref(),
            Some("wasm-game-queue:core/types@0.1.0" | "wasm-game-queue:core/types")
        ) {
            return Ok(());
        }

        return Err(LifecycleFailure::new(
            "ForbiddenHostImport",
            format!(
                "Guest component declares forbidden host import '{}'; game-component world permits zero host function imports.",
                import_name.as_deref().unwrap_or("<unknown>")
            ),
        ));
    }

    let first_import = try_peek_component_extern_name(section_payload, &mut offset);
    Err(LifecycleFailure::new(
        "ForbiddenHostImport",
        format!(
            "Guest component declares {import_count} host imports (first: '{}'); game-component world permits zero host function imports.",
            first_import.as_deref().unwrap_or("<unknown>")
        ),
    ))
}

fn try_peek_component_extern_name(span: &[u8], offset: &mut usize) -> Option<String> {
    let discriminant = *span.get(*offset)?;
    *offset += 1;
    if discriminant != 0x00 && discriminant != 0x01 {
        return None;
    }
    read_utf8_name(span, offset)
}

fn read_utf8_name(span: &[u8], offset: &mut usize) -> Option<String> {
    let len = read_leb128_u32(span, offset)? as usize;
    let end = offset.checked_add(len)?;
    if end > span.len() {
        return None;
    }
    let s = std::str::from_utf8(&span[*offset..end]).ok()?.to_string();
    *offset = end;
    Some(s)
}

fn read_leb128_u32(span: &[u8], offset: &mut usize) -> Option<u32> {
    let mut result = 0u32;
    let mut shift = 0u32;
    for _ in 0..5 {
        let b = *span.get(*offset)?;
        *offset += 1;
        result |= ((b & 0x7f) as u32) << shift;
        if (b & 0x80) == 0 {
            return Some(result);
        }
        shift += 7;
    }
    None
}
