# ironrdp-acceptor 0.12.0 — Cipher Desk copy

An unmodified copy of `ironrdp-acceptor` 0.12.0 (Devolutions IronRDP, MIT OR
Apache-2.0) from crates.io, used through `[patch.crates-io]`, with **only**
the changes needed to build against `sspi` 0.24 and `picky` 7.0.0-rc.31.

Why: the published 0.12.0 pins `sspi` 0.23 / `picky` 7.0.0-rc.26, which pin
`rsa` 0.10.0-rc.18 (RUSTSEC-2023-0071, timing attack). `sspi` 0.24 uses the
fixed `rsa` 0.10.0.

The changes are the same as the upstream IronRDP change "update sspi to 0.24
and picky to rc.31" (Devolutions/IronRDP#2699, commit 64e7e5a), applied to
0.12.0. Remove this copy once a published `ironrdp-acceptor` release depends on
`sspi` 0.24 or later.

Changes:
- `Cargo.toml`: adds `secrecy` 0.10 (sspi 0.24 keeps passwords in it).
- `src/connection.rs`: the received password is read with `expose_secret()`
  instead of `as_ref()` (same value).
- `src/credssp.rs`: `NegotiateConfig` built with its constructor.
