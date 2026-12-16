# Contributing

Use stable Rust 1.96 or later with rustfmt, Clippy and the Windows MSVC toolchain.
See the [build instructions](README.md) and [workspace rules](AGENTS.md).
Use temporary directories or in-memory routes for tests. Keep real libraries
read-only and out of Git. Reproduce bugs with the smallest shareable fixture.

Preserve the original encoding and untouched CST bytes. Keep world coordinates
left-handed in f64 up to the render boundary. Use safe Rust, propagate errors
and keep new UI strings in both Traditional Chinese and English.

Run the following in PowerShell before opening a pull request.

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
$env:RUSTDOCFLAGS = '-D warnings'
cargo doc --workspace --no-deps
```

Include a regression test, the checks you ran and any remaining limitations.
For UI changes, include a 1600×900 screenshot with private paths removed.
Only submit material you can share under the project's dual licence.
