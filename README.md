### WasmGameQueue

## Introduction

A game command queue runtime meant to run command queues in a deterministic way.
Using WASM as a runtime, game logic can be written in several languages, using the WebAssembly Component Model to avoid too much serialization overhead.
The command queues should be runnable on different runtimes and different platforms, yet yield the same outcomes consistently.
The typical use-case would be to do server-side validation of offline play sessions.
The game logic and static data would be commands themselves, so the ruintime would not to need to have the logic baked-in.
This would allow for game logic updates, which is important for games as a service.

## Components

# System Architecture
- Component blocks
- Protocols

# Data Specifications
- Specification for the input command queue.
- Specification for the output response queue.
- Specification for the state snapshots.

# Runtimes
- Dotnet runtime
- Rust runtime
- C runtime