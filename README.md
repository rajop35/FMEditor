# FMEditor

FMEditor is a Linux-only Rust/GTK4 + libadwaita FM26 memory-editor foundation.
The application starts in deterministic demo mode and does not attach to a
process by default. FM26's data module is `game_plugin.dll`; `fm.exe` is only
used to discover the Wine/Proton process.

## Safety status

There are no shipped game addresses or guessed offsets. The profile in
[`profiles/fm26-template.toml`](profiles/fm26-template.toml) is deliberately
`unverified`, so its witnesses can never enable live writes. A local profile
must match the PE timestamp, `SizeOfImage`, and product version, and every
runtime witness must pass before the Linux write gate opens. Writes are limited
to the verified `game_plugin.dll` image range and check expected bytes before
applying.

The current UI is demo-only. The Linux crate can discover FM26, report module
metadata, and expose a fail-closed read-only backend; decoding entity tables
from profile schemas and enabling live UI writes remain unimplemented. Even a
locally verified profile does not make the current application edit a live
save.

The demo backend seeds 12 clubs, 180 players, and 45 staff. It exercises entity
editing, bulk previews, filtering, templates, journaling, freezes, and exports
without requiring FM26 to run. No SQLite or other C database library is used.

## Build and run

Requires Rust 1.100+, GTK 4.22+, libadwaita 1.9+, and their development headers.

```sh
cargo test --workspace
cargo run --release -p fmeditor-gtk -- --demo
```

The GTK application is built with `gtk4` and `libadwaita`; Linux process and
memory support is isolated in `fmeditor-linux`, and domain behavior is in the
pure-Rust `fmeditor-core` crate.

## Profile template schema

Profiles are TOML. `status` must be explicitly changed to `verified` only after
the module identity and each witness have been independently confirmed.
`timestamp`, `size_of_image`, and `version` must match the parsed PE64 module.
Each witness uses an RVA relative to the image base, a supported integer type,
its byte width, and an expected runtime value. Signature patterns accept
hexadecimal bytes and `??` wildcards. Table entries describe field schemas;
they are not offsets and do not authorize writes by themselves.

Edit templates are TOML or JSON records containing an entity kind and rules
with a field path, mode (`set`, `floor`, `cap`, `delta`, or `percent`), typed
value, and optional position filter. Available demo templates are under
[`templates/`](templates/).

## Data locations

- Edit journal: `~/.local/share/fmeditor/journal/edits.jsonl`
- Freeze rules: `~/.local/share/fmeditor/freezes/<save-fingerprint>.toml`
- User profiles: `~/.config/fmeditor/profiles/`

FMEditor reports common ptrace, UID, and container restrictions but does not
change system security settings.
