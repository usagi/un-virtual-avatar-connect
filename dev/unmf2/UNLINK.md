# UNLink integration check

Each Windows product builds from its own checkout. Dependencies come from
crates.io with exact versions and checksums in Cargo.lock. Keep adapters/unlink
in each product. UNMF 2.0.0 and UNLink 1.0.1 are published.
Run python -B audit_link.py to verify the four applications
together, including UNVET's two workspaces. Only the integration tests below
require sibling checkouts. Production builds require no local UNMF source tree.

## What is interoperable

* The existing topic strings and configuration keys still select the local session.
  The names zenoh-transport and un-motion-frame-zenoh remain in the source for now.
  No Zenoh runtime or router participates. Older binaries speaking Zenoh cannot join.
  UNMF 1.1 compatibility applies to encoded payloads over the replacement session.
* Same-user local IPC distributes motion to multiple listeners. LAN motion uses
  QUIC and a pairing code. Old TCP addresses require re-pairing. External motion
  cannot invoke local query or control handlers. VMCP stays separate.
* For explicit subject routing, pass a complete, isolated configuration group
  to un_motion_frame_migrate::generation::prepare, then export_routes from the
  selected group to a fresh file. Pass its UTF-8 JSON content in UNLINK_LOCAL_ROUTES
  to the test processes only. This variable takes JSON, not a path. Keep sender and receiver on the same generation.
  The optional per-user location is UNLink/routes-v1.json below LOCALAPPDATA
  on Windows. Never install test routes there. To revert, stop the test processes,
  remove the override and call generation::rollback on the staged group.
  This is an opt-in migration API. Startup does not rewrite user files.

## Reproduce

From this directory run python -B audit_link.py to inspect the five lockfiles
and normal dependency graphs. Use an isolated APPDATA and LOCALAPPDATA, a shared
CARGO_TARGET_DIR pointing to un-link/target/review and its debug directory on PATH.
Run serially with CARGO_PROFILE_DEV_DEBUG=0 and CARGO_PROFILE_DEV_INCREMENTAL=false.
Build the application and its runtime in each checkout, with default features.

    cargo build --locked -p un-motion -p un-motion-capturer --bins
    cargo build --locked -p un-avatar -p un-avatar-render-wgpu --bin un-avatar --bin un-avatar-renderer
    cargo build --locked -p un-connect -p virtual-avatar-connect --bin un-connect --bin un-connect-cli
    cargo build --locked --manifest-path apps/native/Cargo.toml --bins

From the frame workspace at tag 2.0.0 run cargo test --locked --workspace
--all-features -- --test-threads=1 --skip a_waiting_pc.
For the opt-in example check set UNMF_TEST_CONNECT_REPO to the Connect checkout and
run cargo test -p un-motion-frame-migrate --lib repository_examples -- --ignored.
From this directory build series-link-check and pass the absolute path of the
virtual-avatar-connect library test executable as its only argument. This uses
isolated_companion_peer, a synthetic publisher, and ephemeral endpoints.

The private process suite in un-link/integration/run_hosts.py uses the registry
and needs the separate DeNoise test helper. It starts test
hosts from the products' library test binaries. Camera, game, production settings,
and interactive application windows are outside this check.
