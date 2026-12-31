use crate::{
    widgets::{chip, section_label, stat_tile},
    AppState,
};
use adw::prelude::*;
use fmeditor_core::{
    backend::BackendMode,
    freeze::FreezeManager,
    mock::MockFm26Backend,
    model::EntityKind,
    GameBackend,
};
use fmeditor_linux::saves::SaveFileInfo;
use gtk::glib;
use std::{path::PathBuf, rc::Rc, sync::Arc};

pub fn build(page: &gtk::Box, state: &AppState) {
    let scroll = gtk::ScrolledWindow::builder().vexpand(true).build();
    let content = gtk::Box::new(gtk::Orientation::Vertical, 12);
    scroll.set_child(Some(&content));
    page.append(&scroll);

    // Unmistakable 3-card Connection Status LED Strip
    let conn_row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    let (proc_card, proc_val) = conn_card("FM26 Process", "Not scanned", "conn-off", "conn-val-off");
    let (mem_card, mem_val) = conn_card("Memory Access", "Demo data", "conn-off", "conn-val-off");
    let (save_card, save_val) = conn_card("Linked Save", "None", "conn-off", "conn-val-off");
    conn_row.append(&proc_card);
    conn_row.append(&mem_card);
    conn_row.append(&save_card);
    content.append(&conn_row);

    let st_conn = state.clone();
    let proc_card_ref = proc_card.clone();
    let proc_val_ref = proc_val.clone();
    let mem_card_ref = mem_card.clone();
    let mem_val_ref = mem_val.clone();
    let save_card_ref = save_card.clone();
    let save_val_ref = save_val.clone();
    state.on_refresh_kinds(
        vec![crate::ChangeKind::BackendSwapped, crate::ChangeKind::Status],
        move || {
            let mode = st_conn.backend().mode();
        match *st_conn.detected_pid.borrow() {
            Some(pid) => {
                set_conn_state(&proc_card_ref, &proc_val_ref, &format!("PID {pid}"), "conn-ok", "conn-val-ok");
            }
            None => {
                set_conn_state(&proc_card_ref, &proc_val_ref, "Not connected", "conn-off", "conn-val-off");
            }
        }
        match mode {
            BackendMode::LiveReadWrite => set_conn_state(&mem_card_ref, &mem_val_ref, "Live (Read-Write)", "conn-ok", "conn-val-ok"),
            BackendMode::LiveReadOnly => set_conn_state(&mem_card_ref, &mem_val_ref, "Live (Read-Only)", "conn-warn", "conn-val-warn"),
            BackendMode::Demo => set_conn_state(&mem_card_ref, &mem_val_ref, "Demo data", "conn-off", "conn-val-off"),
        }
        match st_conn.active_save_name.borrow().as_deref() {
            Some(name) => {
                set_conn_state(&save_card_ref, &save_val_ref, name, "conn-ok", "conn-val-ok");
            }
            None => {
                set_conn_state(&save_card_ref, &save_val_ref, "None", "conn-off", "conn-val-off");
            }
        }
    });

    let info = gtk::Label::new(Some(
        "Attach to a running FM26 session to edit live players, staff, and clubs. \
         Linking a .fm save ties backups and Freeze rules to that save without modifying the file on disk.",
    ));
    info.add_css_class("retro-dim");
    info.set_wrap(true);
    info.set_xalign(0.0);
    content.append(&info);

    // Quick stats row
    let stats_row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    let p_count = state.backend().entity_count(EntityKind::Player);
    let c_count = state.backend().entity_count(EntityKind::Club);
    let s_count = state.backend().entity_count(EntityKind::Staff);
    let (p_tile, p_val) = stat_tile("Players", &p_count.to_string());
    let (c_tile, c_val) = stat_tile("Clubs", &c_count.to_string());
    let (s_tile, s_val) = stat_tile("Staff", &s_count.to_string());
    let (j_tile, j_val) = stat_tile("Journal Batches", &state.journal.borrow().batches().len().to_string());
    let (f_tile, f_val) = stat_tile("Active Freezes", &state.freezes.borrow().rules.len().to_string());
    stats_row.append(&p_tile);
    stats_row.append(&c_tile);
    stats_row.append(&s_tile);
    stats_row.append(&j_tile);
    stats_row.append(&f_tile);
    content.append(&stats_row);

    let st_refresh = state.clone();
    let p_val_ref = p_val.clone();
    let c_val_ref = c_val.clone();
    let s_val_ref = s_val.clone();
    state.on_refresh_kinds(vec![crate::ChangeKind::BackendSwapped], move || {
        let be = st_refresh.backend();
        p_val_ref.set_text(&be.entity_count(EntityKind::Player).to_string());
        c_val_ref.set_text(&be.entity_count(EntityKind::Club).to_string());
        s_val_ref.set_text(&be.entity_count(EntityKind::Staff).to_string());
    });
    let st_counts = state.clone();
    state.on_refresh_kinds(
        vec![
            crate::ChangeKind::BackendSwapped,
            crate::ChangeKind::Entities,
            crate::ChangeKind::Freezes,
            crate::ChangeKind::Journal,
        ],
        move || {
            j_val.set_text(&st_counts.journal.borrow().batches().len().to_string());
            f_val.set_text(&st_counts.freezes.borrow().rules.len().to_string());
        },
    );

    // Live process discovery panel
    let proc_panel = gtk::Box::new(gtk::Orientation::Vertical, 8);
    proc_panel.add_css_class("retro-panel");
    proc_panel.append(&section_label("Live Football Manager Connection (FM24 / FM26 / FM27)"));
    let scan_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let scan_btn = gtk::Button::with_label("Scan Process");
    let attach_ro_btn = gtk::Button::with_label("Attach Read-Only");
    let attach_rw_btn = gtk::Button::with_label("Attach Read-Write");
    attach_rw_btn.add_css_class("retro-accent");
    let demo_btn = gtk::Button::with_label("Demo Mode");
    let proc_hint = gtk::Label::new(Some("Auto-detects FM24 (fm.exe), FM26 & FM27 (game_plugin.dll)"));
    proc_hint.add_css_class("retro-dim");
    scan_row.append(&scan_btn);
    scan_row.append(&attach_ro_btn);
    scan_row.append(&attach_rw_btn);
    scan_row.append(&demo_btn);
    scan_row.append(&proc_hint);
    proc_panel.append(&scan_row);

    let opts_row = gtk::Box::new(gtk::Orientation::Horizontal, 16);
    let auto_attach_chk = gtk::CheckButton::with_label("Auto-attach on launch (FM26 Verified R/W • FM24/27 R/O)");
    auto_attach_chk.set_active(fmeditor_core::settings::AppSettings::load_default().auto_attach_on_launch);
    auto_attach_chk.connect_toggled(|chk| {
        let s = fmeditor_core::settings::AppSettings {
            auto_attach_on_launch: chk.is_active(),
        };
        let _ = s.save_default();
    });
    let exp_rw_chk = gtk::CheckButton::with_label("Allow Experimental R/W (FM24 / FM27)");
    exp_rw_chk.set_active(state.allow_experimental_writes.get());
    exp_rw_chk.set_tooltip_text(Some(
        "FM24 and FM27 schemas are sourced from open-source layouts and default to Read-Only. Enable only on a backed-up test save.",
    ));
    let exp_flag = Rc::clone(&state.allow_experimental_writes);
    exp_rw_chk.connect_toggled(move |chk| exp_flag.set(chk.is_active()));
    opts_row.append(&auto_attach_chk);
    opts_row.append(&exp_rw_chk);
    proc_panel.append(&opts_row);

    let proc_output = gtk::Label::new(Some("Press SCAN to inspect running processes for fm.exe and game_plugin.dll."));
    proc_output.add_css_class("retro-mono");
    proc_output.set_xalign(0.0);
    proc_output.set_wrap(true);
    proc_output.set_selectable(true);
    proc_panel.append(&proc_output);

    let proc_out_cb = proc_output.clone();
    let st_scan = state.clone();
    scan_btn.connect_clicked(move |_| {
        proc_out_cb.set_text("Scanning /proc for FM26 Wine/Proton processes…");
        let output = proc_out_cb.clone();
        let st_ui = st_scan.clone();
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let _ = tx.send_blocking(fmeditor_linux::discovery::scan_processes());
        });
        glib::spawn_future_local(async move {
            match rx.recv().await {
                Ok(candidates) if candidates.is_empty() => {
                    *st_ui.detected_pid.borrow_mut() = None;
                    st_ui.notify_kind(crate::ChangeKind::Status, "No running fm.exe process found — staying in Demo mode.");
                    output.set_text(
                        "No running fm.exe process detected.\n\
                         Launch FM26 via Steam/Proton, Heroic, Lutris, or Bottles, then scan again.",
                    );
                }
                Ok(candidates) => {
                    let first_pid = candidates.first().map(|c| c.pid);
                    *st_ui.detected_pid.borrow_mut() = first_pid;
                    if let Some(pid) = first_pid {
                        st_ui.notify_kind(crate::ChangeKind::Status, &format!(
                            "[GAME FOUND] PID {pid} detected (memory editing locked R/O — no verified profile)."
                        ));
                    }
                    let lines: Vec<String> = candidates
                        .iter()
                        .map(|c| {
                            let game_tag = c
                                .game_version
                                .map(|g| g.short_label())
                                .unwrap_or("FM?");
                            let mod_name = c
                                .game_version
                                .map(|g| g.module_name())
                                .unwrap_or("game_plugin.dll");
                            let base_str = c
                                .module_base
                                .map(|b| format!(" @ {b:#x}"))
                                .unwrap_or_default();
                            let mod_line = c
                                .plugin_info
                                .as_ref()
                                .map(|pe| {
                                    format!(
                                        "{mod_name}{base_str} | v{} | ts={} | SizeOfImage={:#x} | {} section(s)",
                                        pe.product_version.as_deref().unwrap_or("n/a"),
                                        pe.time_date_stamp,
                                        pe.size_of_image,
                                        pe.sections.len()
                                    )
                                })
                                .unwrap_or_else(|| format!("{mod_name} not yet mapped"));
                            format!(
                                "[{} • {game_tag}] PID {} | {}\n  Prefix: {}\n  Module: {}",
                                c.launcher.label(),
                                c.pid,
                                c.executable.display(),
                                c.wine_prefix
                                    .as_ref()
                                    .map(|p| p.display().to_string())
                                    .unwrap_or_else(|| "unknown".into()),
                                mod_line
                            )
                        })
                        .collect();
                    output.set_text(&format!(
                        "{}\n\nNote: Live entity writes stay locked until a matching verified profile passes all witnesses.",
                        lines.join("\n\n")
                    ));
                }
                Err(e) => output.set_text(&format!("Scan worker error: {e}")),
            }
        });
    });
    content.append(&proc_panel);

    // FM26 Save File (.fm) Finder & Safe Backup Panel
    let save_panel = gtk::Box::new(gtk::Orientation::Vertical, 8);
    save_panel.add_css_class("retro-panel");
    save_panel.append(&section_label("FM26 Save Files (.fm) — Discovery, Fingerprint & Safe Backup"));
    let save_explain = gtk::Label::new(Some(
        "FM26 .fm files are compressed proprietary binaries. FMEditor discovers them so you can fingerprint \
         per-save freeze rules and create timestamped backups before editing a live session.",
    ));
    save_explain.add_css_class("retro-dim");
    save_explain.set_wrap(true);
    save_explain.set_xalign(0.0);
    save_panel.append(&save_explain);

    let save_controls = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let custom_dir = gtk::Entry::new();
    custom_dir.set_hexpand(true);
    custom_dir.set_placeholder_text(Some("Custom save folder (optional)"));
    let find_saves_btn = gtk::Button::with_label("Scan Saves");
    find_saves_btn.add_css_class("retro-gold");
    save_controls.append(&custom_dir);
    save_controls.append(&find_saves_btn);
    save_panel.append(&save_controls);

    let save_list = gtk::ListBox::new();
    save_list.add_css_class("retro-list");
    save_list.set_selection_mode(gtk::SelectionMode::None);
    let save_status = gtk::Label::new(Some("Active save fingerprint: demo-save-v1"));
    save_status.add_css_class("retro-mono");
    save_status.set_xalign(0.0);
    save_status.set_wrap(true);
    save_panel.append(&save_status);
    save_panel.append(&save_list);

    let last_saves: Rc<std::cell::RefCell<Vec<SaveFileInfo>>> = Rc::new(std::cell::RefCell::new(Vec::new()));
    let render_saves: Rc<dyn Fn()> = {
        let list_ui = save_list.clone();
        let status_ui = save_status.clone();
        let state_ui = state.clone();
        let saves_ref = Rc::clone(&last_saves);
        Rc::new(move || {
            while let Some(child) = list_ui.first_child() {
                list_ui.remove(&child);
            }
            for save in saves_ref.borrow().iter().cloned() {
                list_ui.append(&build_save_row(save, state_ui.clone(), status_ui.clone()));
            }
        })
    };

    let render_saves_on_refresh = Rc::clone(&render_saves);
    let saves_on_refresh = Rc::clone(&last_saves);
    state.on_refresh_kinds(
        vec![crate::ChangeKind::BackendSwapped, crate::ChangeKind::Status],
        move || {
            if !saves_on_refresh.borrow().is_empty() {
                render_saves_on_refresh();
            }
        },
    );

    let st_save = state.clone();
    let list_cb = save_list.clone();
    let status_cb = save_status.clone();
    let dir_cb = custom_dir.clone();
    let saves_cb = Rc::clone(&last_saves);
    let render_cb = Rc::clone(&render_saves);
    find_saves_btn.connect_clicked(move |_| {
        let extra = {
            let txt = dir_cb.text().trim().to_owned();
            if txt.is_empty() {
                Vec::new()
            } else {
                vec![PathBuf::from(txt)]
            }
        };
        status_cb.set_text("Scanning standard Linux / Proton / Wine save locations for *.fm…");
        let list_ui = list_cb.clone();
        let status_ui = status_cb.clone();
        let saves_ui = Rc::clone(&saves_cb);
        let render_ui = Rc::clone(&render_cb);
        let _ = &st_save;
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let _ = tx.send_blocking(fmeditor_linux::saves::discover_fm26_saves(&extra));
        });
        glib::spawn_future_local(async move {
            match rx.recv().await {
                Ok(saves) if saves.is_empty() => {
                    saves_ui.borrow_mut().clear();
                    while let Some(child) = list_ui.first_child() {
                        list_ui.remove(&child);
                    }
                    status_ui.set_text(
                        "No .fm save files found in default paths. Save a career in FM26 or enter a custom folder above.",
                    );
                }
                Ok(saves) => {
                    status_ui.set_text(&format!("Found {} FM26 save file(s).", saves.len()));
                    *saves_ui.borrow_mut() = saves;
                    render_ui();
                }
                Err(e) => status_ui.set_text(&format!("Save scan error: {e}")),
            }
        });
    });
    content.append(&save_panel);

    // Environment & ptrace diagnostics
    let diag_panel = gtk::Box::new(gtk::Orientation::Vertical, 6);
    diag_panel.add_css_class("retro-panel");
    diag_panel.append(&section_label("Linux Environment Diagnostics"));
    let proc_out_cb = proc_output.clone();
    let st_ro = state.clone();
    attach_ro_btn.connect_clicked(move |_| {
        attach_live_fm26(&st_ro, &proc_out_cb, false);
    });
    let proc_out_rw = proc_output.clone();
    let st_rw = state.clone();
    attach_rw_btn.connect_clicked(move |_| {
        attach_live_fm26(&st_rw, &proc_out_rw, true);
    });
    let proc_out_demo = proc_output.clone();
    let st_demo = state.clone();
    demo_btn.connect_clicked(move |_| {
        *st_demo.detected_pid.borrow_mut() = None;
        st_demo.set_backend(Arc::new(MockFm26Backend::new()), "Switched to demo database.");
        proc_out_demo.set_text("Demo database restored (180 players, 12 clubs, 45 staff).");
    });

    let all_diags: Vec<_> = fmeditor_linux::env_check::diagnostics(None)
        .into_iter()
        .chain(state.backend().diagnostics())
        .collect();
    if all_diags.is_empty() {
        let ok = gtk::Label::new(Some("All Linux environment checks passed (ptrace_scope = 0)."));
        ok.add_css_class("diff-changed");
        ok.set_xalign(0.0);
        diag_panel.append(&ok);
    } else {
        for diag in all_diags {
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            let badge_css = match diag.severity.as_str() {
                "error" => "chip-inj",
                "warning" => "chip-ban",
                _ => "chip-loan",
            };
            row.append(&chip(&diag.severity.to_uppercase(), badge_css));
            let text = match &diag.remediation {
                Some(fix) => format!("{} — {}", diag.message, fix),
                None => diag.message.clone(),
            };
            let lbl = gtk::Label::new(Some(&text));
            lbl.set_wrap(true);
            lbl.set_xalign(0.0);
            lbl.add_css_class("retro-mono");
            row.append(&lbl);
            diag_panel.append(&row);
        }
    }
    content.append(&diag_panel);
}

fn build_save_row(save: SaveFileInfo, state: AppState, status_ui: gtk::Label) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    row.set_margin_top(4);
    row.set_margin_bottom(4);
    row.set_margin_start(6);
    row.set_margin_end(6);

    let info_box = gtk::Box::new(gtk::Orientation::Vertical, 2);
    info_box.set_hexpand(true);
    let title = gtk::Label::new(Some(&format!("{}  ({})", save.name, save.size_human())));
    title.add_css_class("retro-mono");
    title.set_xalign(0.0);
    let sub = gtk::Label::new(Some(&format!(
        "{} • {} • {}",
        save.source_hint,
        save.fingerprint,
        save.path.display()
    )));
    sub.add_css_class("retro-dim");
    sub.set_xalign(0.0);
    sub.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
    info_box.append(&title);
    info_box.append(&sub);
    row.append(&info_box);
    if let Some(gv) = save.game_version {
        row.append(&chip(
            gv.short_label(),
            if gv == fmeditor_core::game::GameVersion::Fm26 { "chip-ok" } else { "chip-loan" },
        ));
    }

    let save_for_link = Rc::new(save.clone());
    let is_linked = save.is_valid && *state.active_save_fingerprint.borrow() == save.fingerprint;
    let link_btn = gtk::Button::with_label(if !save.is_valid {
        "Unusable"
    } else if is_linked {
        "Linked"
    } else {
        "Link"
    });
    if !save.is_valid {
        row.append(&chip("CORRUPT / TRUNCATED", "chip-inj"));
        link_btn.set_sensitive(false);
        link_btn.set_tooltip_text(Some(
            "This .fm file has a missing/truncated FMF tail index (shows 0.0 MB / 1900 in FM26) and cannot be linked.",
        ));
    } else if is_linked {
        link_btn.add_css_class("retro-accent");
        row.append(&chip("ACTIVE SAVE", "chip-ok"));
    }
    let st_link = state.clone();
    let status_link = status_ui.clone();
    let link_btn_cb = link_btn.clone();
    link_btn.connect_clicked(move |_| {
        let fp = save_for_link.fingerprint.clone();
        *st_link.active_save_fingerprint.borrow_mut() = fp.clone();
        *st_link.active_save_name.borrow_mut() = Some(save_for_link.name.clone());
        let is_live = matches!(
            st_link.backend().mode(),
            fmeditor_core::backend::BackendMode::LiveReadWrite | fmeditor_core::backend::BackendMode::LiveReadOnly
        );
        if let Some(fp_path) = fmeditor_core::freeze::default_freeze_path(&fp) {
            match FreezeManager::load(&fp_path, &fp) {
                Ok(mut loaded) if !loaded.rules.is_empty() || !is_live => {
                    if is_live {
                        loaded.retain_live_uid_rules();
                    }
                    *st_link.freezes.borrow_mut() = loaded;
                }
                _ => {
                    if is_live && !st_link.freezes.borrow().rules.is_empty() {
                        // Preserve currently active safe live freeze rules instead of wiping them on save link.
                        let mut mgr = st_link.freezes.borrow_mut();
                        mgr.retain_live_uid_rules();
                        mgr.save_fingerprint = fp.clone();
                        drop(mgr);
                        let _ = st_link.persist_freezes_safe();
                    } else {
                        *st_link.freezes.borrow_mut() = FreezeManager {
                            save_fingerprint: fp.clone(),
                            rules: Vec::new(),
                        };
                    }
                }
            }
        }
        st_link.refresh_freeze_snapshot();
        link_btn_cb.set_label("Linked");
        link_btn_cb.add_css_class("retro-accent");
        status_link.set_text(&format!(
            "Linked freeze/backup profile to '{}' ({fp}).",
            save_for_link.name
        ));
        st_link.notify_kind(crate::ChangeKind::Status, &format!("[SAVE LINKED] {} ({fp})", save_for_link.name));
    });

    let backup_btn = gtk::Button::with_label("Backup");
    backup_btn.add_css_class("retro-accent");
    if !save.is_valid {
        backup_btn.set_sensitive(false);
        backup_btn.set_tooltip_text(Some(
            "Refusing to back up a truncated/corrupt .fm file so valid backups stay safe.",
        ));
    }
    let save_for_bak = save;
    let status_bak = status_ui;
    let st_bak = state;
    backup_btn.connect_clicked(move |_| {
        match fmeditor_linux::saves::backup_save(&save_for_bak) {
            Ok(dest) => {
                let msg = format!("Backup saved to {}", dest.display());
                status_bak.set_text(&msg);
                st_bak.status_label.set_text(&msg);
            }
            Err(err) => status_bak.set_text(&format!("Backup failed: {err}")),
        }
    });

    row.append(&link_btn);
    row.append(&backup_btn);
    row
}

fn conn_card(title: &str, value: &str, border_css: &str, val_css: &str) -> (gtk::Box, gtk::Label) {
    let card = gtk::Box::new(gtk::Orientation::Vertical, 3);
    card.add_css_class("conn-card");
    card.add_css_class(border_css);
    card.set_hexpand(true);
    let lbl = gtk::Label::new(Some(&title.to_uppercase()));
    lbl.add_css_class("retro-stat-label");
    lbl.set_xalign(0.0);
    let val = gtk::Label::new(Some(value));
    val.add_css_class(val_css);
    val.set_xalign(0.0);
    val.set_ellipsize(gtk::pango::EllipsizeMode::End);
    card.append(&lbl);
    card.append(&val);
    (card, val)
}

fn attach_live_fm26(state: &AppState, output: &gtk::Label, read_write: bool) {
    let allow_exp = state.allow_experimental_writes.get();
    let mode_txt = if read_write { "LIVE R/W" } else { "LIVE R/O" };
    output.set_text(&format!("Attaching to running FM game ({mode_txt}) and loading players, clubs, and staff…"));
    let st_ui = state.clone();
    let out_ui = output.clone();
    let log_bg = state.diag_log.clone();
    let (tx, rx) = async_channel::bounded(1);
    std::thread::spawn(move || {
        let result = (|| -> anyhow::Result<(u32, Arc<dyn GameBackend>, String, String)> {
            let candidates = fmeditor_linux::discovery::scan_processes();
            let cand = candidates
                .into_iter()
                .find(|c| c.module_base.is_some())
                .ok_or_else(|| anyhow::anyhow!("No running fm.exe with a mapped game module (fm.exe / game_plugin.dll) was found."))?;
            let pid = cand.pid;
            let base = cand.module_base.unwrap_or(0);
            let live = fmeditor_linux::fm26_live::LiveFmBackend::attach_with_options(
                cand,
                read_write,
                allow_exp,
                Some(log_bg),
            )?;
            let gv = live.game_version();
            let tier = live.verification_tier();
            let actual_mode = if live.mode() == BackendMode::LiveReadWrite { "LIVE R/W" } else { "LIVE R/O" };
            let pc = live.entity_count(EntityKind::Player);
            let cc = live.entity_count(EntityKind::Club);
            let sc = live.entity_count(EntityKind::Staff);
            let msg = format!(
                "Connected to {} [{}] PID {pid} ({} @ {base:#x}) in {actual_mode} mode!\nLoaded {pc} players • {cc} clubs • {sc} staff.",
                gv.short_label(),
                tier.label(),
                gv.module_name()
            );
            let status_msg = format!(
                "[{actual_mode}] Connected to {} [{}] PID {pid} — real data loaded across all tabs!",
                gv.short_label(),
                tier.label()
            );
            Ok((pid, Arc::new(live) as Arc<dyn GameBackend>, msg, status_msg))
        })();
        let _ = tx.send_blocking(result);
    });
    glib::spawn_future_local(async move {
        match rx.recv().await {
            Ok(Ok((pid, backend, msg, status_msg))) => {
                *st_ui.detected_pid.borrow_mut() = Some(pid);
                out_ui.set_text(&msg);
                st_ui.set_backend(backend, &status_msg);
            }
            Ok(Err(err)) => out_ui.set_text(&format!("Attach failed: {err}")),
            Err(err) => out_ui.set_text(&format!("Attach failed: worker stopped ({err})")),
        }
    });
}

fn set_conn_state(card: &gtk::Box, val: &gtk::Label, text: &str, border_css: &str, val_css: &str) {
    for c in ["conn-ok", "conn-warn", "conn-off"] {
        card.remove_css_class(c);
    }
    for c in ["conn-val-ok", "conn-val-warn", "conn-val-off"] {
        val.remove_css_class(c);
    }
    card.add_css_class(border_css);
    val.add_css_class(val_css);
    val.set_text(text);
}
