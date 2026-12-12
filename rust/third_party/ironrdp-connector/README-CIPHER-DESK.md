# ironrdp-connector 0.12.0 — Cipher Desk copy

An unmodified copy of `ironrdp-connector` 0.12.0 (Devolutions IronRDP, MIT OR
Apache-2.0) from crates.io, used through `[patch.crates-io]`, with **only**
the changes needed to build against `sspi` 0.24 and `picky` 7.0.0-rc.31.

Why: the published 0.12.0 pins `sspi` 0.23 / `picky` 7.0.0-rc.26, which pin
`rsa` 0.10.0-rc.18 (RUSTSEC-2023-0071, timing attack). `sspi` 0.24 uses the
fixed `rsa` 0.10.0.

The changes are the same as the upstream IronRDP change "update sspi to 0.24
and picky to rc.31" (Devolutions/IronRDP#2699, commit 64e7e5a), applied to
0.12.0. Remove this copy once a published `ironrdp-connector` release depends on
`sspi` 0.24 or later.

Changes (all in `src/credssp.rs`, plus `Cargo.toml` versions):
- `Cargo.toml`: `sspi` 0.23 → 0.24, `picky` =7.0.0-rc.26 → =7.0.0-rc.31,
  `picky-asn1-x509` 0.15 → 0.16.
- `KerberosConfig` / `NegotiateConfig` built with their constructors (they
  are `#[non_exhaustive]` in sspi 0.24). The KDC setting keeps its meaning:
  the same optional URL, now wrapped in `KdcResolution::KdcUrl`.
- `SmartCardIdentity` gains `ca_cert: None` (as upstream); smart-card logon
  is not used by Cipher Desk.
- `sspi::Secret` is gone; the emulated smart-card PIN uses `.into()`.
- `src/connection.rs`: one `#[expect(single_use_lifetimes)]` changed to
  `#[allow(...)]` (the lint no longer fires; no code change).
