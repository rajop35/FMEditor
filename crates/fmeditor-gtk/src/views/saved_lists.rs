use crate::AppState;
use adw::prelude::*;
use fmeditor_core::{
    model::EntityId,
    target_list::{default_target_lists_path, TargetList, TargetListStore},
};

pub fn add_to_list_button(entity_id: EntityId, state: &AppState) -> gtk::Button {
    let button = gtk::Button::with_label("[+ LIST]");
    button.add_css_class("retro-accent");
    button.set_tooltip_text(Some("Add this entity to a saved target list"));

    let state = state.clone();
    button.connect_clicked(move |_| {
        let entity = match state.backend().get_entity(entity_id) {
            Ok(entity) => entity,
            Err(err) => {
                state.status_label.set_text(&format!("[ERR] Could not load entity: {err}"));
                return;
            }
        };
        let Some(path) = default_target_lists_path() else {
            state.status_label.set_text("[ERR] Could not locate the target-list configuration directory.");
            return;
        };
        let store = match TargetListStore::load(&path) {
            Ok(store) => store,
            Err(err) => {
                state.status_label.set_text(&format!("[ERR] Could not load saved target lists: {err}"));
                return;
            }
        };
        show_add_dialog(&state, entity, path, store);
    });

    button
}

/// One-click Quick Add button that adds an entity straight to the last-used Saved Target List
/// (still enforcing strict same-type / empty-list-accepts-any rules).
pub fn quick_add_button(entity_id: EntityId, state: &AppState, compact: bool) -> gtk::Button {
    let label = if compact { "⚡" } else { "[⚡ QUICK ADD]" };
    let button = gtk::Button::with_label(label);
    button.add_css_class("retro-gold");
    let tip = default_target_lists_path()
        .and_then(|p| TargetListStore::load(&p).ok())
        .and_then(|s| s.last_used)
        .map(|name| format!("Quick add to last-used list '{name}' (same-type enforced)"))
        .unwrap_or_else(|| "Quick add to last-used list (use [+ LIST] once to pick one)".into());
    button.set_tooltip_text(Some(&tip));

    let state = state.clone();
    button.connect_clicked(move |_| {
        let entity = match state.backend().get_entity(entity_id) {
            Ok(entity) => entity,
            Err(err) => {
                state.status_label.set_text(&format!("[ERR] Could not load entity: {err}"));
                return;
            }
        };
        let Some(path) = default_target_lists_path() else {
            state.status_label.set_text("[ERR] Could not locate target-list configuration directory.");
            return;
        };
        let mut store = match TargetListStore::load(&path) {
            Ok(store) => store,
            Err(err) => {
                state.status_label.set_text(&format!("[ERR] Could not load saved target lists: {err}"));
                return;
            }
        };
        let Some(last_name) = store.last_used.clone() else {
            state.status_label.set_text("[INFO] No last-used list yet — click [+ LIST] once to pick or create one.");
            return;
        };
        let result = match store.get_mut(&last_name) {
            Some(list) => list.try_add_entity(&entity),
            None => {
                store.last_used = None;
                let _ = store.save(&path);
                state.status_label.set_text(&format!("[INFO] Last-used list '{last_name}' no longer exists — click [+ LIST] to pick one."));
                return;
            }
        };
        match result {
            Ok(true) => match store.save(&path) {
                Ok(()) => state.notify_changed(&format!("[⚡ QUICK ADD] Added '{}' to '{last_name}'.", entity.name)),
                Err(err) => state.status_label.set_text(&format!("[ERR] Could not save list: {err}")),
            },
            Ok(false) => {
                state.status_label.set_text(&format!("[INFO] '{}' is already in '{last_name}'.", entity.name));
            }
            Err(err) => {
                state.status_label.set_text(&format!("[ERR] {err}"));
            }
        }
    });

    button
}

/// Adds multiple entities (e.g. a filtered club squad) to the last-used Saved Target List at once.
pub fn quick_add_many(entity_ids: &[EntityId], state: &AppState) {
    if entity_ids.is_empty() {
        state.status_label.set_text("[INFO] No players shown to add.");
        return;
    }
    let Some(path) = default_target_lists_path() else {
        state.status_label.set_text("[ERR] Could not locate target-list configuration directory.");
        return;
    };
    let mut store = match TargetListStore::load(&path) {
        Ok(store) => store,
        Err(err) => {
            state.status_label.set_text(&format!("[ERR] Could not load saved target lists: {err}"));
            return;
        }
    };
    let Some(last_name) = store.last_used.clone() else {
        state.status_label.set_text("[INFO] No last-used list yet — click [+ LIST] once to pick or create one.");
        return;
    };
    let backend = state.backend();
    let mut added = 0usize;
    let mut skipped = 0usize;
    let mut last_err: Option<String> = None;
    {
        let Some(list) = store.get_mut(&last_name) else {
            state.status_label.set_text(&format!("[INFO] Last-used list '{last_name}' no longer exists."));
            return;
        };
        for id in entity_ids {
            let Ok(entity) = backend.get_entity(*id) else { continue };
            match list.try_add_entity(&entity) {
                Ok(true) => added += 1,
                Ok(false) => skipped += 1,
                Err(err) => {
                    last_err = Some(err);
                    break;
                }
            }
        }
    }
    if let Some(err) = last_err {
        state.status_label.set_text(&format!("[ERR] {err}"));
        return;
    }
    match store.save(&path) {
        Ok(()) => state.notify_changed(&format!(
            "[⚡ QUICK ADD] Added {added} item(s) to '{last_name}' ({skipped} already present)."
        )),
        Err(err) => state.status_label.set_text(&format!("[ERR] Could not save list: {err}")),
    }
}

fn show_add_dialog(
    state: &AppState,
    entity: fmeditor_core::model::Entity,
    path: std::path::PathBuf,
    store: TargetListStore,
) {
    let dialog = gtk::Window::builder()
        .title(format!("Add {} to a Saved Target List", entity.name))
        .default_width(460)
        .modal(true)
        .build();
    if let Some(parent) = state.window.borrow().as_ref() {
        dialog.set_transient_for(Some(parent));
    }

    let root = gtk::Box::new(gtk::Orientation::Vertical, 10);
    root.set_margin_top(14);
    root.set_margin_bottom(14);
    root.set_margin_start(14);
    root.set_margin_end(14);

    let info = gtk::Label::new(Some(&format!(
        "{} · {:?} — existing lists must match; empty lists accept any type.",
        entity.name, entity.kind
    )));
    info.set_xalign(0.0);
    info.set_wrap(true);
    root.append(&info);

    let list_combo = gtk::ComboBoxText::new();
    let eligible: Vec<String> = store
        .lists
        .iter()
        .filter(|list| list.entries.is_empty() || list.kind == Some(entity.kind))
        .map(|list| list.name.clone())
        .collect();
    for (index, name) in eligible.iter().enumerate() {
        let label = store
            .get(name)
            .map(|list| format!("{} ({} item(s))", list.name, list.entries.len()))
            .unwrap_or_else(|| name.clone());
        list_combo.append(Some(&index.to_string()), &label);
    }
    if !eligible.is_empty() {
        list_combo.set_active(Some(0));
    }
    list_combo.set_sensitive(!eligible.is_empty());
    root.append(&list_combo);

    let new_name = gtk::Entry::new();
    new_name.set_placeholder_text(Some("Or create a new list and add this entity"));
    root.append(&new_name);

    let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    buttons.set_halign(gtk::Align::End);
    let cancel = gtk::Button::with_label("[CANCEL]");
    let add = gtk::Button::with_label("[+ ADD]");
    add.add_css_class("retro-gold");
    add.set_sensitive(!eligible.is_empty());
    let create = gtk::Button::with_label("[CREATE & ADD]");
    create.add_css_class("retro-accent");
    buttons.append(&cancel);
    buttons.append(&add);
    buttons.append(&create);
    root.append(&buttons);

    let dialog_cancel = dialog.clone();
    cancel.connect_clicked(move |_| dialog_cancel.close());

    let state_add = state.clone();
    let entity_add = entity.clone();
    let path_add = path.clone();
    let names_add = eligible.clone();
    let combo_add = list_combo.clone();
    let dialog_add = dialog.clone();
    add.connect_clicked(move |_| {
        let Some(index) = combo_add.active_id().and_then(|id| id.parse::<usize>().ok()) else {
            state_add.status_label.set_text("[ERR] Select a compatible saved list.");
            return;
        };
        let Some(name) = names_add.get(index) else {
            state_add.status_label.set_text("[ERR] Selected target list is no longer available.");
            return;
        };
        let mut current = match TargetListStore::load(&path_add) {
            Ok(store) => store,
            Err(err) => {
                state_add.status_label.set_text(&format!("[ERR] Could not reload saved target lists: {err}"));
                return;
            }
        };
        let result = match current.get_mut(name) {
            Some(list) => list.try_add_entity(&entity_add),
            None => {
                state_add.status_label.set_text("[ERR] Selected target list was removed.");
                return;
            }
        };
        match result {
            Ok(false) => {
                current.set_last_used(name.clone());
                let _ = current.save(&path_add);
                state_add.status_label.set_text(&format!("[INFO] '{}' is already in '{name}'.", entity_add.name));
                dialog_add.close();
            }
            Err(err) => state_add.status_label.set_text(&format!("[ERR] {err}")),
            Ok(true) => {
                current.set_last_used(name.clone());
                match current.save(&path_add) {
                    Ok(()) => {
                        state_add.notify_changed(&format!("[SAVED] Added '{}' to '{name}'.", entity_add.name));
                        dialog_add.close();
                    }
                    Err(err) => state_add.status_label.set_text(&format!("[ERR] Could not save target list: {err}")),
                }
            }
        }
    });

    let state_create = state.clone();
    let entity_create = entity;
    let path_create = path;
    let name_entry = new_name.clone();
    let dialog_create = dialog.clone();
    create.connect_clicked(move |_| {
        let name = name_entry.text().trim().to_owned();
        if name.is_empty() {
            state_create.status_label.set_text("[ERR] Enter a name for the new target list.");
            return;
        }
        let mut current = match TargetListStore::load(&path_create) {
            Ok(store) => store,
            Err(err) => {
                state_create.status_label.set_text(&format!("[ERR] Could not reload saved target lists: {err}"));
                return;
            }
        };
        if current.get(&name).is_some() {
            state_create.status_label.set_text(&format!("[ERR] A list named '{name}' already exists."));
            return;
        }
        let mut list = TargetList::new(name.clone());
        if let Err(err) = list.try_add_entity(&entity_create) {
            state_create.status_label.set_text(&format!("[ERR] {err}"));
            return;
        }
        current.lists.push(list);
        current.set_last_used(name.clone());
        match current.save(&path_create) {
            Ok(()) => {
                state_create.notify_changed(&format!("[SAVED] Added '{}' to new list '{name}'.", entity_create.name));
                dialog_create.close();
            }
            Err(err) => state_create.status_label.set_text(&format!("[ERR] Could not save target list: {err}")),
        }
    });

    dialog.set_child(Some(&root));
    dialog.present();
}
