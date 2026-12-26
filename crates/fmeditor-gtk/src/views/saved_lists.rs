use crate::AppState;
use adw::prelude::*;
use fmeditor_core::{
    model::EntityId,
    target_list::{TargetList, TargetListStore},
};
use std::rc::Rc;

pub fn add_to_list_button(entity_id: EntityId, state: &AppState) -> gtk::Button {
    let button = gtk::Button::with_label("+ List");
    button.add_css_class("retro-accent");
    button.set_tooltip_text(Some("Add this entity to a saved target list"));

    let state = state.clone();
    button.connect_clicked(move |_| {
        let entity = match state.backend().get_entity(entity_id) {
            Ok(entity) => entity,
            Err(err) => {
                state.status_label.set_text(&format!("Could not load entity: {err}"));
                return;
            }
        };
        show_add_dialog(&state, entity, Rc::clone(&state.target_lists));
    });

    button
}

/// One-click Quick Add button that adds an entity straight to the last-used Saved Target List
/// (still enforcing strict same-type / empty-list-accepts-any rules).
pub fn quick_add_button(entity_id: EntityId, state: &AppState, compact: bool) -> gtk::Button {
    let label = if compact { "→" } else { "Quick Add" };
    let button = gtk::Button::with_label(label);
    button.add_css_class("retro-gold");
    button.set_tooltip_text(Some("Quick add to your last-used Saved Target List (same-type enforced)"));

    let state = state.clone();
    button.connect_clicked(move |_| {
        let entity = match state.backend().get_entity(entity_id) {
            Ok(entity) => entity,
            Err(err) => {
                state.status_label.set_text(&format!("Could not load entity: {err}"));
                return;
            }
        };
        let mut store = state.target_lists.borrow().clone();
        let Some(last_name) = store.last_used.clone() else {
            state.status_label.set_text("No last-used list yet — click + List once to pick or create one.");
            return;
        };
        let result = match store.get_mut(&last_name) {
            Some(list) => list.try_add_entity(&entity),
            None => {
                store.last_used = None;
                match state.commit_target_lists(store, &format!("Last-used list '{last_name}' no longer exists — click + List to pick one.")) {
                    Ok(()) => {}
                    Err(err) => state.status_label.set_text(&format!("Could not save target list: {err}")),
                }
                return;
            }
        };
        match result {
            Ok(true) => {
                let message = format!("Added '{}' to '{last_name}'.", entity.name);
                if let Err(err) = state.commit_target_lists(store, &message) {
                    state.status_label.set_text(&format!("Could not save list: {err}"));
                }
            }
            Ok(false) => {
                state.status_label.set_text(&format!("'{}' is already in '{last_name}'.", entity.name));
            }
            Err(err) => {
                state.status_label.set_text(&format!("{err}"));
            }
        }
    });

    button
}

/// Adds multiple entities (e.g. a filtered league/club squad) to the last-used Saved Target List
/// in O(N) time using the shared EntityPool (zero cloning, zero UI freeze).
pub fn quick_add_many(entity_ids: &[EntityId], state: &AppState) {
    if entity_ids.is_empty() {
        state.status_label.set_text("No players shown to add.");
        return;
    }
    let mut store = state.target_lists.borrow().clone();
    let Some(last_name) = store.last_used.clone() else {
        state.status_label.set_text("No last-used list yet — click + List once to pick or create one.");
        return;
    };
    let players = state.players();
    let player_map = state.player_map();
    let staff = state.staff();
    let staff_map = state.staff_map();
    let clubs = state.clubs();
    let club_map = state.club_map();

    let mut refs: Vec<&fmeditor_core::model::Entity> = Vec::with_capacity(entity_ids.len());
    for id in entity_ids {
        if let Some(&i) = player_map.get(id) {
            refs.push(&players[i]);
        } else if let Some(&i) = staff_map.get(id) {
            refs.push(&staff[i]);
        } else if let Some(&i) = club_map.get(id) {
            refs.push(&clubs[i]);
        }
    }

    let (added, skipped) = {
        let Some(list) = store.get_mut(&last_name) else {
            state.status_label.set_text(&format!("Last-used list '{last_name}' no longer exists."));
            return;
        };
        match list.try_add_many(&refs) {
            Ok(counts) => counts,
            Err(err) => {
                state.status_label.set_text(&format!("{err}"));
                return;
            }
        }
    };
    let message = format!(
        "Added {added} item(s) to '{last_name}' ({skipped} already present)."
    );
    if let Err(err) = state.commit_target_lists(store, &message) {
        state.status_label.set_text(&format!("Could not save list: {err}"));
    }
}

fn show_add_dialog(
    state: &AppState,
    entity: fmeditor_core::model::Entity,
    store: Rc<std::cell::RefCell<TargetListStore>>,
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
    let eligible: Vec<String> = store.borrow()
        .lists
        .iter()
        .filter(|list| list.entries.is_empty() || list.kind == Some(entity.kind))
        .map(|list| list.name.clone())
        .collect();
    for (index, name) in eligible.iter().enumerate() {
        let label = store.borrow()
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
    new_name.set_placeholder_text(Some("Or new list name…"));
    root.append(&new_name);

    let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    buttons.set_halign(gtk::Align::End);
    let cancel = gtk::Button::with_label("Cancel");
    let add = gtk::Button::with_label("Add");
    add.add_css_class("retro-gold");
    add.set_sensitive(!eligible.is_empty());
    let create = gtk::Button::with_label("Create & Add");
    create.add_css_class("retro-accent");
    buttons.append(&cancel);
    buttons.append(&add);
    buttons.append(&create);
    root.append(&buttons);

    let dialog_cancel = dialog.clone();
    cancel.connect_clicked(move |_| dialog_cancel.close());

    let state_add = state.clone();
    let entity_add = entity.clone();
    let store_add_ref = Rc::clone(&store);
    let names_add = eligible.clone();
    let combo_add = list_combo.clone();
    let dialog_add = dialog.clone();
    add.connect_clicked(move |_| {
        let Some(index) = combo_add.active_id().and_then(|id| id.parse::<usize>().ok()) else {
            state_add.status_label.set_text("Select a compatible saved list.");
            return;
        };
        let Some(name) = names_add.get(index) else {
            state_add.status_label.set_text("Selected target list is no longer available.");
            return;
        };
        let mut current = store_add_ref.borrow().clone();
        let result = match current.get_mut(name) {
            Some(list) => list.try_add_entity(&entity_add),
            None => {
                state_add.status_label.set_text("Selected target list was removed.");
                return;
            }
        };
        match result {
            Ok(false) => {
                current.set_last_used(name.clone());
                let message = format!("'{}' is already in '{name}'.", entity_add.name);
                match state_add.commit_target_lists(current, &message) {
                    Ok(()) => dialog_add.close(),
                    Err(err) => state_add.status_label.set_text(&format!("Could not save target list: {err}")),
                }
            }
            Err(err) => state_add.status_label.set_text(&format!("{err}")),
            Ok(true) => {
                current.set_last_used(name.clone());
                let message = format!("Added '{}' to '{name}'.", entity_add.name);
                match state_add.commit_target_lists(current, &message) {
                    Ok(()) => {
                        dialog_add.close();
                    }
                    Err(err) => state_add.status_label.set_text(&format!("Could not save target list: {err}")),
                }
            }
        }
    });

    let state_create = state.clone();
    let entity_create = entity;
    let store_create_ref = Rc::clone(&store);
    let name_entry = new_name.clone();
    let dialog_create = dialog.clone();
    create.connect_clicked(move |_| {
        let name = name_entry.text().trim().to_owned();
        if name.is_empty() {
            state_create.status_label.set_text("Enter a name for the new target list.");
            return;
        }
        let mut current = store_create_ref.borrow().clone();
        if current.get(&name).is_some() {
            state_create.status_label.set_text(&format!("A list named '{name}' already exists."));
            return;
        }
        let mut list = TargetList::new(name.clone());
        if let Err(err) = list.try_add_entity(&entity_create) {
            state_create.status_label.set_text(&format!("{err}"));
            return;
        }
        current.lists.push(list);
        current.set_last_used(name.clone());
        let message = format!("Added '{}' to new list '{name}'.", entity_create.name);
        match state_create.commit_target_lists(current, &message) {
            Ok(()) => {
                dialog_create.close();
            }
            Err(err) => state_create.status_label.set_text(&format!("Could not save target list: {err}")),
        }
    });

    dialog.set_child(Some(&root));
    dialog.present();
}
