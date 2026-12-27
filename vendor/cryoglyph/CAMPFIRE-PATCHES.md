# cryoglyph 0.1.0

The library sources and license files come from the [published crate](https://crates.io/crates/cryoglyph/0.1.0)
at [bb8f59f](https://github.com/iced-rs/cryoglyph/tree/bb8f59f9f075267f44448e271c867b1278bfd849).
The SHA-256 of the original archive is
`08bc795bdbccdbd461736fb163930a009da6597b226d6f6fce33e7a8eb6ec519`.

The manifest uses the workspace's patched `lru` 0.18 series
([RUSTSEC-2026-0253](https://rustsec.org/advisories/RUSTSEC-2026-0253.html)).
Only the library is included. The upstream examples, benchmarks and their
development dependencies are omitted. No Rust or shader source was changed.
Remove the local patch when Iced accepts a release with a fixed dependency.
