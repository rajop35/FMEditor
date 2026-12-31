use crate::widgets::{chip, section_label};
use adw::prelude::*;
use std::path::Path;

pub fn build(page: &gtk::Box) {
    let scroll = gtk::ScrolledWindow::builder().vexpand(true).build();
    let content = gtk::Box::new(gtk::Orientation::Vertical, 12);
    scroll.set_child(Some(&content));
    page.append(&scroll);

    // Safety banner
    let banner = gtk::Box::new(gtk::Orientation::Vertical, 4);
    banner.add_css_class("retro-banner");
    banner.append(&section_label("Write-Gate Safety Policy"));
    let warn = gtk::Label::new(Some(
        "Live writes are locked by default. Only a profile marked status = \"verified\" whose PE timestamp, \
         SizeOfImage, and product version match game_plugin.dll — AND where every runtime witness passes — can open the write gate.",
    ));
    warn.set_wrap(true);
    warn.set_xalign(0.0);
    banner.append(&warn);
    content.append(&banner);

    // Loaded profiles panel
    let prof_panel = gtk::Box::new(gtk::Orientation::Vertical, 6);
    prof_panel.add_css_class("retro-panel");
    prof_panel.append(&section_label("Installed Profiles (Bundled + ~/.config/fmeditor/profiles/)"));
    for path in fmeditor_linux::profile::Profile::bundled_and_user_profiles() {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        match fmeditor_linux::profile::Profile::load(&path) {
            Ok(p) => {
                let badge = if p.status.eq_ignore_ascii_case("verified") {
                    chip("VERIFIED", "chip-ok")
                } else {
                    chip("UNVERIFIED", "chip-ban")
                };
                row.append(&badge);
                let lbl = gtk::Label::new(Some(&format!(
                    "{}  •  {}  •  {} witness(es)  •  {}",
                    p.name,
                    p.module,
                    p.witnesses.len(),
                    path.display()
                )));
                lbl.add_css_class("retro-mono");
                lbl.set_xalign(0.0);
                lbl.set_wrap(true);
                row.append(&lbl);
            }
            Err(e) => {
                row.append(&chip("INVALID", "chip-inj"));
                row.append(&gtk::Label::new(Some(&format!("{}: {e}", path.display()))));
            }
        }
        prof_panel.append(&row);
    }
    content.append(&prof_panel);

    // Real PE64 inspector
    let pe_panel = gtk::Box::new(gtk::Orientation::Vertical, 8);
    pe_panel.add_css_class("retro-panel");
    pe_panel.append(&section_label("PE64 Module Inspector (fm.exe / game_plugin.dll)"));
    let pe_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let game_combo = gtk::ComboBoxText::new();
    for (id, label) in [("fm24", "FM24 (fm.exe)"), ("fm26", "FM26 (game_plugin.dll)"), ("fm27", "FM27 (game_plugin.dll)")] {
        game_combo.append(Some(id), label);
    }
    game_combo.set_active_id(Some("fm26"));
    let pe_entry = gtk::Entry::new();
    pe_entry.set_hexpand(true);
    pe_entry.set_placeholder_text(Some("Path to fm.exe or game_plugin.dll"));
    let pe_btn = gtk::Button::with_label("Inspect PE64");
    pe_btn.add_css_class("retro-gold");
    pe_row.append(&game_combo);
    pe_row.append(&pe_entry);
    pe_row.append(&pe_btn);
    pe_panel.append(&pe_row);

    let pe_out = gtk::Label::new(Some("Select a game version and enter the path to fm.exe (FM24) or game_plugin.dll (FM26/FM27) to extract SizeOfImage, TimeDateStamp, sections, and a skeleton TOML profile."));
    pe_out.add_css_class("retro-mono");
    pe_out.set_xalign(0.0);
    pe_out.set_wrap(true);
    pe_out.set_selectable(true);
    pe_panel.append(&pe_out);

    let pe_out_cb = pe_out.clone();
    let game_cb = game_combo.clone();
    pe_btn.connect_clicked(move |_| {
        let path_str = pe_entry.text().trim().to_owned();
        if path_str.is_empty() {
            pe_out_cb.set_text("Enter a path to fm.exe or game_plugin.dll first.");
            return;
        }
        let game = match game_cb.active_id().as_deref() {
            Some("fm24") => fmeditor_core::game::GameVersion::Fm24,
            Some("fm27") => fmeditor_core::game::GameVersion::Fm27,
            _ => fmeditor_core::game::GameVersion::Fm26,
        };
        let path = Path::new(&path_str);
        match fmeditor_linux::pe::parse_pe64_file(path) {
            Ok(info) => {
                let sections = info
                    .sections
                    .iter()
                    .map(|s| format!("  {:<10} VA={:#010x}  VSize={:#010x}  RawSize={:#010x}", s.name, s.virtual_address, s.virtual_size, s.raw_size))
                    .collect::<Vec<_>>()
                    .join("\n");
                let skeleton = fmeditor_linux::profile::Profile::skeleton_from_pe_for(
                    &info,
                    game,
                    &format!("Local {} profile", game.short_label()),
                );
                pe_out_cb.set_text(&format!(
                    "Product Version : {}\nTimeDateStamp   : {} ({:#x})\nSizeOfImage     : {} ({:#x})\nSections ({}):\n{sections}\n\n--- Skeleton TOML Profile ---\n{skeleton}",
                    info.product_version.as_deref().unwrap_or("n/a"),
                    info.time_date_stamp,
                    info.time_date_stamp,
                    info.size_of_image,
                    info.size_of_image,
                    info.sections.len()
                ));
            }
            Err(err) => pe_out_cb.set_text(&format!("Could not parse PE64 file: {err}")),
        }
    });
    content.append(&pe_panel);

    // Interactive AOB wildcard scanner tester
    let aob_panel = gtk::Box::new(gtk::Orientation::Vertical, 8);
    aob_panel.add_css_class("retro-panel");
    aob_panel.append(&section_label("AOB Wildcard Pattern Tester"));
    let aob_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let pattern_entry = gtk::Entry::new();
    pattern_entry.set_hexpand(true);
    pattern_entry.set_text("48 8B ?? 90");
    pattern_entry.set_placeholder_text(Some("Hex bytes with ?? wildcards"));
    let scan_btn = gtk::Button::with_label("Test Pattern");
    scan_btn.add_css_class("retro-accent");
    aob_row.append(&pattern_entry);
    aob_row.append(&scan_btn);
    aob_panel.append(&aob_row);

    let aob_out = gtk::Label::new(Some("Demo byte buffer: 48 8B 11 90 48 8B 22 90 0F 1F 00 48 8B 7F 90"));
    aob_out.add_css_class("retro-mono");
    aob_out.set_xalign(0.0);
    aob_out.set_wrap(true);
    aob_panel.append(&aob_out);

    let aob_out_cb = aob_out.clone();
    scan_btn.connect_clicked(move |_| {
        match fmeditor_linux::scanner::parse_pattern(pattern_entry.text().as_str()) {
            Ok(pattern) => {
                let demo = [
                    0x48, 0x8b, 0x11, 0x90, 0x48, 0x8b, 0x22, 0x90,
                    0x0f, 0x1f, 0x00, 0x48, 0x8b, 0x7f, 0x90,
                ];
                let hits = fmeditor_linux::scanner::scan_pattern(&demo, &pattern);
                aob_out_cb.set_text(&format!(
                    "Matched {} offset(s) in demo buffer: {hits:?}\n(Test harness only — does not scan live memory without a target process.)",
                    hits.len()
                ));
            }
            Err(err) => aob_out_cb.set_text(&format!("Invalid AOB pattern: {err}")),
        }
    });
    content.append(&aob_panel);
}
