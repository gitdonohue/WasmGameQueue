wit_bindgen::generate!({
    path: "wit",
    world: "deterministic-wasi-stub",
});

struct Stub;
struct StubError;
struct StubPollable;
struct StubInputStream;
struct StubOutputStream;
struct StubTerminalInput;
struct StubTerminalOutput;
struct StubDescriptor;

impl exports::wasi::io::error::Guest for Stub {
    type Error = StubError;
}
impl exports::wasi::io::error::GuestError for StubError {}

impl exports::wasi::io::poll::Guest for Stub {
    type Pollable = StubPollable;
}
impl exports::wasi::io::poll::GuestPollable for StubPollable {
    fn block(&self) {}
}

impl exports::wasi::io::streams::Guest for Stub {
    type InputStream = StubInputStream;
    type OutputStream = StubOutputStream;
}
impl exports::wasi::io::streams::GuestInputStream for StubInputStream {}
impl exports::wasi::io::streams::GuestOutputStream for StubOutputStream {
    fn check_write(&self) -> Result<u64, exports::wasi::io::streams::StreamError> {
        Ok(65536)
    }

    fn write(&self, _contents: Vec<u8>) -> Result<(), exports::wasi::io::streams::StreamError> {
        Ok(())
    }

    fn blocking_flush(&self) -> Result<(), exports::wasi::io::streams::StreamError> {
        Ok(())
    }

    fn subscribe(&self) -> exports::wasi::io::streams::Pollable {
        exports::wasi::io::streams::Pollable::new(StubPollable)
    }
}

impl exports::wasi::clocks::monotonic_clock::Guest for Stub {
    fn now() -> u64 {
        0
    }

    fn subscribe_instant(_when: u64) -> exports::wasi::clocks::monotonic_clock::Pollable {
        exports::wasi::clocks::monotonic_clock::Pollable::new(StubPollable)
    }

    fn subscribe_duration(_when: u64) -> exports::wasi::clocks::monotonic_clock::Pollable {
        exports::wasi::clocks::monotonic_clock::Pollable::new(StubPollable)
    }
}

impl exports::wasi::clocks::wall_clock::Guest for Stub {
    fn now() -> exports::wasi::clocks::wall_clock::Datetime {
        exports::wasi::clocks::wall_clock::Datetime {
            seconds: 0,
            nanoseconds: 0,
        }
    }
}

impl exports::wasi::cli::environment::Guest for Stub {
    fn get_environment() -> Vec<(String, String)> {
        Vec::new()
    }
}

impl exports::wasi::cli::exit::Guest for Stub {
    fn exit(_status: Result<(), ()>) {
        core::arch::wasm32::unreachable();
    }
}

impl exports::wasi::cli::stdin::Guest for Stub {
    fn get_stdin() -> exports::wasi::cli::stdin::InputStream {
        exports::wasi::cli::stdin::InputStream::new(StubInputStream)
    }
}

impl exports::wasi::cli::stdout::Guest for Stub {
    fn get_stdout() -> exports::wasi::cli::stdout::OutputStream {
        exports::wasi::cli::stdout::OutputStream::new(StubOutputStream)
    }
}

impl exports::wasi::cli::stderr::Guest for Stub {
    fn get_stderr() -> exports::wasi::cli::stderr::OutputStream {
        exports::wasi::cli::stderr::OutputStream::new(StubOutputStream)
    }
}

impl exports::wasi::cli::terminal_input::Guest for Stub {
    type TerminalInput = StubTerminalInput;
}
impl exports::wasi::cli::terminal_input::GuestTerminalInput for StubTerminalInput {}

impl exports::wasi::cli::terminal_output::Guest for Stub {
    type TerminalOutput = StubTerminalOutput;
}
impl exports::wasi::cli::terminal_output::GuestTerminalOutput for StubTerminalOutput {}

impl exports::wasi::cli::terminal_stdin::Guest for Stub {
    fn get_terminal_stdin() -> Option<exports::wasi::cli::terminal_stdin::TerminalInput> {
        None
    }
}

impl exports::wasi::cli::terminal_stdout::Guest for Stub {
    fn get_terminal_stdout() -> Option<exports::wasi::cli::terminal_stdout::TerminalOutput> {
        None
    }
}

impl exports::wasi::cli::terminal_stderr::Guest for Stub {
    fn get_terminal_stderr() -> Option<exports::wasi::cli::terminal_stderr::TerminalOutput> {
        None
    }
}

impl exports::wasi::filesystem::types::Guest for Stub {
    type Descriptor = StubDescriptor;
}
impl exports::wasi::filesystem::types::GuestDescriptor for StubDescriptor {
    fn read_via_stream(
        &self,
        _offset: u64,
    ) -> Result<exports::wasi::filesystem::types::InputStream, exports::wasi::filesystem::types::ErrorCode> {
        Err(exports::wasi::filesystem::types::ErrorCode::Unsupported)
    }

    fn write_via_stream(
        &self,
        _offset: u64,
    ) -> Result<exports::wasi::filesystem::types::OutputStream, exports::wasi::filesystem::types::ErrorCode> {
        Err(exports::wasi::filesystem::types::ErrorCode::Unsupported)
    }

    fn append_via_stream(
        &self,
    ) -> Result<exports::wasi::filesystem::types::OutputStream, exports::wasi::filesystem::types::ErrorCode> {
        Err(exports::wasi::filesystem::types::ErrorCode::Unsupported)
    }

    fn get_flags(
        &self,
    ) -> Result<exports::wasi::filesystem::types::DescriptorFlags, exports::wasi::filesystem::types::ErrorCode> {
        Err(exports::wasi::filesystem::types::ErrorCode::Unsupported)
    }

    fn stat(
        &self,
    ) -> Result<exports::wasi::filesystem::types::DescriptorStat, exports::wasi::filesystem::types::ErrorCode> {
        Err(exports::wasi::filesystem::types::ErrorCode::Unsupported)
    }

    fn metadata_hash(
        &self,
    ) -> Result<exports::wasi::filesystem::types::MetadataHashValue, exports::wasi::filesystem::types::ErrorCode> {
        Err(exports::wasi::filesystem::types::ErrorCode::Unsupported)
    }
}

impl exports::wasi::filesystem::preopens::Guest for Stub {
    fn get_directories() -> Vec<(exports::wasi::filesystem::preopens::Descriptor, String)> {
        Vec::new()
    }
}

impl exports::wasi::random::random::Guest for Stub {
    fn get_random_bytes(len: u64) -> Vec<u8> {
        // Deterministic constant zero bytes so no host OS entropy can ever enter a guest.
        vec![0u8; (len as usize).min(65536)]
    }
}

export!(Stub);
