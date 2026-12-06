//! `wit-model-gen`: generates typed `structured-value` codecs from a WIT model file.
//!
//! ```text
//! wit-model-gen <model.wit> [--interface <name>] [--check] [--binary]
//!     [--rust <out.rs> [--rust-protocol <path>]]
//!     [--rust-guest <out.rs> [--rust-guest-crate <path>]]
//!     [--csharp-guest <out.cs> --guest-namespace <ns>]
//!     [--csharp-host <out.cs> --host-namespace <ns>]
//!     [--cpp <out.hpp> --cpp-namespace <ns>]
//! ```

mod cpp_bin;
mod cpp_gen;
mod csharp_bin;
mod csharp_gen;
mod js_gen;
mod model;
mod rust_bin;
mod rust_gen;

use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};

struct Args {
    input: PathBuf,
    interface: Option<String>,
    check: bool,
    binary: bool,
    rust: Option<PathBuf>,
    rust_protocol: String,
    rust_guest: Option<PathBuf>,
    rust_guest_crate: String,
    guest: Option<(PathBuf, String)>,
    host: Option<(PathBuf, String)>,
    cpp: Option<(PathBuf, String)>,
    js: Option<PathBuf>,
}

fn parse_args() -> Result<Args> {
    let mut input = None;
    let mut interface = None;
    let mut check = false;
    let mut binary = false;
    let mut rust = None;
    let mut rust_protocol = "wasm_game_queue_protocol".to_string();
    let mut rust_guest = None;
    let mut rust_guest_crate = "wasm_game_queue_guest".to_string();
    let mut guest_out = None;
    let mut guest_ns = None;
    let mut host_out = None;
    let mut host_ns = None;
    let mut cpp_out = None;
    let mut cpp_ns = None;
    let mut js_out = None;

    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = || args.next().with_context(|| format!("{arg} needs a value"));
        match arg.as_str() {
            "--interface" => interface = Some(value()?),
            "--check" => check = true,
            "--binary" => binary = true,
            "--rust" => rust = Some(PathBuf::from(value()?)),
            "--rust-protocol" => rust_protocol = value()?,
            "--rust-guest" => rust_guest = Some(PathBuf::from(value()?)),
            "--rust-guest-crate" => rust_guest_crate = value()?,
            "--csharp-guest" => guest_out = Some(PathBuf::from(value()?)),
            "--guest-namespace" => guest_ns = Some(value()?),
            "--csharp-host" => host_out = Some(PathBuf::from(value()?)),
            "--host-namespace" => host_ns = Some(value()?),
            "--cpp" => cpp_out = Some(PathBuf::from(value()?)),
            "--cpp-namespace" => cpp_ns = Some(value()?),
            "--js" => js_out = Some(PathBuf::from(value()?)),
            "-h" | "--help" => {
                println!("{}", include_str!("usage.txt"));
                std::process::exit(0);
            }
            other if other.starts_with('-') => bail!("unknown option {other}"),
            other => {
                if input.replace(PathBuf::from(other)).is_some() {
                    bail!("only one input file is supported");
                }
            }
        }
    }

    let pair = |out: Option<PathBuf>,
                ns: Option<String>,
                flags: (&str, &str)|
     -> Result<Option<(PathBuf, String)>> {
        match (out, ns) {
            (Some(out), Some(ns)) => Ok(Some((out, ns))),
            (None, None) => Ok(None),
            _ => bail!("{} and {} go together", flags.0, flags.1),
        }
    };

    Ok(Args {
        input: input.context("missing input .wit file (see --help)")?,
        interface,
        check,
        binary,
        rust,
        rust_protocol,
        rust_guest,
        rust_guest_crate,
        guest: pair(guest_out, guest_ns, ("--csharp-guest", "--guest-namespace"))?,
        host: pair(host_out, host_ns, ("--csharp-host", "--host-namespace"))?,
        cpp: pair(cpp_out, cpp_ns, ("--cpp", "--cpp-namespace"))?,
        js: js_out,
    })
}

fn main() {
    if let Err(err) = run() {
        eprintln!("error: {err:#}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let args = parse_args()?;
    let model = model::load(&args.input, args.interface.as_deref())?;
    let source = args
        .input
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();

    if args.binary {
        model::check_binary(&model)?;
    }

    let mut outputs: Vec<(PathBuf, String)> = Vec::new();
    if let Some(path) = &args.rust {
        let opts = rust_gen::RustOptions {
            flavor: rust_gen::RustFlavor::Host {
                protocol: args.rust_protocol.clone(),
            },
            binary: args.binary,
            source: source.clone(),
        };
        outputs.push((path.clone(), rust_gen::emit(&model, &opts)));
    }
    if let Some(path) = &args.rust_guest {
        let opts = rust_gen::RustOptions {
            flavor: rust_gen::RustFlavor::Guest {
                krate: args.rust_guest_crate.clone(),
            },
            binary: args.binary,
            source: source.clone(),
        };
        outputs.push((path.clone(), rust_gen::emit(&model, &opts)));
    }
    if let Some((path, namespace)) = &args.cpp {
        let opts = cpp_gen::CppOptions {
            binary: args.binary,
            namespace: namespace.clone(),
            source: source.clone(),
        };
        outputs.push((path.clone(), cpp_gen::emit(&model, &opts)));
    }
    if let Some(path) = &args.js {
        if !args.binary {
            bail!("--js needs --binary: only the binary encoding is generated for JavaScript");
        }
        let opts = js_gen::JsOptions {
            source: source.clone(),
        };
        outputs.push((path.clone(), js_gen::emit(&model, &opts)));
    }
    for (target, flavor) in [
        (&args.guest, csharp_gen::Flavor::Guest),
        (&args.host, csharp_gen::Flavor::Host),
    ] {
        if let Some((path, namespace)) = target {
            let opts = csharp_gen::CSharpOptions {
                flavor,
                binary: args.binary,
                namespace: namespace.clone(),
                source: source.clone(),
            };
            outputs.push((path.clone(), csharp_gen::emit(&model, &opts)));
        }
    }
    if outputs.is_empty() {
        bail!(
            "nothing to generate: pass --rust, --rust-guest, --csharp-guest, --csharp-host, --cpp and/or --js"
        );
    }

    let mut stale = Vec::new();
    for (path, contents) in outputs {
        if args.check {
            if !up_to_date(&path, &contents) {
                stale.push(path.display().to_string());
            }
        } else {
            if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
                std::fs::create_dir_all(dir)?;
            }
            std::fs::write(&path, contents)
                .with_context(|| format!("writing {}", path.display()))?;
            println!("generated {}", path.display());
        }
    }
    if !stale.is_empty() {
        bail!(
            "generated files are out of date, rerun the generator: {}",
            stale.join(", ")
        );
    }
    Ok(())
}

fn up_to_date(path: &Path, contents: &str) -> bool {
    std::fs::read_to_string(path).is_ok_and(|existing| existing.replace("\r\n", "\n") == contents)
}
