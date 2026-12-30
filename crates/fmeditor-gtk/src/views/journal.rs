use crate::{
    views::export_path,
    widgets::{chip, pretty_field, section_label},
    AppState,
};
use adw::prelude::*;
use fmeditor_core::{export, model::EntityKind};
use std::rc::Rc;

pub fn build(page: &gtk::Box, state: &AppState) {
    // Action toolbar
    let controls = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let undo_btn = gtk::Button::with_label("Undo");
    let redo_btn = gtk::Button::with_label("Redo");
    let cp_entry = gtk::Entry::new();
    cp_entry.set_placeholder_text(Some("Checkpoint name…"));
    cp_entry.set_hexpand(true);
    let cp_btn = gtk::Button::with_label("Save Checkpoint");
    cp_btn.add_css_class("retro-gold");
    let freeze_mod_btn = gtk::Button::with_label("Freeze Modified");
    freeze_mod_btn.add_css_class("retro-accent");
    freeze_mod_btn.set_tooltip_text(Some("Lock every field modified in the current session journal"));
    let reapply_freeze_btn = gtk::Button::with_label("Re-Apply Freezes");
    reapply_freeze_btn.set_tooltip_text(Some("Push all saved Freeze rules back to the active game"));
    let clear_freezes_btn = gtk::Button::with_label("Clear All Freezes");
    clear_freezes_btn.add_css_class("retro-danger");
    clear_freezes_btn.set_tooltip_text(Some("Remove all active freeze rules from the current profile"));
    controls.append(&undo_btn);
    controls.append(&redo_btn);
    controls.append(&cp_entry);
    controls.append(&cp_btn);
    controls.append(&freeze_mod_btn);
    controls.append(&reapply_freeze_btn);
    controls.append(&clear_freezes_btn);
    page.append(&controls);

    // Export row
    let export_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let exp_players_csv = gtk::Button::with_label("Players CSV");
    let exp_clubs_csv = gtk::Button::with_label("Clubs CSV");
    let exp_players_json = gtk::Button::with_label("Players JSON");
    let exp_journal_btn = gtk::Button::with_label("Journal JSONL");
    exp_players_csv.add_css_class("retro-accent");
    export_row.append(&exp_players_csv);
    export_row.append(&exp_clubs_csv);
    export_row.append(&exp_players_json);
    export_row.append(&exp_journal_btn);
    page.append(&export_row);

    let status = gtk::Label::new(Some("Exports write to your HOME directory. Checkpoints let you roll back multiple batches."));
    status.add_css_class("retro-mono");
    status.set_xalign(0.0);
    status.set_wrap(true);
    page.append(&status);

    let notebook = gtk::Notebook::new();
    notebook.set_vexpand(true);

    // Tab 1: Edit History Batches
    let history_list = gtk::ListBox::new();
    history_list.add_css_class("retro-list");
    history_list.set_selection_mode(gtk::SelectionMode::None);
    notebook.append_page(
        &gtk::ScrolledWindow::builder().vexpand(true).child(&history_list).build(),
        Some(&gtk::Label::new(Some("EDIT HISTORY"))),
    );

    // Tab 2: Checkpoints
    let cp_list = gtk::ListBox::new();
    cp_list.add_css_class("retro-list");
    cp_list.set_selection_mode(gtk::SelectionMode::None);
    notebook.append_page(
        &gtk::ScrolledWindow::builder().vexpand(true).child(&cp_list).build(),
        Some(&gtk::Label::new(Some("CHECKPOINTS"))),
    );

    // Tab 3: Active Freeze Rules
    let freeze_list = gtk::ListBox::new();
    freeze_list.add_css_class("retro-list");
    freeze_list.set_selection_mode(gtk::SelectionMode::None);
    notebook.append_page(
        &gtk::ScrolledWindow::builder().vexpand(true).child(&freeze_list).build(),
        Some(&gtk::Label::new(Some("FREEZE RULES"))),
    );
    page.append(&notebook);

    let render: Rc<dyn Fn()> = {
        let state = state.clone();
        let history_list = history_list.clone();
        let cp_list = cp_list.clone();
        let freeze_list = freeze_list.clone();
        let status_lbl = status.clone();
        Rc::new(move || {
            const MAX_VISIBLE_HISTORY: usize = 100;
            const MAX_VISIBLE_FREEZES: usize = 150;

            // History (capped to newest 100 batches to prevent unbounded GTK widget growth)
            while let Some(c) = history_list.first_child() {
                history_list.remove(&c);
            }
            let batches = state.journal.borrow().batches().to_vec();
            if batches.is_empty() {
                let empty = gtk::Label::new(Some("No edit batches yet. Make a change in Players, Bulk Edit, Clubs, Staff, or Templates."));
                empty.add_css_class("retro-dim");
                empty.set_margin_top(16);
                history_list.append(&empty);
            } else {
                let total_batches = batches.len();
                if total_batches > MAX_VISIBLE_HISTORY {
                    let hdr = gtk::Label::new(Some(&format!(
                        "Showing newest {MAX_VISIBLE_HISTORY} of {total_batches} batch(es) (export JSONL for full history)."
                    )));
                    hdr.add_css_class("retro-dim");
                    hdr.set_xalign(0.0);
                    hdr.set_margin_start(6);
                    history_list.append(&hdr);
                }
                for batch in batches.iter().rev().take(MAX_VISIBLE_HISTORY) {
                    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
                    row.set_margin_top(4);
                    row.set_margin_bottom(4);
                    row.set_margin_start(6);
                    row.set_margin_end(6);
                    let lbl = gtk::Label::new(Some(&format!(
                        "{}  —  {} change(s)",
                        batch.name,
                        batch.changes.len()
                    )));
                    lbl.add_css_class("retro-mono");
                    lbl.set_xalign(0.0);
                    lbl.set_hexpand(true);
                    let ts = gtk::Label::new(Some(&batch.created_at.format("%H:%M:%S").to_string()));
                    ts.add_css_class("retro-dim");
                    row.append(&lbl);
                    row.append(&ts);
                    history_list.append(&row);
                }
            }

            // Checkpoints
            while let Some(c) = cp_list.first_child() {
                cp_list.remove(&c);
            }
            let cps: Vec<_> = state
                .journal
                .borrow()
                .checkpoints()
                .iter()
                .map(|(k, v)| (k.clone(), *v))
                .collect();
            if cps.is_empty() {
                let empty = gtk::Label::new(Some("No named checkpoints saved yet."));
                empty.add_css_class("retro-dim");
                empty.set_margin_top(16);
                cp_list.append(&empty);
            } else {
                for (name, idx) in cps {
                    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
                    row.set_margin_top(4);
                    row.set_margin_bottom(4);
                    row.set_margin_start(6);
                    row.set_margin_end(6);
                    let lbl = gtk::Label::new(Some(&format!("{name}  (at batch #{idx})")));
                    lbl.add_css_class("retro-mono");
                    lbl.set_hexpand(true);
                    lbl.set_xalign(0.0);
                    let rb_btn = gtk::Button::with_label("Rollback");
                    rb_btn.add_css_class("retro-danger");
                    let st_rb = state.clone();
                    let status_rb = status_lbl.clone();
                    let cp_name = name.clone();
                    rb_btn.connect_clicked(move |_| {
                        let Some(batches) = st_rb.journal.borrow_mut().rollback_to(&cp_name) else {
                            return;
                        };
                        let changed_ids: std::collections::BTreeSet<_> = batches
                            .iter()
                            .flat_map(|batch| batch.changes.iter().map(|change| change.entity_id))
                            .collect();
                        let mut undone = 0usize;
                        for b in &batches {
                            let tx = crate::views::journal_transaction(b, false);
                            if let Err(err) = st_rb.backend().apply_batch(&tx) {
                                status_rb.set_text(&format!("Rollback halted: {err}"));
                                return;
                            }
                            undone += b.changes.len();
                        }
                        let _ = st_rb.persist_journal_safe();
                        let msg = format!("[ROLLBACK] Returned to checkpoint '{cp_name}' ({undone} change(s) reverted).");
                        status_rb.set_text(&msg);
                        if changed_ids.len() == 1 {
                            if let Some(id) = changed_ids.iter().next() {
                                st_rb.notify_entity_updated(*id, &msg);
                            }
                        } else {
                            st_rb.notify_changed(&msg);
                        }
                    });
                    row.append(&lbl);
                    row.append(&rb_btn);
                    cp_list.append(&row);
                }
            }

            // Freezes (capped to 150 visible rows — never build 58k GTK widgets on the UI thread!)
            while let Some(c) = freeze_list.first_child() {
                freeze_list.remove(&c);
            }
            let total_rules = state.freezes.borrow().rules.len();
            if total_rules == 0 {
                let empty = gtk::Label::new(Some("No active freeze rules. Click Lock next to any attribute to freeze it."));
                empty.add_css_class("retro-dim");
                empty.set_margin_top(16);
                freeze_list.append(&empty);
            } else {
                let summary = gtk::Label::new(Some(&format!(
                    "Showing {} of {total_rules} active freeze rule(s) — capped for fast UI & low RAM.",
                    total_rules.min(MAX_VISIBLE_FREEZES)
                )));
                summary.add_css_class("retro-dim");
                summary.set_xalign(0.0);
                summary.set_margin_top(6);
                summary.set_margin_start(6);
                freeze_list.append(&summary);

                let visible: Vec<_> = state
                    .freezes
                    .borrow()
                    .rules
                    .iter()
                    .take(MAX_VISIBLE_FREEZES)
                    .cloned()
                    .collect();
                for rule in visible {
                    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
                    row.set_margin_top(4);
                    row.set_margin_bottom(4);
                    row.set_margin_start(6);
                    row.set_margin_end(6);
                    row.append(&chip("LOCKED", "chip-loan"));
                    let lbl = gtk::Label::new(Some(&format!(
                        "Entity #{}  •  {} = {}",
                        rule.entity_id.0,
                        pretty_field(&rule.field.0),
                        rule.value.format_short()
                    )));
                    lbl.add_css_class("retro-mono");
                    lbl.set_hexpand(true);
                    lbl.set_xalign(0.0);
                    let unfreeze = gtk::Button::with_label("Unfreeze");
                    let st_u = state.clone();
                    let rid = rule.entity_id;
                    let rfield = rule.field.clone();
                    unfreeze.connect_clicked(move |_| {
                        st_u.freezes.borrow_mut().remove(rid, &rfield);
                        let _ = st_u.persist_freezes_safe();
                        st_u.notify_kind(crate::ChangeKind::Freezes, &format!("[UNFREEZE] Removed rule on #{}", rid.0));
                    });
                    row.append(&lbl);
                    row.append(&unfreeze);
                    freeze_list.append(&row);
                }
            }
        })
    };

    // Lazy visibility rendering: never rebuild Journal widgets while viewing other tabs!
    let dirty = Rc::new(std::cell::Cell::new(true));
    let render_on_map = Rc::clone(&render);
    let dirty_on_map = Rc::clone(&dirty);
    page.connect_map(move |_| {
        if dirty_on_map.replace(false) {
            render_on_map();
        }
    });
    let render_ref = Rc::clone(&render);
    let dirty_ref = Rc::clone(&dirty);
    let page_vis = page.clone();
    state.on_refresh_kinds(
        vec![
            crate::ChangeKind::Journal,
            crate::ChangeKind::Freezes,
            crate::ChangeKind::Entities,
            crate::ChangeKind::BackendSwapped,
        ],
        move || {
            if page_vis.is_mapped() {
                dirty_ref.set(false);
                render_ref();
            } else {
                dirty_ref.set(true);
            }
        },
    );

    // Buttons wiring
    let st_u = state.clone();
    let s_u = status.clone();
    undo_btn.connect_clicked(move |_| match st_u.apply_history(false) {
        Ok(m) => s_u.set_text(&m),
        Err(e) => s_u.set_text(&format!("{e}")),
    });

    let st_r = state.clone();
    let s_r = status.clone();
    redo_btn.connect_clicked(move |_| match st_r.apply_history(true) {
        Ok(m) => s_r.set_text(&m),
        Err(e) => s_r.set_text(&format!("{e}")),
    });

    let st_fm = state.clone();
    let s_fm = status.clone();
    freeze_mod_btn.connect_clicked(move |_| {
        let backend = st_fm.backend();
        let batches = st_fm.journal.borrow().batches().to_vec();
        let mut incoming = Vec::new();
        for batch in batches {
            for ch in batch.changes {
                let rule = match backend.get_entity(ch.entity_id) {
                    Ok(ent) => fmeditor_core::freeze::FreezeRule::for_entity(&ent, ch.field, ch.after),
                    Err(_) => fmeditor_core::freeze::FreezeRule::new(ch.entity_id, ch.field, ch.after),
                };
                incoming.push(rule);
            }
        }
        if incoming.is_empty() {
            s_fm.set_text("No modified fields in journal yet.");
            return;
        }
        let count = st_fm.freezes.borrow_mut().upsert_batch(incoming);
        let _ = st_fm.persist_freezes_safe();
        let msg = format!("Locked {count} modified field(s) into per-save freeze profile.");
        s_fm.set_text(&msg);
        st_fm.notify_kind(crate::ChangeKind::Freezes, &msg);
    });

    let st_cf = state.clone();
    let s_cf = status.clone();
    clear_freezes_btn.connect_clicked(move |_| {
        let removed = st_cf.freezes.borrow().rules.len();
        if removed == 0 {
            s_cf.set_text("No active freeze rules to clear.");
            return;
        }
        st_cf.freezes.borrow_mut().clear();
        let _ = st_cf.persist_freezes_safe();
        let msg = format!("Cleared {removed} active freeze rule(s).");
        s_cf.set_text(&msg);
        st_cf.notify_kind(crate::ChangeKind::Freezes, &msg);
    });

    let st_rf = state.clone();
    let s_rf = status.clone();
    reapply_freeze_btn.connect_clicked(move |_| {
        let rules = st_rf.freezes.borrow().rules.clone();
        if rules.is_empty() {
            s_rf.set_text("No saved freeze rules to apply.");
            return;
        }
        let mut tx: std::collections::BTreeMap<fmeditor_core::model::EntityId, (std::collections::BTreeMap<fmeditor_core::model::FieldPath, fmeditor_core::model::FieldValue>, std::collections::BTreeMap<fmeditor_core::model::FieldPath, fmeditor_core::model::FieldValue>)> = std::collections::BTreeMap::new();
        for rule in rules {
            let entry = tx.entry(rule.entity_id).or_default();
            entry.1.insert(rule.field, rule.value);
        }
        match st_rf.backend().apply_batch(&tx) {
            Ok(()) => {
                let msg = format!("Re-applied freeze rules across {} entity(ies).", tx.len());
                s_rf.set_text(&msg);
                st_rf.notify_changed(&msg);
            }
            Err(err) => s_rf.set_text(&format!("Could not re-apply freezes: {err}")),
        }
    });

    let st_cp = state.clone();
    let s_cp = status.clone();
    let e_cp = cp_entry;
    cp_btn.connect_clicked(move |_| {
        let name = e_cp.text().trim().to_owned();
        if name.is_empty() {
            s_cp.set_text("Enter a checkpoint name first.");
            return;
        }
        st_cp.journal.borrow_mut().checkpoint(name.clone());
        let warn = st_cp.persist_journal_safe();
        e_cp.set_text("");
        let msg = match warn {
            Some(w) => format!("[CHECKPOINT] '{name}' created ({w})"),
            None => format!("[CHECKPOINT] '{name}' saved to disk."),
        };
        s_cp.set_text(&msg);
        st_cp.notify_kind(crate::ChangeKind::Journal, &msg);
    });

    // Exports
    wire_export_csv(&exp_players_csv, state, EntityKind::Player, "fmeditor-players.csv", &status);
    wire_export_csv(&exp_clubs_csv, state, EntityKind::Club, "fmeditor-clubs.csv", &status);

    let st_ej = state.clone();
    let s_ej = status.clone();
    exp_players_json.connect_clicked(move |_| {
        let path = export_path("fmeditor-players.json");
        let players = st_ej.players();
        match export::export_json(&path, &players) {
            Ok(()) => s_ej.set_text(&format!("[EXPORTED] JSON saved to {}", path.display())),
            Err(e) => s_ej.set_text(&format!("{e}")),
        }
    });

    let st_jl = state.clone();
    let s_jl = status;
    exp_journal_btn.connect_clicked(move |_| {
        let path = export_path("fmeditor-journal.jsonl");
        let res = std::fs::File::create(&path)
            .map_err(anyhow::Error::from)
            .and_then(|f| export::export_journal_jsonl(f, st_jl.journal.borrow().batches()));
        match res {
            Ok(()) => s_jl.set_text(&format!("[EXPORTED] Journal saved to {}", path.display())),
            Err(e) => s_jl.set_text(&format!("{e}")),
        }
    });

    let _ = section_label;
}

fn wire_export_csv(
    btn: &gtk::Button,
    state: &AppState,
    kind: EntityKind,
    filename: &'static str,
    status: &gtk::Label,
) {
    let st = state.clone();
    let s_lbl = status.clone();
    btn.connect_clicked(move |_| {
        let path = export_path(filename);
        let entities = st.entities_of(kind);
        match export::export_csv(&path, &entities) {
            Ok(()) => s_lbl.set_text(&format!("[EXPORTED] CSV saved to {}", path.display())),
            Err(e) => s_lbl.set_text(&format!("{e}")),
        }
    });
}
