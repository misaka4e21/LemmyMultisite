# Build performance

For native development, keep the same `target` directory between builds. Cargo
uses it for incremental builds and compiled dependencies, including Diesel.
Check only the server when an executable is not needed:

```sh
cargo check -p lemmy_server
```

Build only the server to run it (the disposable development server script
already uses this command):

```sh
cargo build -p lemmy_server
```

Use the same toolchain and features across builds to maximize cache reuse.
`cargo check` and `cargo build` maintain different artifacts, so switching
between them can require additional compilation. Avoid `cargo clean` unless
the cache actually needs to be discarded.

Docker builds require BuildKit. The dependency layer is exported to the GitHub
Actions cache, and a separate BuildKit cache mount retains incremental artifacts
on the local builder. Both debug and release builds use the same persistent
mount, with Cargo keeping their artifacts in separate profile directories.
The cache is builder-local and can be evicted; a build on another builder can
still restore dependencies from the exported image-layer cache. Changing the
toolchain, profile, features, or dependencies can cause recompilation.

The release profile retains fat LTO, optimization level 3, and one codegen
unit. The `local_site` schema has more than 64 columns, so Diesel's
`128-column-tables` feature is required and its first compilation is expensive.
To inspect actual compilation costs, run `cargo build -p lemmy_server --timings`
and open the generated report under `target/cargo-timings/`.
