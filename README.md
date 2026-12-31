# FMEditor

A fast, native **Linux** real-time memory editor for Football Manager built with **Rust, GTK4, and libadwaita** — featuring the **Atlantic Slate 2.0** UI, bulk edits, reusable templates, attribute freezing, Save Guard backups, and multi-game schema support.

> **Repo:** <https://github.com/rajop35/FMEditor> &nbsp;•&nbsp; **License:** GPL-3.0-or-later

## Game Compatibility

| Game | Module | Status | Default Mode |
|---|---|---|---|
| **FM26** (`26.3.2`) | `game_plugin.dll` | **Verified** | Live R/W |
| **FM24** (`24.4`) | `fm.exe` | **Experimental** *(community testing wanted)* | Read-Only *(opt-in R/W toggle)* |
| **FM27** (`27.0`) | `game_plugin.dll` | **Experimental** *(community testing wanted)* | Read-Only *(opt-in R/W toggle)* |

Unknown patch builds fail closed into **Read-Only** mode. Because the maintainer currently only runs FM26, FM24 and FM27 schemas default to **Read-Only** until community owners verify them via [Game Build Reports](https://github.com/rajop35/FMEditor/issues/new?template=game_build_report.yml).

## Features

- **Players:** Full technical, mental, physical, goalkeeping, footedness, hidden/personality, `injury_proneness`, `CA`/`PA`, `age`/`dob`, `height`, `morale`, and `reputation` editing with instant fuzzy search, cascading League → Club filter (default top 20 + `Load All`), and per-field or one-click Freeze.
- **Clubs:** Bank balance, transfer budget/remaining, wage budget, facilities, and stadium inspection with strict pointer guards (prevents overwriting Wine/Proton `0x6FFF` DLL pointers on reserve/B clubs).
- **Nations:** Dynamic national pool explorer (top 20 + `Load All`), U21 wonderkid PA boosts, and one-click Save-to-List actions.
- **Staff:** All **32 verified FM26 staff offsets** organized into 5 clean tabs (`Coaching`, `Mental`, `Knowledge`, `Medical`, `Personality`).
- **Scout Drafts:** Auto-pick balanced squads, entire league club lists, or club staff rosters with exclusions and presets.
- **Templates & Target Lists:** Type-safe persistent lists and **10 bundled templates** (`GOAT`, `Maldini`, `MiddleClass`, `Elite Striker`, `Wonderkid Booster`, `Match Ready`, `Cruyff`, `World Class Coach`, `Tycoon Takeover`, `Youth Academy Max`) — all running async off the UI thread with mandatory diff previews.
- **Safety First:** Save Guard auto-detects active FM `.fm` writes, validates FMF headers + trailing zstd indices before backing up (keeps the newest 3 verified snapshots), re-verifies UIDs before every live write, and logs exact `(ID, field, address, old -> new)` writes in the **Logs** tab.
- **Performance:** Shared `Arc` freeze snapshots, background coalesced TOML saver, `O(N)` `upsert_batch()` dedup, single-struct stack reads in `apply_batch()`, and lazy/capped Journal & Dashboard rendering.

## Install

### Option 1 — Prebuilt Release Tarball (Linux x86_64)
1. Download `FMEditor-v*-linux-x86_64.tar.gz` from [Releases](https://github.com/rajop35/FMEditor/releases).
2. Extract and run:
   ```sh
   chmod +x install.sh
   ./install.sh
   ```
3. Launch **FMEditor** from your application launcher or run `fmeditor`.

### Option 2 — Build from Source
Requires Rust (`edition = "2021"`), GTK4, libadwaita, and their development headers.

```sh
git clone https://github.com/rajop35/FMEditor.git
cd FMEditor
cargo test --workspace --release
cargo build --release -p fmeditor-gtk
install -m 755 target/release/fmeditor-gtk ~/.local/bin/fmeditor
```

Run `fmeditor --demo` anytime to explore without a game running.

## Data Locations

- Edit journal: `~/.local/share/fmeditor/journal/edits.jsonl`
- Freeze rules: `~/.local/share/fmeditor/freezes/<game>-<save-fingerprint>.toml`
- Save Guard backups (capped at 3 newest verified): `~/.local/share/fmeditor/backups/auto-guard/`
- User templates: `~/.config/fmeditor/templates/`
- User profiles: `~/.config/fmeditor/profiles/`

## Safety Advice

- Always enable **Rolling 3-file Autosave** inside Football Manager.
- Never force-write onto an unverified build or `Experimental` schema without backing up your save first.
- Offline binary `.fm` save editing is intentionally not implemented — edit live memory while the game runs, then save inside FM.

## Credits & License

- Licensed under **GNU GPL v3.0 or later** — see [LICENSE](LICENSE).
- FM24, FM26, and FM27 memory-layout research and offset tables are derived from **[`barak14/fm-editor`](https://github.com/barak14/fm-editor)** (GPL-3.0-or-later).
