use crate::{
    views::player_filters::PlayerFilterBar,
    widgets::{chip, debounce, pretty_field, section_label, show_diff_dialog},
    AppState,
};
use adw::prelude::*;
use fmeditor_core::{
    bulk::transaction_from_preview,
    model::{Entity, EntityId, EntityKind, FieldPath, FieldValue},
    search::fold_ascii,
    target_list::{TargetList, TargetListStore},
    template::{capture_template_from_entity, load_user_templates, save_user_template, EditTemplate},
};
use std::{cell::RefCell, collections::BTreeSet, rc::Rc};

#[derive(Clone)]
struct CardLockHandle {
    card: gtk::Box,
    apply_btn: gtk::Button,
    kind: EntityKind,
}

fn matches_comma_query(name: &str, raw_query: &str) -> bool {
    let terms: Vec<String> = raw_query
        .split(',')
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(fold_ascii)
        .collect();
    if terms.is_empty() {
        return true;
    }
    let folded_name = fold_ascii(name);
    terms.iter().any(|term| folded_name.contains(term))
}

fn persist_store(state: &AppState) -> Option<String> {
    if let Err(error) = state.save_target_lists() {
        return Some(format!("could not save target lists: {error}"));
    }
    state.notify_lists_changed("Target lists updated.");
    None
}

pub fn build(page: &gtk::Box, state: &AppState) {
    let store = Rc::clone(&state.target_lists);
    let active_list_name: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
    let render_templates_slot: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let card_handles: Rc<RefCell<Vec<CardLockHandle>>> = Rc::new(RefCell::new(Vec::new()));
    let syncing_combo: Rc<std::cell::Cell<bool>> = Rc::new(std::cell::Cell::new(false));
    let pinned_targets: Rc<RefCell<BTreeSet<EntityId>>> = Rc::new(RefCell::new(BTreeSet::new()));
    let pinned_kind: Rc<RefCell<Option<EntityKind>>> = Rc::new(RefCell::new(None));

    // =========================================================================
    // Saved Target Lists Panel (Create, Add/Remove Members, Activate, Delete)
    // =========================================================================
    let list_panel = gtk::Box::new(gtk::Orientation::Vertical, 6);
    list_panel.add_css_class("retro-panel");
    list_panel.append(&section_label("Saved Target Lists (Persistent Shortlists for Templates)"));

    let list_bar = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let list_combo = gtk::ComboBoxText::new();
    list_combo.set_hexpand(true);

    let new_name_entry = gtk::Entry::new();
    new_name_entry.set_placeholder_text(Some("New list name…"));
    new_name_entry.set_hexpand(true);

    let new_kind_combo = gtk::ComboBoxText::new();
    for (id, label) in [("club", "CLUBS"), ("player", "PLAYERS"), ("staff", "STAFF")] {
        new_kind_combo.append(Some(id), label);
    }
    new_kind_combo.set_active_id(Some("club"));

    let create_list_btn = gtk::Button::with_label("New List");
    create_list_btn.add_css_class("retro-accent");

    let add_members_btn = gtk::Button::with_label("Add Items");
    add_members_btn.add_css_class("retro-gold");

    let clear_list_btn = gtk::Button::with_label("Clear");
    let delete_list_btn = gtk::Button::with_label("Delete List");
    delete_list_btn.add_css_class("retro-danger");

    list_bar.append(&list_combo);
    list_bar.append(&add_members_btn);
    list_bar.append(&clear_list_btn);
    list_bar.append(&delete_list_btn);
    list_panel.append(&list_bar);

    let create_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    create_row.append(&new_name_entry);
    create_row.append(&new_kind_combo);
    create_row.append(&create_list_btn);
    list_panel.append(&create_row);

    let members_wrap = gtk::FlowBox::new();
    members_wrap.set_selection_mode(gtk::SelectionMode::None);
    members_wrap.set_row_spacing(4);
    members_wrap.set_column_spacing(6);
    let members_scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vscrollbar_policy(gtk::PolicyType::Automatic)
        .propagate_natural_height(true)
        .max_content_height(220)
        .child(&members_wrap)
        .build();
    let members_expander = gtk::Expander::new(Some("List Members"));
    members_expander.set_expanded(false);
    members_expander.set_child(Some(&members_scroll));
    list_panel.append(&members_expander);
    page.append(&list_panel);

    // =========================================================================
    // Quick Filter / Ad-Hoc Controls
    // =========================================================================
    let controls = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let filter_entry = gtk::Entry::new();
    filter_entry.set_hexpand(true);
    filter_entry.set_placeholder_text(Some(
        "Filter by name (comma-separated)…",
    ));
    let selected_badge = gtk::Label::new(Some("FILTER MODE"));
    selected_badge.add_css_class("chip");
    selected_badge.add_css_class("attr-mid");
    let use_filter_btn = gtk::Button::with_label("Filter Mode");
    let capture_btn = gtk::Button::with_label("Capture");
    let reload_btn = gtk::Button::with_label("Reload");
    controls.append(&filter_entry);
    controls.append(&selected_badge);
    controls.append(&use_filter_btn);
    controls.append(&capture_btn);
    controls.append(&reload_btn);
    page.append(&controls);

    // Live instant suggestion bar (Clubs / Players / Staff — fuzzy + phonetic!)
    let suggestions_bar = gtk::FlowBox::new();
    suggestions_bar.set_selection_mode(gtk::SelectionMode::None);
    suggestions_bar.set_row_spacing(4);
    suggestions_bar.set_column_spacing(6);
    page.append(&suggestions_bar);

    // Live fuzzy suggestions read directly from the single shared AppState EntityPool (zero cloning!)

    // Template Cards Scroll
    let scroll = gtk::ScrolledWindow::builder().vexpand(true).build();
    let list_box = gtk::Box::new(gtk::Orientation::Vertical, 10);
    scroll.set_child(Some(&list_box));
    page.append(&scroll);

    let status = gtk::Label::new(Some(
        "Create a Saved Target List above to reuse exact clubs/players/staff across sessions.",
    ));
    status.add_css_class("retro-mono");
    status.set_xalign(0.0);
    page.append(&status);

    let update_card_locks: Rc<dyn Fn()> = {
        let active_list_name = Rc::clone(&active_list_name);
        let store = Rc::clone(&store);
        let card_handles = Rc::clone(&card_handles);
        Rc::new(move || {
            let active_lock: Option<(Option<EntityKind>, bool)> = active_list_name
                .borrow()
                .as_deref()
                .and_then(|name| store.borrow().get(name).map(|l| (l.kind, l.entries.is_empty())));
            for h in card_handles.borrow().iter() {
                let (allowed, lock_label) = match active_lock {
                    None => (true, "Apply".to_owned()),
                    Some((_, true)) => (false, "[LIST IS EMPTY]".to_owned()),
                    Some((Some(k), false)) if k == h.kind => (true, "Apply".to_owned()),
                    Some((Some(k), false)) => (false, format!("[{:?} LIST ONLY]", k).to_uppercase()),
                    Some((None, false)) => (false, "[TYPE MISMATCH]".to_owned()),
                };
                h.apply_btn.set_label(&lock_label);
                h.apply_btn.set_sensitive(allowed);
                h.apply_btn.remove_css_class("retro-accent");
                if allowed {
                    h.apply_btn.add_css_class("retro-accent");
                    h.card.set_opacity(1.0);
                } else {
                    h.card.set_opacity(0.6);
                }
            }
        })
    };

    let update_badge: Rc<dyn Fn()> = {
        let active_list_name = Rc::clone(&active_list_name);
        let store = Rc::clone(&store);
        let selected_badge = selected_badge.clone();
        let add_members_btn = add_members_btn.clone();
        let clear_list_btn = clear_list_btn.clone();
        let delete_list_btn = delete_list_btn.clone();
        let update_card_locks = Rc::clone(&update_card_locks);
        Rc::new(move || {
            selected_badge.remove_css_class("chip-ok");
            selected_badge.remove_css_class("attr-mid");
            let active = active_list_name.borrow().clone();
            let has_list = active.is_some();
            add_members_btn.set_sensitive(has_list);
            clear_list_btn.set_sensitive(has_list);
            delete_list_btn.set_sensitive(has_list);
            if let Some(name) = active {
                if let Some(list) = store.borrow().get(&name) {
                    selected_badge.set_text(&format!(
                        "LIST: {} ({} {})",
                        list.name,
                        list.entries.len(),
                        list.kind.map(|kind| format!("{kind:?}")).unwrap_or_else(|| "ANY".into())
                    ));
                    selected_badge.add_css_class("chip-ok");
                    update_card_locks();
                    return;
                }
            }
            selected_badge.set_text("FILTER MODE");
            selected_badge.add_css_class("attr-mid");
            update_card_locks();
        })
    };

    let render_members: Rc<dyn Fn()>;
    let last_combo_sig: Rc<RefCell<Vec<(String, usize, Option<EntityKind>)>>> = Rc::new(RefCell::new(Vec::new()));
    let render_combo: Rc<dyn Fn()> = {
        let store = Rc::clone(&store);
        let list_combo = list_combo.clone();
        let active_list_name = Rc::clone(&active_list_name);
        let syncing_combo = Rc::clone(&syncing_combo);
        let last_sig = Rc::clone(&last_combo_sig);
        Rc::new(move || {
            let sig: Vec<(String, usize, Option<EntityKind>)> = store
                .borrow()
                .lists
                .iter()
                .map(|l| (l.name.clone(), l.entries.len(), l.kind))
                .collect();
            let active_id = active_list_name.borrow().clone();
            if *last_sig.borrow() == sig {
                syncing_combo.set(true);
                match active_id.as_deref() {
                    Some(name) => list_combo.set_active_id(Some(name)),
                    None => list_combo.set_active_id(Some("__none__")),
                };
                syncing_combo.set(false);
                return;
            }
            *last_sig.borrow_mut() = sig;
            syncing_combo.set(true);
            list_combo.remove_all();
            list_combo.append(Some("__none__"), "— No list selected (Filter mode) —");
            for l in &store.borrow().lists {
                list_combo.append(
                    Some(&l.name),
                    &format!(
                        "{} ({} • {})",
                        l.name,
                        l.entries.len(),
                        l.kind.map(|kind| format!("{kind:?}")).unwrap_or_else(|| "ANY".into())
                    ),
                );
            }
            match active_id.as_deref() {
                Some(name) => list_combo.set_active_id(Some(name)),
                None => list_combo.set_active_id(Some("__none__")),
            };
            syncing_combo.set(false);
        })
    };

    // Use a RefCell to break self-reference for member remove button callback
    let render_members_slot: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    render_members = {
        let members_wrap = members_wrap.clone();
        let members_expander = members_expander.clone();
        let store = Rc::clone(&store);
        let state = state.clone();
        let active_list_name = Rc::clone(&active_list_name);
        let status = status.clone();
        Rc::new(move || {
            while let Some(c) = members_wrap.first_child() {
                members_wrap.remove(&c);
            }
            let Some(active) = active_list_name.borrow().clone() else {
                members_expander.set_expanded(false);
                members_expander.set_label(Some("No saved list active — using comma filter box below"));
                let lbl = gtk::Label::new(Some("No saved list active — using comma filter box below."));
                lbl.add_css_class("retro-dim");
                members_wrap.insert(&lbl, -1);
                return;
            };
            let entries = store
                .borrow()
                .get(&active)
                .map(|l| l.entries.clone())
                .unwrap_or_default();
            if entries.is_empty() {
                members_expander.set_expanded(false);
                members_expander.set_label(Some(&format!("List '{active}': 0 items")));
                let lbl = gtk::Label::new(Some("Empty list — click Add Items to populate."));
                lbl.add_css_class("retro-dim");
                members_wrap.insert(&lbl, -1);
                return;
            }
            members_expander.set_label(Some(&format!(
                "List '{active}' Members ({} items) — click to expand / remove",
                entries.len()
            )));
            if entries.len() > 12 && !members_expander.is_expanded() {
                // Lazy-load: don't build hundreds of hidden GTK widgets while collapsed!
                return;
            }
            if !members_expander.is_expanded() {
                return;
            }
            const MAX_VISIBLE_PILLS: usize = 150;
            let total_entries = entries.len();
            for entry in entries.into_iter().take(MAX_VISIBLE_PILLS) {
                let pill = gtk::Box::new(gtk::Orientation::Horizontal, 4);
                pill.add_css_class("attr-row");
                let nm = gtk::Label::new(Some(&entry.name));
                nm.add_css_class("retro-mono");
                let rm = gtk::Button::with_label("×");
                rm.set_tooltip_text(Some("Remove from list"));
                let store_rm = Rc::clone(&store);
                let active_rm = active.clone();
                let entry_name = entry.name.clone();
                let st_rm = status.clone();
                let state_rm = state.clone();
                rm.connect_clicked(move |_| {
                    if let Some(list) = store_rm.borrow_mut().get_mut(&active_rm) {
                        list.remove_by_name(&entry_name);
                    }
                    if let Some(error) = persist_store(&state_rm) {
                        st_rm.set_text(&format!("{error}"));
                    } else {
                        st_rm.set_text(&format!("Removed '{entry_name}' from '{active_rm}'."));
                    }
                });
                pill.append(&nm);
                pill.append(&rm);
                members_wrap.insert(&pill, -1);
            }
            if total_entries > MAX_VISIBLE_PILLS {
                let more = gtk::Label::new(Some(&format!(
                    "… and {} more item(s) hidden for performance.",
                    total_entries - MAX_VISIBLE_PILLS
                )));
                more.add_css_class("retro-dim");
                members_wrap.insert(&more, -1);
            }
        })
    };
    *render_members_slot.borrow_mut() = Some(Rc::clone(&render_members));
    {
        let rm_exp = Rc::clone(&render_members);
        members_expander.connect_expanded_notify(move |exp| {
            if exp.is_expanded() {
                rm_exp();
            }
        });
    }

    render_combo();
    update_badge();
    render_members();

    let combo_refresh = Rc::clone(&render_combo);
    let badge_refresh = Rc::clone(&update_badge);
    let members_refresh = Rc::clone(&render_members);
    state.on_refresh_kinds(
        vec![crate::ChangeKind::TargetLists, crate::ChangeKind::BackendSwapped],
        move || {
            combo_refresh();
            badge_refresh();
            members_refresh();
    });

    // Combo selection handler (updates UI in-place without stalling disk/TOML re-parses!)
    let active_cb = Rc::clone(&active_list_name);
    let store_cb = Rc::clone(&store);
    let ub_cb = Rc::clone(&update_badge);
    let rm_cb = Rc::clone(&render_members);
    let me_cb = members_expander.clone();
    let syncing_cb = Rc::clone(&syncing_combo);
    list_combo.connect_changed(move |combo| {
        if syncing_cb.get() {
            return;
        }
        me_cb.set_expanded(false);
        match combo.active_id().as_deref() {
            Some("__none__") | None => *active_cb.borrow_mut() = None,
            Some(id) => {
                *active_cb.borrow_mut() = Some(id.to_owned());
                store_cb.borrow_mut().set_last_used(id.to_owned());
            }
        }
        ub_cb();
        rm_cb();
    });

    // Create new list
    let store_new = Rc::clone(&store);
    let active_new = Rc::clone(&active_list_name);
    let entry_new = new_name_entry;
    let kind_new = new_kind_combo;
    let status_new = status.clone();
    let state_new = state.clone();
    create_list_btn.connect_clicked(move |_| {
        let name = entry_new.text().trim().to_owned();
        if name.is_empty() {
            status_new.set_text("Enter a list name first.");
            return;
        }
        let kind = match kind_new.active_id().as_deref() {
            Some("player") => EntityKind::Player,
            Some("staff") => EntityKind::Staff,
            _ => EntityKind::Club,
        };
        let mut next = store_new.borrow().clone();
        if next.get(&name).is_some() {
            status_new.set_text(&format!("A list named '{name}' already exists."));
            return;
        }
        next.lists.push(TargetList::with_kind(name.clone(), kind));
        next.set_last_used(name.clone());
        *active_new.borrow_mut() = Some(name.clone());
        entry_new.set_text("");
        let msg = format!("Created list '{name}' — click Add Items to populate it.");
        match state_new.commit_target_lists(next, &msg) {
            Ok(()) => status_new.set_text(&msg),
            Err(err) => status_new.set_text(&format!("Could not save target list: {err}")),
        }
    });

    // Add items to active list via checkbox picker
    let st_add = state.clone();
    let store_add = Rc::clone(&store);
    let active_add = Rc::clone(&active_list_name);
    let rc_add = Rc::clone(&render_combo);
    let ub_add = Rc::clone(&update_badge);
    let rm_add = Rc::clone(&render_members);
    let status_add = status.clone();
    add_members_btn.connect_clicked(move |_| {
        let Some(name) = active_add.borrow().clone() else { return };
        let Some((kind, locked)) = store_add.borrow().get(&name).map(|l| (l.kind, !l.entries.is_empty())) else {
            return;
        };
        show_add_items_picker(
            &st_add,
            name,
            kind,
            locked,
            Rc::clone(&store_add),
            Rc::clone(&rc_add),
            Rc::clone(&ub_add),
            Rc::clone(&rm_add),
            status_add.clone(),
        );
    });

    // Clear items in active list
    let store_clr = Rc::clone(&store);
    let active_clr = Rc::clone(&active_list_name);
    let status_clr = status.clone();
    let state_clr = state.clone();
    clear_list_btn.connect_clicked(move |_| {
        let Some(name) = active_clr.borrow().clone() else { return };
        let mut next = store_clr.borrow().clone();
        if let Some(list) = next.get_mut(&name) {
            list.clear_entries();
        }
        let msg = format!("Cleared all items from '{name}'.");
        match state_clr.commit_target_lists(next, &msg) {
            Ok(()) => status_clr.set_text(&msg),
            Err(err) => status_clr.set_text(&format!("{err}")),
        }
    });

    // Delete active list completely
    let store_del = Rc::clone(&store);
    let active_del = Rc::clone(&active_list_name);
    let status_del = status.clone();
    let state_del = state.clone();
    delete_list_btn.connect_clicked(move |_| {
        let Some(name) = active_del.borrow_mut().take() else { return };
        let mut next = store_del.borrow().clone();
        next.delete(&name);
        let msg = format!("Removed saved list '{name}'.");
        match state_del.commit_target_lists(next, &msg) {
            Ok(()) => status_del.set_text(&msg),
            Err(err) => status_del.set_text(&format!("{err}")),
        }
    });

    // Switch back to Filter Mode button
    let active_fm = Rc::clone(&active_list_name);
    let rc_fm = Rc::clone(&render_combo);
    let ub_fm = Rc::clone(&update_badge);
    let rm_fm = Rc::clone(&render_members);
    let status_fm = status.clone();
    use_filter_btn.connect_clicked(move |_| {
        *active_fm.borrow_mut() = None;
        rc_fm();
        ub_fm();
        rm_fm();
        status_fm.set_text("Switched to comma-separated Filter Mode.");
    });

    // Wire live fuzzy suggestions under the filter entry
    {
        let sug_bar = suggestions_bar.clone();
        let f_entry = filter_entry.clone();
        let st_sug = store.clone();
        let act_sug = active_list_name.clone();
        let ub_sug = update_badge.clone();
        let rc_sug = render_combo.clone();
        let rm_sug = render_members.clone();
        let status_sug = status.clone();
        let f_for_cb = filter_entry.clone();
        let state_sug = state.clone();
        let f_read = f_entry.clone();
        let update_suggestions: Rc<dyn Fn()> = Rc::new(move || {
            while let Some(c) = sug_bar.first_child() {
                sug_bar.remove(&c);
            }
            let raw = f_read.text();
            let last_term = raw.rsplit(',').next().unwrap_or("").trim();
            if last_term.len() < 2 {
                return;
            }
            let clubs = state_sug.clubs();
            let club_map = state_sug.club_map();
            let players = state_sug.players();
            let player_map = state_sug.player_map();
            let staff = state_sug.staff();
            let staff_map = state_sug.staff_map();

            let mut matched: Vec<&Entity> = Vec::with_capacity(12);
            for eid in state_sug.club_index().search(last_term, 4) {
                if let Some(&i) = club_map.get(&eid) { matched.push(&clubs[i]); }
            }
            for eid in state_sug.player_index().search(last_term, 4) {
                if let Some(&i) = player_map.get(&eid) { matched.push(&players[i]); }
            }
            for eid in state_sug.staff_index().search(last_term, 4) {
                if let Some(&i) = staff_map.get(&eid) { matched.push(&staff[i]); }
            }
            for entity in matched {
                let tag = match entity.kind {
                    EntityKind::Club => "CLUB",
                    EntityKind::Player => "PLR",
                    EntityKind::Staff => "STF",
                };
                let btn = gtk::Button::with_label(&format!("[{tag}] {}", entity.name));
                match entity.kind {
                    EntityKind::Club => btn.add_css_class("retro-gold"),
                    EntityKind::Player => btn.add_css_class("retro-accent"),
                    EntityKind::Staff => {}
                }
                let picked_entity = entity.clone();
                let picked_kind = entity.kind;
                let picked_name = entity.name.clone();
                let f_cb = f_for_cb.clone();
                let st_cb = Rc::clone(&st_sug);
                let act_cb = Rc::clone(&act_sug);
                let ub_cb = Rc::clone(&ub_sug);
                let rc_cb = Rc::clone(&rc_sug);
                let rm_cb = Rc::clone(&rm_sug);
                let status_cb = status_sug.clone();
                let state_cb = state_sug.clone();
                btn.connect_clicked(move |_| {
                    let maybe_list = act_cb.borrow().clone();
                    if let Some(list_name) = maybe_list {
                        let compatible = st_cb.borrow().get(&list_name).is_some_and(|list| {
                            list.entries.is_empty() || list.kind == Some(picked_kind)
                        });
                        if compatible {
                            let added = st_cb
                                .borrow_mut()
                                .get_mut(&list_name)
                                .map(|list| list.try_add_entity(&picked_entity));
                            match added {
                                Some(Ok(true)) => {
                                    if let Some(error) = persist_store(&state_cb) {
                                        status_cb.set_text(&format!("{error}"));
                                        return;
                                    }
                                }
                                Some(Ok(false)) => {
                                    status_cb.set_text(&format!(
                                        "'{picked_name}' is already in '{list_name}'."
                                    ));
                                    return;
                                }
                                Some(Err(error)) => {
                                    status_cb.set_text(&format!("{error}"));
                                    return;
                                }
                                None => return,
                            }
                            rc_cb();
                            ub_cb();
                            rm_cb();
                            status_cb.set_text(&format!("'{picked_name}' added to list '{list_name}'."));
                            return;
                        }
                    }
                    // Otherwise replace the last comma token in the filter box.
                    let existing = f_cb.text();
                    let updated = match existing.rfind(',') {
                        Some(pos) => format!("{}, {picked_name}, ", &existing[..pos]),
                        None => format!("{picked_name}, "),
                    };
                    f_cb.set_text(&updated);
                    f_cb.set_position(-1);
                });
                sug_bar.insert(&btn, -1);
            }
        });
        let update_suggestions_cb = Rc::clone(&update_suggestions);
        let debounced_suggestions = debounce(std::time::Duration::from_millis(60), move || update_suggestions_cb());
        f_entry.connect_changed(move |_| debounced_suggestions());
    }

    // Template Cards Renderer
    let templates_store: Rc<RefCell<Vec<(String, Option<std::path::PathBuf>, EditTemplate)>>> =
        Rc::new(RefCell::new(Vec::new()));
    let render_templates: Rc<dyn Fn()> = {
        let templates_store = Rc::clone(&templates_store);
        let list_box = list_box.clone();
        let state = state.clone();
        let filter_entry = filter_entry.clone();
        let status = status.clone();
        let store = Rc::clone(&store);
        let active_list_name = Rc::clone(&active_list_name);
        let rt_slot_for_card = Rc::clone(&render_templates_slot);
        let _ = (&pinned_targets, &pinned_kind);
        Rc::new(move || {
            let mut items = Vec::new();
            for (tag, source) in [
                ("BUNDLED", include_str!("../../../../templates/player/goat.toml")),
                ("BUNDLED", include_str!("../../../../templates/player/maldini.toml")),
                ("BUNDLED", include_str!("../../../../templates/player/middleclass.toml")),
                ("BUNDLED", include_str!("../../../../templates/player/wonderkid_booster.toml")),
                ("BUNDLED", include_str!("../../../../templates/player/elite_striker.toml")),
                ("BUNDLED", include_str!("../../../../templates/player/match_ready_heal.toml")),
                ("BUNDLED", include_str!("../../../../templates/staff/cruyff.toml")),
                ("BUNDLED", include_str!("../../../../templates/staff/world_class_coach.toml")),
                ("BUNDLED", include_str!("../../../../templates/club/tycoon_takeover.toml")),
                ("BUNDLED", include_str!("../../../../templates/club/youth_academy_max.toml")),
            ] {
                if let Ok(tpl) = EditTemplate::from_toml(source) {
                    items.push((tag.to_owned(), None, tpl));
                }
            }
            for (path, tpl) in load_user_templates() {
                items.push(("USER".to_owned(), Some(path), tpl));
            }
            *templates_store.borrow_mut() = items;

            while let Some(child) = list_box.first_child() {
                list_box.remove(&child);
            }
            card_handles.borrow_mut().clear();
            for (tag, user_path, tpl) in templates_store.borrow().iter() {
                let handle = template_card(
                    tag,
                    user_path.clone(),
                    tpl.clone(),
                    state.clone(),
                    filter_entry.clone(),
                    Rc::clone(&store),
                    Rc::clone(&active_list_name),
                    Rc::clone(&rt_slot_for_card),
                    status.clone(),
                );
                list_box.append(&handle.card);
                card_handles.borrow_mut().push(handle);
            }
            update_card_locks();
        })
    };

    *render_templates_slot.borrow_mut() = Some(Rc::clone(&render_templates));
    render_templates();

    let render_reload = Rc::clone(&render_templates);
    reload_btn.connect_clicked(move |_| render_reload());

    let st_cap = state.clone();
    let status_cap = status;
    let render_cap = render_templates;
    capture_btn.connect_clicked(move |_| {
        let players = st_cap.players();
        let Some(first) = players.first() else { return };
        let fields: Vec<FieldPath> = [
            "attributes.ca",
            "attributes.pa",
            "attributes.technical.finishing",
            "attributes.mental.composure",
            "attributes.physical.pace",
            "condition.morale",
            "condition.fitness",
        ]
        .into_iter()
        .map(FieldPath::from)
        .collect();
        let tpl = capture_template_from_entity(first, &fields, format!("Captured {}", first.name));
        match save_user_template(&tpl) {
            Ok(path) => {
                status_cap.set_text(&format!("Template captured to {}", path.display()));
                render_cap();
            }
            Err(err) => status_cap.set_text(&format!("Could not save template: {err}")),
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn show_add_items_picker(
    state: &AppState,
    list_name: String,
    kind: Option<EntityKind>,
    kind_locked: bool,
    store: Rc<RefCell<TargetListStore>>,
    render_combo: Rc<dyn Fn()>,
    update_badge: Rc<dyn Fn()>,
    render_members: Rc<dyn Fn()>,
    status_out: gtk::Label,
) {
    let dialog = gtk::Window::builder()
        .title(format!("Add items to '{list_name}'"))
        .default_width(920)
        .default_height(580)
        .modal(true)
        .build();
    if let Some(parent) = state.window.borrow().as_ref() {
        dialog.set_transient_for(Some(parent));
    }

    let root = gtk::Box::new(gtk::Orientation::Vertical, 10);
    root.set_margin_top(12);
    root.set_margin_bottom(12);
    root.set_margin_start(14);
    root.set_margin_end(14);

    let search = gtk::SearchEntry::new();
    search.set_placeholder_text(Some("Search…"));
    root.append(&search);

    let kind_combo = gtk::ComboBoxText::new();
    for (id, label) in [("club", "CLUBS"), ("player", "PLAYERS"), ("staff", "STAFF")] {
        kind_combo.append(Some(id), label);
    }
    let initial_kind = kind.unwrap_or(EntityKind::Club);
    kind_combo.set_active_id(Some(match initial_kind {
        EntityKind::Club => "club",
        EntityKind::Player => "player",
        EntityKind::Staff => "staff",
    }));
    kind_combo.set_sensitive(!kind_locked);
    root.append(&kind_combo);

    let pfilter_bar = PlayerFilterBar::new(true);
    pfilter_bar.widget.set_visible(initial_kind == EntityKind::Player);
    root.append(&pfilter_bar.widget);

    // Reuse the shared read-only EntityPool + SearchIndex (zero 400 MB clone on popup open!)
    pfilter_bar.set_leagues(&state.leagues());
    let working: Rc<RefCell<BTreeSet<EntityId>>> = Rc::new(RefCell::new(BTreeSet::new()));
    let count_lbl = gtk::Label::new(Some("0 selected to add"));
    count_lbl.add_css_class("retro-mono");
    count_lbl.set_xalign(0.0);
    root.append(&count_lbl);

    let list = gtk::ListBox::new();
    list.add_css_class("retro-list");
    list.set_selection_mode(gtk::SelectionMode::None);
    let scroll = gtk::ScrolledWindow::builder().vexpand(true).child(&list).build();
    root.append(&scroll);

    let render_rows: Rc<dyn Fn()> = {
        let state = state.clone();
        let working = Rc::clone(&working);
        let list = list.clone();
        let search = search.clone();
        let count_lbl = count_lbl.clone();
        let kind_combo = kind_combo.clone();
        let pfilter_bar = pfilter_bar.clone();
        Rc::new(move || {
            let query = search.text().trim().to_owned();
            let selected_kind = match kind_combo.active_id().as_deref() {
                Some("player") => EntityKind::Player,
                Some("staff") => EntityKind::Staff,
                _ => EntityKind::Club,
            };
            while let Some(c) = list.first_child() {
                list.remove(&c);
            }
            let entities = state.entities_of(selected_kind);
            let picker_map = match selected_kind {
                EntityKind::Player => state.player_map(),
                EntityKind::Staff => state.staff_map(),
                EntityKind::Club => state.club_map(),
            };
            let picker_index = match selected_kind {
                EntityKind::Player => state.player_index(),
                EntityKind::Staff => state.staff_index(),
                EntityKind::Club => state.club_index(),
            };
            let pf_snap = pfilter_bar.snapshot();
            let mut order: Vec<EntityId> = working
                .borrow()
                .iter()
                .filter(|id| picker_map.contains_key(id))
                .copied()
                .collect();
            if query.is_empty() && selected_kind == EntityKind::Player && !pf_snap.is_default {
                let sorted = state.players_sorted_idx();
                for &idx in sorted.iter() {
                    let entity = &entities[idx];
                    if pf_snap.matches(entity) && !order.contains(&entity.id) {
                        order.push(entity.id);
                        if order.len() >= 250 {
                            break;
                        }
                    }
                }
            } else {
                let search_cap = if selected_kind == EntityKind::Player && !pf_snap.is_default {
                    4_000
                } else {
                    200
                };
                for eid in picker_index.search(&query, search_cap) {
                    let Some(&idx) = picker_map.get(&eid) else { continue };
                    let entity = &entities[idx];
                    if selected_kind == EntityKind::Player && !pf_snap.matches(entity) {
                        continue;
                    }
                    if !order.contains(&eid) {
                        order.push(eid);
                        if order.len() >= 250 {
                            break;
                        }
                    }
                }
            }
            for eid in order {
                let Some(&idx) = picker_map.get(&eid) else { continue };
                let entity = &entities[idx];
                let checked = working.borrow().contains(&entity.id);
                let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
                row.set_margin_top(3);
                row.set_margin_bottom(3);
                row.set_margin_start(6);
                row.set_margin_end(6);

                let extra = match selected_kind {
                    EntityKind::Club => entity
                        .field("finances.balance")
                        .map(|v| format!("BAL {}", v.format_short()))
                        .unwrap_or_default(),
                    EntityKind::Player | EntityKind::Staff => {
                        let ca = entity.field("attributes.ca").and_then(FieldValue::as_f64).unwrap_or(0.0);
                        let pa = entity.field("attributes.pa").and_then(FieldValue::as_f64).unwrap_or(0.0);
                        format!("CA {ca:.0} / PA {pa:.0}")
                    }
                };
                let chk = gtk::CheckButton::with_label(&format!("{}  ({extra})", entity.name));
                chk.set_active(checked);
                chk.set_hexpand(true);
                let eid = entity.id;
                let w_cb = Rc::clone(&working);
                let c_cb = count_lbl.clone();
                chk.connect_toggled(move |btn| {
                    if btn.is_active() {
                        w_cb.borrow_mut().insert(eid);
                    } else {
                        w_cb.borrow_mut().remove(&eid);
                    }
                    c_cb.set_text(&format!("{} selected to add", w_cb.borrow().len()));
                });
                row.append(&chk);
                list.append(&row);
            }
        })
    };

    render_rows();
    let rr_search = Rc::clone(&render_rows);
    let debounced_search = debounce(std::time::Duration::from_millis(60), move || rr_search());
    search.connect_search_changed(move |_| debounced_search());
    let working_kind = Rc::clone(&working);
    let rr_kind = Rc::clone(&render_rows);
    let pf_kind = pfilter_bar.clone();
    kind_combo.connect_changed(move |cb| {
        working_kind.borrow_mut().clear();
        pf_kind.widget.set_visible(cb.active_id().as_deref() == Some("player"));
        rr_kind();
    });
    let rr_pf = Rc::clone(&render_rows);
    pfilter_bar.connect_changed(move || rr_pf());

    let btns = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    btns.set_halign(gtk::Align::End);
    let cancel = gtk::Button::with_label("Cancel");
    let add_btn = gtk::Button::with_label("Add to List");
    add_btn.add_css_class("retro-accent");
    btns.append(&cancel);
    btns.append(&add_btn);
    root.append(&btns);

    let d_cancel = dialog.clone();
    cancel.connect_clicked(move |_| d_cancel.close());

    let _ = (render_combo, update_badge, render_members);
    let d_ok = dialog.clone();
    let state_add = state.clone();
    let kind_combo_add = kind_combo;
    add_btn.connect_clicked(move |_| {
        let chosen = working.borrow().clone();
        let selected_kind = match kind_combo_add.active_id().as_deref() {
            Some("player") => EntityKind::Player,
            Some("staff") => EntityKind::Staff,
            _ => EntityKind::Club,
        };
        let mut updated_store = store.borrow().clone();
        let Some(list) = updated_store.get_mut(&list_name) else {
            status_out.set_text("Selected target list no longer exists.");
            return;
        };
        let pool_entities = state_add.entities_of(selected_kind);
        let picked: Vec<&Entity> = pool_entities.iter().filter(|e| chosen.contains(&e.id)).collect();
        let added = match list.try_add_many(&picked) {
            Ok((added, _)) => added,
            Err(err) => {
                status_out.set_text(&format!("{err}"));
                return;
            }
        };
        if added == 0 {
            status_out.set_text(&format!("No new items were added to '{list_name}'."));
            d_ok.close();
            return;
        }
        let message = format!("Added {added} item(s) to '{list_name}'.");
        if let Err(error) = state_add.commit_target_lists(updated_store, &message) {
            status_out.set_text(&format!("Could not save target lists: {error}"));
            return;
        }
        status_out.set_text(&message);
        d_ok.close();
    });

    dialog.connect_close_request(|_| {
        fmeditor_linux::memory::trim_heap();
        gtk::glib::Propagation::Proceed
    });

    dialog.set_child(Some(&root));
    dialog.present();
}

#[allow(clippy::too_many_arguments)]
fn template_card(
    origin: &str,
    user_path: Option<std::path::PathBuf>,
    tpl: EditTemplate,
    state: AppState,
    filter_entry: gtk::Entry,
    store: Rc<RefCell<TargetListStore>>,
    active_list_name: Rc<RefCell<Option<String>>>,
    render_templates_slot: Rc<RefCell<Option<Rc<dyn Fn()>>>>,
    status: gtk::Label,
) -> CardLockHandle {
    let card = gtk::Box::new(gtk::Orientation::Vertical, 6);
    card.add_css_class("retro-panel");

    // Visual type lock when a Saved Target List is active.
    let active_lock: Option<(String, Option<EntityKind>, bool)> = active_list_name
        .borrow()
        .as_deref()
        .and_then(|name| store.borrow().get(name).map(|l| (l.name.clone(), l.kind, l.entries.is_empty())));
    let (allowed, lock_label) = match active_lock {
        None => (true, "Apply".to_owned()),
        Some((_, _, true)) => (false, "[LIST IS EMPTY]".to_owned()),
        Some((_, Some(k), false)) if k == tpl.kind => (true, "Apply".to_owned()),
        Some((_, Some(k), false)) => (false, format!("[{:?} LIST ONLY]", k).to_uppercase()),
        Some((_, None, false)) => (false, "[TYPE MISMATCH]".to_owned()),
    };

    let top = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let title = gtk::Label::new(Some(&tpl.name.to_uppercase()));
    title.add_css_class("retro-brand");
    title.set_xalign(0.0);
    title.set_hexpand(true);
    top.append(&title);
    top.append(&chip(
        &format!("{:?}", tpl.kind).to_uppercase(),
        match tpl.kind {
            EntityKind::Player => "chip-ok",
            EntityKind::Staff => "chip-loan",
            EntityKind::Club => "chip-gold",
        },
    ));
    top.append(&chip(
        origin,
        if origin == "USER" { "chip-unh" } else { "attr-mid" },
    ));

    if let Some(path_to_delete) = user_path {
        let del_btn = gtk::Button::with_label("Delete Template");
        del_btn.add_css_class("retro-danger");
        let st_del = status.clone();
        let tpl_del_name = tpl.name.clone();
        let rt_del = render_templates_slot;
        del_btn.connect_clicked(move |_| {
            match std::fs::remove_file(&path_to_delete) {
                Ok(()) => {
                    st_del.set_text(&format!("Removed user template '{tpl_del_name}'."));
                    if let Some(rt) = rt_del.borrow().as_ref() {
                        rt();
                    }
                }
                Err(err) => st_del.set_text(&format!("Could not delete template: {err}")),
            }
        });
        top.append(&del_btn);
    }

    let is_person = matches!(tpl.kind, EntityKind::Player | EntityKind::Staff);
    if is_person {
        top.append(&chip("Auto-Freeze", "chip-loan"));
    }

    let apply_btn = gtk::Button::with_label(&lock_label);
    if allowed {
        apply_btn.add_css_class("retro-accent");
    } else {
        apply_btn.set_sensitive(false);
        card.set_opacity(0.6);
    }
    top.append(&apply_btn);
    card.append(&top);

    let desc = gtk::Label::new(Some(&tpl.description));
    desc.add_css_class("retro-dim");
    desc.set_xalign(0.0);
    desc.set_wrap(true);
    card.append(&desc);

    let rules_text = tpl
        .rules
        .iter()
        .map(|r| {
            let pos = r
                .position_filter
                .as_ref()
                .map(|p| format!(" [if {} >= 10]", pretty_field(p)))
                .unwrap_or_default();
            format!(
                "• {}  [{:?}]  {}{pos}",
                pretty_field(&r.field.0),
                r.mode,
                match &r.value {
                    FieldValue::String(s) => s.clone(),
                    v => v.format_short(),
                }
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    let rules_lbl = gtk::Label::new(Some(&rules_text));
    rules_lbl.add_css_class("retro-mono");
    rules_lbl.set_xalign(0.0);
    rules_lbl.set_wrap(true);
    rules_lbl.set_margin_top(6);
    rules_lbl.set_margin_start(8);

    let expander = gtk::Expander::new(Some(&format!("{} Rule(s) — click to expand", tpl.rules.len())));
    expander.set_expanded(false);
    expander.set_child(Some(&rules_lbl));
    card.append(&expander);

    let tpl_kind = tpl.kind;
    let apply_btn_handle = apply_btn.clone();
    apply_btn.connect_clicked(move |_| {
        let active_name = active_list_name.borrow().clone();
        let (entities, source_desc): (Vec<Entity>, String) = if let Some(list_name) = active_name {
            let store_ref = store.borrow();
            if let Some(list) = store_ref.get(&list_name) {
                if !list.entries.is_empty() && list.kind != Some(tpl.kind) {
                    status.set_text(&format!(
                        "Active list '{list_name}' is {:?}, but '{}' targets {:?}. Select a matching list or switch to [FILTER MODE].",
                        list.kind, tpl.name, tpl.kind
                    ));
                    return;
                }
                (state.resolve_list_entities(list), format!("list '{list_name}'"))
            } else {
                (Vec::new(), format!("missing list '{list_name}'"))
            }
        } else {
            let q = filter_entry.text();
            let all_ref = state.entities_of(tpl.kind);
            let backend = state.backend();
            let matched = all_ref
                .iter()
                .filter(|e| matches_comma_query(&e.name, &q))
                .map(|e| backend.get_entity(e.id).unwrap_or_else(|_| e.clone()))
                .collect();
            (matched, "filter".into())
        };

        if entities.is_empty() {
            status.set_text(&format!("No entities matched {source_desc}."));
            return;
        }

        let preview = tpl.preview(&entities, &[]);
        let tx = transaction_from_preview(&preview);
        let st_ok = state.clone();
        let status_ok = status.clone();
        let tpl_name = tpl.name.clone();
        let target_count = entities.len();
        let auto_freeze = matches!(tpl.kind, EntityKind::Player | EntityKind::Staff);
        let freeze_ids: Vec<EntityId> = entities.iter().map(|e| e.id).collect();
        let parent = state.window.borrow().clone();
        let apply_in_flight = Rc::new(std::cell::Cell::new(false));
        show_diff_dialog(
            parent.as_ref(),
            &format!("Template: {} ({target_count} target(s) from {source_desc})", tpl.name),
            &preview,
            Rc::new(move || {
                if apply_in_flight.replace(true) {
                    return;
                }
                if tx.is_empty() {
                    status_ok.set_text(&format!("No changes needed for template '{tpl_name}'."));
                    apply_in_flight.set(false);
                    return;
                }
                let backend = st_ok.backend();
                let mut enriched = tx.clone();
                let mut changes = Vec::new();
                for (entity_id, (before, after)) in &mut enriched {
                    if let Ok(entity) = backend.get_entity(*entity_id) {
                        for (path, new_val) in fmeditor_core::model::recompute_ca_pa(&entity, after) {
                            if let Some(old_val) = entity.fields.get(&path) {
                                if old_val != &new_val {
                                    before.entry(path.clone()).or_insert_with(|| old_val.clone());
                                    after.insert(path, new_val);
                                }
                            }
                        }
                        if let Some(new_age) = after.get(&FieldPath::from_static("age")).and_then(FieldValue::as_f64) {
                            let yr_path = FieldPath::from_static("dob.year");
                            if !after.contains_key(&yr_path) {
                                if let Some(old_yr) = entity.fields.get(&yr_path) {
                                    let target_yr = (2026.0 - new_age.round()).clamp(1950.0, 2015.0);
                                    if let Some(new_yr) = old_yr.with_numeric(target_yr) {
                                        if &new_yr != old_yr {
                                            before.entry(yr_path.clone()).or_insert_with(|| old_yr.clone());
                                            after.insert(yr_path, new_yr);
                                        }
                                    }
                                }
                            }
                        } else if let Some(new_yr) = after.get(&FieldPath::from_static("dob.year")).and_then(FieldValue::as_f64) {
                            let age_path = FieldPath::from_static("age");
                            if !after.contains_key(&age_path) {
                                if let Some(old_age) = entity.fields.get(&age_path) {
                                    let target_age = (2026.0 - new_yr.round()).clamp(14.0, 60.0);
                                    if let Some(new_age) = old_age.with_numeric(target_age) {
                                        if &new_age != old_age {
                                            before.entry(age_path.clone()).or_insert_with(|| old_age.clone());
                                            after.insert(age_path, new_age);
                                        }
                                    }
                                }
                            }
                        }
                    }
                    for (field, old) in before.iter() {
                        if let Some(new) = after.get(field) {
                            if old != new {
                                changes.push(fmeditor_core::journal::FieldChange {
                                    entity_id: *entity_id,
                                    field: field.clone(),
                                    before: old.clone(),
                                    after: new.clone(),
                                });
                            }
                        }
                    }
                }
                if changes.is_empty() {
                    status_ok.set_text(&format!("No changes needed for template '{tpl_name}'."));
                    apply_in_flight.set(false);
                    return;
                }

                status_ok.set_text(&format!(
                    "[APPLYING…] Template '{tpl_name}' ({} field(s) across {target_count} target(s))…",
                    changes.len()
                ));

                // Run live memory writes & auto-freeze entity reads off the GTK UI thread so large
                // templates never trigger GNOME/KDE "Application Not Responding".
                let (res_tx, res_rx) = async_channel::bounded::<
                    Result<(usize, Vec<fmeditor_core::freeze::FreezeRule>), String>,
                >(1);
                let enriched_bg = enriched.clone();
                let freeze_ids_bg = freeze_ids.clone();
                let backend_bg = std::sync::Arc::clone(&backend);
                std::thread::Builder::new()
                    .name("fmeditor-tpl-apply".into())
                    .spawn(move || {
                        let outcome = match backend_bg.apply_batch(&enriched_bg) {
                            Ok(()) => {
                                let mut incoming = Vec::new();
                                if auto_freeze {
                                    for eid in &freeze_ids_bg {
                                        if let Ok(fresh) = backend_bg.get_entity(*eid) {
                                            for (path, val) in &fresh.fields {
                                                if path.0.starts_with("attributes.")
                                                    || path.0.starts_with("footedness.")
                                                {
                                                    incoming.push(
                                                        fmeditor_core::freeze::FreezeRule::for_entity(
                                                            &fresh,
                                                            path.clone(),
                                                            val.clone(),
                                                        ),
                                                    );
                                                }
                                            }
                                        }
                                    }
                                }
                                Ok((enriched_bg.len(), incoming))
                            }
                            Err(err) => Err(err.to_string()),
                        };
                        let _ = res_tx.send_blocking(outcome);
                    })
                    .ok();

                let st_done = st_ok.clone();
                let status_done = status_ok.clone();
                let tpl_done = tpl_name.clone();
                let flag_done = Rc::clone(&apply_in_flight);
                let change_count = changes.len();
                gtk::glib::spawn_future_local(async move {
                    match res_rx.recv().await {
                        Ok(Ok((_, incoming_freezes))) => {
                            let label = format!("Template: {tpl_done}");
                            st_done.journal.borrow_mut().push(
                                fmeditor_core::journal::JournalBatch::new(label.clone(), changes),
                            );
                            let mut frozen_count = 0usize;
                            let mut freeze_changed = st_done.sync_freezes(&enriched);
                            if auto_freeze && !incoming_freezes.is_empty() {
                                frozen_count = st_done.freezes.borrow_mut().upsert_batch(incoming_freezes);
                                freeze_changed = true;
                            }
                            let _ = st_done.persist_journal_safe();
                            if freeze_changed {
                                let _ = st_done.persist_freezes_safe();
                            }
                            for &id in enriched.keys() {
                                st_done.refresh_pool_entity(id);
                            }
                            fmeditor_linux::memory::trim_heap();
                            let msg = if auto_freeze {
                                format!(
                                    "[APPLIED + FROZEN] '{tpl_done}' updated {change_count} field(s) & froze {frozen_count} attribute(s) across {target_count} target(s)."
                                )
                            } else {
                                format!(
                                    "[APPLIED] Template '{tpl_done}' updated {change_count} field(s) across {target_count} target(s)."
                                )
                            };
                            st_done.diag_log.ok("Writes", &msg);
                            status_done.set_text(&msg);
                            st_done.notify_kind(
                                if auto_freeze {
                                    crate::ChangeKind::Freezes
                                } else {
                                    crate::ChangeKind::Entities
                                },
                                &msg,
                            );
                        }
                        Ok(Err(err)) => {
                            st_done.diag_log.error(
                                "Writes",
                                format!("'Template: {tpl_done}' rejected: {err}"),
                                "If pointers shifted after a save/load, wait 2s for auto-resync or click Re-sync Game Memory in Logs.",
                            );
                            status_done.set_text(&err);
                        }
                        Err(_) => {
                            status_done.set_text("Template apply worker exited unexpectedly.");
                        }
                    }
                    flag_done.set(false);
                });
            }),
        );
    });

    CardLockHandle {
        card,
        apply_btn: apply_btn_handle,
        kind: tpl_kind,
    }
}
