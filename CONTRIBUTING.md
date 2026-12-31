# Contributing to FMEditor

Contributions are very welcome — especially **live verification reports for FM24 and FM27 builds**!

## Reporting / Verifying an FM24 or FM27 Build

Because the maintainer currently only runs FM26, FM24 (`fm.exe`) and FM27 (`game_plugin.dll`) ship as **Experimental** (defaulting to **Read-Only**). If you own FM24 or FM27 on Linux:

1. Back up your save and enable **Rolling 3-file Autosave** in-game.
2. Launch FMEditor and attach in **Read-Only** mode first.
3. Open the **Scanner** tab, select your game version (`FM24` or `FM27`), inspect your `fm.exe` or `game_plugin.dll`, and copy its `TimeDateStamp`, `SizeOfImage`, and sections.
4. Check whether player, club, and staff counts, names, and CA/PA decode cleanly.
5. *(Optional)* On a **disposable test save**, enable **Allow Experimental R/W** on the Dashboard, edit **one** attribute, click **Continue** and **Save**, and verify FM loads it cleanly.
6. Open a [Game Build Report](https://github.com/rajop35/FMEditor/issues/new?template=game_build_report.yml) with your findings.

## Local Development

```sh
cargo test --workspace --release
cargo build --release -p fmeditor-gtk
```

Please:
- Never commit unverified guessed offsets with `VerificationTier::Verified`.
- Add unit tests for any new schema entries (no duplicate offsets).
- Keep the existing `fm26-*` save fingerprint prefix unchanged.
