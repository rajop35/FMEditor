use crate::{
    views::export_path,
    widgets::{chip, section_label},
    AppState,
};
use adw::prelude::*;
use fmeditor_core::{
    backend::BackendMode,
    diag_log::{DiagEntry, DiagLevel},
};
use gtk::glib;
use std::{cell::Cell, rc::Rc};

fn read_rss_mb() -> f64 {
    let rss_pages = std::fs::read_to_string("/proc/self/statm")
        .ok()
        .and_then(|s| s.split_whitespace().nth(1)?.parse::<u64>().ok())
        .unwrap_or(0);
    (rss_pages * 4096) as f64 / (1024.0 * 1024.0)
}

fn health_card(title: &str, initial: &str) -> (gtk::Box, gtk::Label) {
    let card = gtk::Box::new(gtk::Orientation::Vertical, 3);
    card.add_css_class("conn-card");
    card.add_css_class("conn-off");
    card.set_hexpand(true);
    let lbl = gtk::Label::new(Some(title));
    lbl.add_css_class("retro-stat-label");
    lbl.set_xalign(0.0);
    let val = gtk::Label::new(Some(initial));
    val.add_css_class("conn-val-off");
    val.set_xalign(0.0);
    val.set_ellipsize(gtk::pango::EllipsizeMode::End);
    card.append(&lbl);
    card.append(&val);
    (card, val)
}

fn set_health(card: &gtk::Box, val: &gtk::Label, text: &str, box_css: &str, val_css: &str) {
    for c in ["conn-ok", "conn-warn", "conn-off"] {
        card.remove_css_class(c);
    }
    for c in ["conn-val-ok", "conn-val-warn", "conn-val-off"] {
        val.remove_css_class(c);
    }
    card.add_css_class(box_css);
    val.add_css_class(val_css);
    val.set_text(text);
}

fn matches_filter(entry: &DiagEntry, filter_id: &str) -> bool {
    match filter_id {
        "problems" => matches!(entry.level, DiagLevel::Warn | DiagLevel::Error),
        "save_guard" => matches!(entry.area.as_str(), "Save Guard" | "Game Link" | "Session"),
        "writes" => matches!(entry.area.as_str(), "Writes" | "Freeze" | "Templates"),
        "perf" => matches!(entry.area.as_str(), "Memory" | "Lists" | "Drafts"),
        _ => true,
    }
}

pub fn build(page: &gtk::Box, state: &AppState) {
    // ── Live Health Summary Cards ────────────────────────────────────────────
    let cards_row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    let (guard_card, guard_val) = health_card("SAVE & POINTER GUARD", "Demo Mode");
    let (ram_card, ram_val) = health_card("MEMORY USAGE (VmRSS)", "Checking…");
    let (issue_card, issue_val) = health_card("WARNINGS & ISSUES", "0 Problems");
    cards_row.append(&guard_card);
    cards_row.append(&ram_card);
    cards_row.append(&issue_card);
    page.append(&cards_row);

    // ── Filter & Recovery Controls ───────────────────────────────────────────
    let toolbar = gtk::Box::new(gtk::Orientation::Vertical, 6);
    toolbar.add_css_class("retro-panel");
    let help = gtk::Label::new(Some(
        "Plain-English diagnostic feed explaining memory usage, Save Guard protections, blocked unsafe writes, and Freeze activity.",
    ));
    help.add_css_class("retro-dim");
    help.set_xalign(0.0);
    help.set_wrap(true);
    toolbar.append(&help);

    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    row.append(&section_label("Show:"));
    let filter_combo = gtk::ComboBoxText::new();
    for (id, label) in [
        ("all", "All Events"),
        ("problems", "Problems Only (Warn + Issue)"),
        ("save_guard", "Save Guard & Connection"),
        ("writes", "Writes & Freeze"),
        ("perf", "Memory & Lists"),
    ] {
        filter_combo.append(Some(id), label);
    }
    filter_combo.set_active_id(Some("all"));
    filter_combo.set_hexpand(true);

    let trim_btn = gtk::Button::with_label("Trim RAM Now");
    trim_btn.add_css_class("retro-accent");
    trim_btn.set_tooltip_text(Some("Ask Linux glibc to release freed temporary memory pages immediately"));

    let resync_btn = gtk::Button::with_label("Re-sync Game Memory");
    resync_btn.add_css_class("retro-gold");
    resync_btn.set_tooltip_text(Some("Safely refresh FM26 pointers after saving/loading in game"));

    let copy_btn = gtk::Button::with_label("Copy Log");
    let save_btn = gtk::Button::with_label("Export .txt");
    let clear_btn = gtk::Button::with_label("Clear");
    clear_btn.add_css_class("retro-danger");

    row.append(&filter_combo);
    row.append(&trim_btn);
    row.append(&resync_btn);
    row.append(&copy_btn);
    row.append(&save_btn);
    row.append(&clear_btn);
    toolbar.append(&row);
    page.append(&toolbar);

    let feedback = gtk::Label::new(Some("Log feed updates automatically when events occur."));
    feedback.add_css_class("retro-mono");
    feedback.set_xalign(0.0);
    page.append(&feedback);

    // ── Event List ───────────────────────────────────────────────────────────
    let scroll = gtk::ScrolledWindow::builder()
        .vexpand(true)
        .hexpand(true)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .build();
    let feed_box = gtk::Box::new(gtk::Orientation::Vertical, 6);
    scroll.set_child(Some(&feed_box));
    page.append(&scroll);

    let last_seq = Rc::new(Cell::new(0u64));
    let last_filter = Rc::new(std::cell::RefCell::new(String::from("all")));

    let refresh_view: Rc<dyn Fn(bool)> = {
        let state = state.clone();
        let guard_card = guard_card.clone();
        let guard_val = guard_val.clone();
        let ram_card = ram_card.clone();
        let ram_val = ram_val.clone();
        let issue_card = issue_card.clone();
        let issue_val = issue_val.clone();
        let filter_combo = filter_combo.clone();
        let feed_box = feed_box.clone();
        let last_seq = Rc::clone(&last_seq);
        let last_filter = Rc::clone(&last_filter);

        Rc::new(move |force: bool| {
            // Update health tiles regardless of log changes so RAM & Save Guard stay live.
            let be = state.backend();
            match be.mode() {
                BackendMode::Demo => set_health(
                    &guard_card,
                    &guard_val,
                    "Demo Mode (Offline)",
                    "conn-off",
                    "conn-val-off",
                ),
                BackendMode::LiveReadOnly => {
                    if be.needs_resync() {
                        set_health(
                            &guard_card,
                            &guard_val,
                            "Stale Pointers — Re-syncing",
                            "conn-warn",
                            "conn-val-warn",
                        );
                    } else {
                        set_health(
                            &guard_card,
                            &guard_val,
                            "Live R/O (Read-Only Safe)",
                            "conn-warn",
                            "conn-val-warn",
                        );
                    }
                }
                BackendMode::LiveReadWrite => {
                    if be.needs_resync() {
                        set_health(
                            &guard_card,
                            &guard_val,
                            "Paused — Refreshing Pointers",
                            "conn-warn",
                            "conn-val-warn",
                        );
                    } else if be.is_saving_paused() {
                        set_health(
                            &guard_card,
                            &guard_val,
                            "Paused While FM26 Saves .fm",
                            "conn-warn",
                            "conn-val-warn",
                        );
                    } else {
                        set_health(
                            &guard_card,
                            &guard_val,
                            "Active (UID + Save Guard ON)",
                            "conn-ok",
                            "conn-val-ok",
                        );
                    }
                }
            }

            let mb = read_rss_mb();
            if mb > 1050.0 {
                set_health(
                    &ram_card,
                    &ram_val,
                    &format!("{mb:.1} MB (High — Click Trim)"),
                    "conn-warn",
                    "conn-val-warn",
                );
            } else {
                set_health(
                    &ram_card,
                    &ram_val,
                    &format!("{mb:.1} MB (Healthy)"),
                    "conn-ok",
                    "conn-val-ok",
                );
            }

            let (total, warns, errors) = state.diag_log.counts();
            if errors > 0 {
                set_health(
                    &issue_card,
                    &issue_val,
                    &format!("{errors} Issue(s) • {warns} Warn(s)"),
                    "conn-off",
                    "conn-val-off",
                );
            } else if warns > 0 {
                set_health(
                    &issue_card,
                    &issue_val,
                    &format!("{warns} Warning(s) • {total} Total"),
                    "conn-warn",
                    "conn-val-warn",
                );
            } else {
                set_health(
                    &issue_card,
                    &issue_val,
                    &format!("0 Problems • {total} Event(s)"),
                    "conn-ok",
                    "conn-val-ok",
                );
            }

            let cur_seq = state.diag_log.seq();
            let cur_filter = filter_combo
                .active_id()
                .map(|s| s.to_string())
                .unwrap_or_else(|| "all".into());
            if !force && cur_seq == last_seq.get() && *last_filter.borrow() == cur_filter {
                return;
            }
            last_seq.set(cur_seq);
            *last_filter.borrow_mut() = cur_filter.clone();

            while let Some(child) = feed_box.first_child() {
                feed_box.remove(&child);
            }

            let (_, entries) = state.diag_log.snapshot();
            let shown: Vec<&DiagEntry> = entries
                .iter()
                .rev()
                .filter(|e| matches_filter(e, &cur_filter))
                .take(200)
                .collect();

            if shown.is_empty() {
                let empty = gtk::Label::new(Some("No log events match the selected filter."));
                empty.add_css_class("retro-dim");
                empty.set_margin_top(24);
                feed_box.append(&empty);
                return;
            }

            for entry in shown {
                let card = gtk::Box::new(gtk::Orientation::Vertical, 4);
                card.add_css_class("retro-panel");

                let top = gtk::Box::new(gtk::Orientation::Horizontal, 8);
                let lvl_css = match entry.level {
                    DiagLevel::Ok => "chip-ok",
                    DiagLevel::Info => "attr-mid",
                    DiagLevel::Warn => "chip-gold",
                    DiagLevel::Error => "chip-ban",
                };
                top.append(&chip(entry.level.label(), lvl_css));
                top.append(&chip(&entry.area.to_uppercase(), "chip-loan"));

                let time_lbl = gtk::Label::new(Some(&entry.timestamp));
                time_lbl.add_css_class("retro-dim");
                top.append(&time_lbl);

                let msg_lbl = gtk::Label::new(Some(&entry.summary));
                msg_lbl.add_css_class("retro-mono");
                msg_lbl.set_xalign(0.0);
                msg_lbl.set_wrap(true);
                msg_lbl.set_hexpand(true);
                top.append(&msg_lbl);
                card.append(&top);

                if let Some(tip) = &entry.advice {
                    let tip_lbl = gtk::Label::new(Some(&format!("What this means / fix: {tip}")));
                    tip_lbl.add_css_class("retro-dim");
                    tip_lbl.set_xalign(0.0);
                    tip_lbl.set_wrap(true);
                    tip_lbl.set_margin_start(10);
                    card.append(&tip_lbl);
                }

                feed_box.append(&card);
            }
        })
    };

    refresh_view(true);

    let rf_filter = Rc::clone(&refresh_view);
    filter_combo.connect_changed(move |_| rf_filter(true));

    let st_trim = state.clone();
    let fb_trim = feedback.clone();
    let rf_trim = Rc::clone(&refresh_view);
    trim_btn.connect_clicked(move |_| {
        let before = read_rss_mb();
        fmeditor_linux::memory::trim_heap();
        let after = read_rss_mb();
        let msg = format!("Trimmed memory arenas: {before:.1} MB -> {after:.1} MB.");
        st_trim.diag_log.ok("Memory", &msg);
        fb_trim.set_text(&msg);
        rf_trim(true);
    });

    let st_rs = state.clone();
    let fb_rs = feedback.clone();
    resync_btn.connect_clicked(move |_| {
        if st_rs.backend().mode() == BackendMode::Demo {
            fb_rs.set_text("Currently in Demo mode — attach to FM26 on the Dashboard first.");
            return;
        }
        st_rs.trigger_resync();
        fb_rs.set_text("Triggered live memory pointer re-sync…");
    });

    let st_cp = state.clone();
    let fb_cp = feedback.clone();
    copy_btn.connect_clicked(move |_| {
        let txt = st_cp.diag_log.format_plain();
        if let Some(display) = gtk::gdk::Display::default() {
            display.clipboard().set_text(&txt);
            fb_cp.set_text("Copied full diagnostic log to clipboard.");
        }
    });

    let st_ex = state.clone();
    let fb_ex = feedback.clone();
    save_btn.connect_clicked(move |_| {
        let path = export_path("fmeditor-diagnostic-log.txt");
        let txt = st_ex.diag_log.format_plain();
        match std::fs::write(&path, txt) {
            Ok(()) => fb_ex.set_text(&format!("Saved log to {}", path.display())),
            Err(err) => fb_ex.set_text(&format!("Could not export log: {err}")),
        }
    });

    let st_clr = state.clone();
    let fb_clr = feedback.clone();
    let rf_clr = Rc::clone(&refresh_view);
    clear_btn.connect_clicked(move |_| {
        st_clr.diag_log.clear();
        st_clr.diag_log.info("Session", "Cleared previous log history.");
        fb_clr.set_text("Cleared log history.");
        rf_clr(true);
    });

    let rf_timer = Rc::clone(&refresh_view);
    glib::timeout_add_local(std::time::Duration::from_millis(750), move || {
        rf_timer(false);
        glib::ControlFlow::Continue
    });
}
