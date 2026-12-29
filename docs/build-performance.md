# Windows build performance

Baseline: `9007b0e`. Local measurements used Rust 1.97.1, MSVC, and a Ryzen 7 5700X3D. Each local measurement ran on its own.

## What changed

- `src/ritual.rs` and `src/stash.rs`: Share one read-only image reader per test process. The tests still use the real loader and the same image data.
- `src/ritual.rs`: Run the inventory, Ritual, and stash duplicate-price checks as separate tests. This lets the Rust test runner check the three layouts in parallel.
- `Cargo.toml`: Optimize only Price Oxide code in the test profile. Keep debug assertions and the official release profile unchanged.

## Measured results

| Workflow and location | Original | Reworked | Time saved |
| --- | ---: | ---: | ---: |
| Rust test execution (`Cargo.toml`, `src/ritual.rs`, `src/stash.rs`) | 394.67 s | 115.57 s | 70.7% |
| Warm test compile (`cargo test --no-run`, two samples per configuration) | 6.24 s | 5.63 s | 9.8% |
| Warm release rebuild after a source edit (standard vs. local incremental, two samples each) | 20.49 s | 4.27 s | 79.2% |
| GitHub Windows job (`.github/workflows/windows-build.yml`, parallel trial) | 85.5 s | 94 s | −9.9%; reverted |

Rust test execution excludes compilation. The final test command took 127.26 s with dependencies already built. The same cases passed before and after. The count increased from 81 to 83 because three layout checks now report separately.

The release rebuild measurements used the same change to a CLI help string with the dependency cache present. The first local incremental build took 17.49 s and is not part of the rebuild comparison. An empty-target baseline build took 177.69 s. The empty-target baseline test run took about 505 s, including compilation. No empty-target reworked timings were collected.

The GitHub comparison uses median job time from manual dispatches with exact dependency cache hits. The [original job](https://github.com/Zethu5/price-oxide/actions/runs/52488133017) took 83 s and 88 s. The parallel trial took 103 s, 94 s, and 90 s ([first two runs](https://github.com/Zethu5/price-oxide/actions/runs/52491528868), [third run](https://github.com/Zethu5/price-oxide/actions/runs/52491913674)). The trial finished the same checks and uploaded the executable, but it did not improve total job time. No release was published. Recent original jobs on `main` took 96–131 s, including publication.

The final `cargo check` passed. All three update helper cases passed. The standard release executable produced the same Waystone and Tablet query output as the baseline. The benchmark did not change the installed desktop app or run interactive desktop tests.

## Repeat the local measurements

1. Run `cargo test --locked --features desktop-launcher --timings`. Read the test execution time on the `test result:` line.
2. Run `cargo build --release --locked --features desktop-launcher --timings`. Make a small source edit and repeat the command.
3. Set `$env:CARGO_PROFILE_RELEASE_INCREMENTAL = 'true'` in a separate PowerShell session. Build once, then time the same source edit again.

Use an isolated worktree for these measurements. Cargo writes compiler timings to `cargo-timings` under the target directory. Use the local incremental setting only for development builds.

## Research and rejected changes

- [Cargo profiles](https://doc.rust-lang.org/cargo/reference/profiles.html) describe package overrides and incremental compilation. A first incremental build does not measure the benefit of later edits.
- [The Rust test runner](https://doc.rust-lang.org/book/ch11-02-running-tests.html) runs independent tests in parallel. [`OnceLock`](https://doc.rust-lang.org/std/sync/struct.OnceLock.html) permits one initialization across test threads.
- [Cargo build timings](https://doc.rust-lang.org/cargo/reference/timings.html) identify expensive compiler tasks. On the empty-target release build, `aws-lc-sys`, `vello_cpu`, and `windows` took 116 s, 85 s, and 65 s. These tasks overlapped.
- The generated asset index did not improve local builds. The rewrite was removed. Offline Cargo also failed to find `image` after a GitHub cache hit. Keep network access until the cache includes the registry metadata Cargo needs.
