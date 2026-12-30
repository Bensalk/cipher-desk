# ironrdp-server (Cipher Desk copy)

A copy of [ironrdp-server 0.13.0](https://crates.io/crates/ironrdp-server) from
[Devolutions IronRDP](https://github.com/Devolutions/IronRDP) (MIT OR Apache-2.0,
see `LICENSE-MIT` and `LICENSE-APACHE`). It runs the "Share screen" Host.

Why a copy: Cipher Desk needs changes inside the host engine that upstream does
not have (see the list below: ask-to-connect refusal, two-step cookie check,
silent-connection limit, input blocked before approval, RemoteFX quality, one-piece
picture updates, lossless Best quality). The rest of Cipher Desk uses the published
IronRDP 0.13 crates, except `ironrdp-egfx` (also a copy, see its own
`README-CIPHER-DESK.md`).

Changes from 0.13.0:

- `server.rs`: works with ironrdp-acceptor 0.13: the static channels come back
  only on the first activation (kept on a reactivation) and
  `Acceptor::new_deactivation_reactivation` no longer takes them, the same as
  upstream ironrdp-server 0.14.0.
- `server.rs`: `dispatch_display_update` writes a timing note to the log
  (`slow_update_note`) when one picture update takes 40 ms or more to encode
  and write to the network: encode time, write time, size in KB and the area.
  At most 5 notes a second; nothing else about the picture is logged.
- `Cargo.toml`: IronRDP 0.13 crate family (acceptor, async, connector, tokio); optional helpers removed (their
  features are kept as empty names so the source still builds). The lossless
  `qoi` / `qoiz` codecs are kept, with the same libraries as the viewer side.
  The `rayon` feature works again as upstream (RemoteFX tiles encoded on all
  CPU cores); Cipher Desk's host turns it on.
  The `egfx` feature works again as upstream (graphics pipeline with
  ironrdp-egfx 0.5, no OpenH264); Cipher Desk's host turns it on for the
  "Video" picture level and brings its own H.264 encoder (`rust/media`).
- `encoder/rfx.rs`, `encoder/mod.rs`, `server.rs`: RemoteFX quantisation
  follows the viewer's quality setting (`RfxQuality`): sharpest values for a
  32-bit colour viewer, the usual (default) values for a viewer that asks for
  16-bit colour ("Speed").
  Upstream always uses the default values. The log warns about a slow bitmap
  from 250 ms on (upstream: 10 ms).
- `server.rs`: `set_honor_client_desktop_size` takes an optional size in
  acceptor 0.12 and later; `serve()` added so the caller binds the port itself; CredSSP
  uses a network client that refuses all requests (no Kerberos, so no HTTP
  client is needed).
- `server.rs`: when the display handler refuses a viewer (`updates()` fails,
  e.g. "ask to connect" was declined), the server first sends
  `ServerSetErrorInfo(ServerDeniedConnection)` as a Share Data PDU, so the
  viewer reports a refusal instead of a lost connection and does not
  reconnect by itself.
- `server.rs`, `lib.rs`: `CookieCheck` / `set_cookie_check`: after the
  password (CredSSP) is accepted, the client's Client Info cookie is checked
  (two-step verification), together with the client's address, so a
  remembered device can be shown in a list; a refused client gets
  `ServerSetErrorInfo(ServerFreshCredentialsRequired)` and is closed.
- `server.rs`: `ConnectionHandler::on_accept` also receives the accepted
  connection's own local address (`stream.local_addr()`), not just the
  listener's (which may be bound to all interfaces). Lets a handler check
  which network interface a connection actually arrived on, not only what
  address the peer claims — see `rust/host/src/limiter.rs`
  `local_address_allowed` and `docs/THREAT_MODEL.md` H7.
- `server.rs`: input the client sends while the connection is still being
  finalised (the acceptor's input backlog) is dropped instead of applied.
  Upstream applies it before `client_loop` asks the display handler for
  updates, which is where "ask to connect" waits for the person at the
  computer, so an unapproved viewer could type on the computer.
  `scripts/check-policy.sh` fails if the backlog handling comes back.

- `server.rs`: a new connection must send its first bytes within 10 seconds
  (`FIRST_BYTES_TIMEOUT`); one that closes at once is dropped quietly, one that
  stays silent is closed and reported to the connection handler with
  `SILENT_CONNECTION` (exported), so the lockout counts it. Connections are
  served one at a time, so a silent one used to block everyone for 30 seconds.
- `server.rs`, `Cargo.toml` (`socket2`): accepted connections get TCP
  keepalive (probe after 15 s of silence, every 5 s, 3 tries), and one write
  to the viewer may wait at most 30 seconds (`WRITE_STALL_LIMIT`, in
  `SharedWriter`). Reading, pictures and events share one writer, so a viewer
  that stopped reading used to hold the host, and the next connection, for
  minutes.
- `server.rs`: accepted connections send small messages at once
  (`TCP_NODELAY`, `send_at_once`). Otherwise a typed letter or the pointer's
  place waits until the viewer has confirmed the message before.
- `server.rs`: all parts of one display update are encoded first and then
  written in one go (upstream writes each part as soon as it is encoded), so
  the viewer gets a screen change as one piece instead of strip by strip.
- `server.rs`, `lib.rs`: `Entrance` / `Doors` / `LatecomerPolicy`: while a
  client is being served, connections go on to further servers (behind the
  "doors", on threads of their own, with the same certificate, password and
  checks). After every check has passed, the policy decides: the client is told
  that the computer is in use, the one being served is disconnected
  (`DisconnectedByOtherconnection`) and the new one told to connect again, or
  the client gets a session of its own beside the other one (one at a time;
  meant for watching: that server is built without input and clipboard). With
  `Swap` the two change places: the one being served is told to come back to
  watch (`LoadingDestination`), and its place is kept for the new one. The policy can
  ask somebody first (`agrees`); a no is `ConnectionCancelled`.
  Upstream leaves the others unanswered until the session ends.
- `server.rs`: `NewSize` / `accept_new_size`: when the desktop size changes,
  messages the client sent before it heard of it no longer end the connection.
- `server.rs`: after each picture, input, sound and other messages get their
  turn (`yield_now`). Upstream sends pictures one after the other for as long as
  the next one is ready, so on a busy computer the others wait for seconds.
- `server.rs`: of the sound that waits, the newest 10 pieces are kept (upstream:
  4); Cipher Desk's are only 20 ms long.
- `server.rs`: closing a connection's TLS may take at most 2 seconds.
- `helper.rs`: `cert.tbs_certificate` / `.subject_public_key_info` are now
  `cert.tbs_certificate()` / `.subject_public_key_info()` — `x509-cert` 0.3.0
  made these fields private and added matching accessor methods with the
  same return type. No behavior change, just following the new API.

`scripts/check-vendored-ironrdp.sh` (run in CI on every push/PR) downloads the
real 0.13.0 release from crates.io and fails if any file in `src/` differs
from it other than the five listed above — so an unreviewed change to this
copy, or a file quietly added or removed, gets caught instead of sitting here
unnoticed. Changing which files are expected to differ, or re-basing onto a
newer upstream release, means updating both this list and this copy's `check_copy` line in the
script (version, SHA-256 and changed files) together.
- `display.rs`, `server.rs`: `RdpServerDisplay::client_is` tells the display
  which client connected (name and build number), before `updates()`.
- `encoder/fast_path.rs`: "hidden pointer" and "default pointer" updates have
  no data; upstream therefore never sends them.
