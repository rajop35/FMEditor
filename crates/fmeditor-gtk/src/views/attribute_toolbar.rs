use crate::AppState;
use adw::prelude::*;
use fmeditor_core::{
    freeze::FreezeRule,
    model::{attr_20_fields, Entity, EntityId, FieldPath, FieldValue},
};
use std::collections::BTreeMap;

pub fn append(container: &gtk::Box, entity: &Entity, state: &AppState) {
    let toolbar = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    toolbar.add_css_class("retro-panel");
    toolbar.add_css_class("attr-row");

    for (target, label, css) in [
        (10.0, "[ALL 10]", "retro-accent"),
        (15.0, "[ALL 15]", "retro-gold"),
        (20.0, "[ALL 20]", "retro-accent"),
    ] {
        let button = gtk::Button::with_label(label);
        button.add_css_class(css);
        let st = state.clone();
        let id = entity.id;
        button.connect_clicked(move |_| set_all_attributes(&st, id, target));
        toolbar.append(&button);
    }

    let custom = gtk::SpinButton::with_range(1.0, 20.0, 1.0);
    custom.set_value(15.0);
    custom.set_tooltip_text(Some("Custom value for all present 1–20 attributes"));
    let set_custom = gtk::Button::with_label("[SET ALL]");
    set_custom.add_css_class("retro-accent");
    let st = state.clone();
    let id = entity.id;
    let custom_value = custom.clone();
    set_custom.connect_clicked(move |_| set_all_attributes(&st, id, custom_value.value()));
    toolbar.append(&custom);
    toolbar.append(&set_custom);

    let freeze = gtk::Button::with_label("");
    freeze.set_tooltip_text(Some("Freeze or unfreeze all present attributes and CA/PA"));
    update_freeze_button(&freeze, entity, state);
    let st = state.clone();
    let id = entity.id;
    freeze.connect_clicked(move |_| toggle_entity_freeze(&st, id));
    toolbar.append(&freeze);

    container.append(&toolbar);
}

fn set_all_attributes(state: &AppState, entity_id: EntityId, target: f64) {
    let entity = match state.backend().get_entity(entity_id) {
        Ok(entity) => entity,
        Err(error) => {
            state.status_label.set_text(&format!("[ERR] Could not refresh entity before preset: {error}"));
            return;
        }
    };
    let attributes = attr_20_fields(&entity, false);
    if attributes.is_empty() {
        state.status_label.set_text("[INFO] This entity has no present 1–20 attribute fields to set.");
        return;
    }

    let mut before = BTreeMap::new();
    let mut after = BTreeMap::new();
    for (path, old) in &attributes {
        let Some(new) = old.with_numeric(target) else { continue };
        if old != &new {
            before.insert(path.clone(), old.clone());
            after.insert(path.clone(), new);
        }
    }

    let mut transaction = BTreeMap::new();
    if !before.is_empty() {
        transaction.insert(entity_id, (before, after));
    }

    let changed = match state.commit_batch(format!("Set all 1–20 attributes to {target:.0}"), &transaction) {
        Ok(count) => count,
        Err(error) => {
            state.status_label.set_text(&format!("[ERR] Attribute preset rejected: {error}"));
            return;
        }
    };

    let mut freeze_rules_updated = false;
    {
        let mut freezes = state.freezes.borrow_mut();
        for (path, old) in &attributes {
            let frozen_value = freezes.rules.iter().find(|rule| rule.entity_id == entity_id && &rule.field == path).map(|rule| rule.value.clone());
            if let Some(frozen_value) = frozen_value {
                if let Some(value) = old.with_numeric(target) {
                    if frozen_value == value {
                        continue;
                    }
                    freezes.add(FreezeRule { entity_id, field: path.clone(), value });
                    freeze_rules_updated = true;
                }
            }
        }
    }

    let persist_warning = if freeze_rules_updated {
        state.persist_freezes_safe()
    } else {
        None
    };

    let message = if changed == 0 {
        format!("[INFO] All present 1–20 attributes are already {target:.0}; no undo batch created.")
    } else {
        format!("[OK] Set {changed} present 1–20 attribute(s) to {target:.0} in one undo batch.")
    };
    let message = match persist_warning {
        Some(warning) => format!("{message} ({warning})"),
        None => message,
    };
    state.notify_entity_updated(entity_id, &message);
}

fn toggle_entity_freeze(state: &AppState, entity_id: EntityId) {
    let entity = match state.backend().get_entity(entity_id) {
        Ok(entity) => entity,
        Err(error) => {
            state.status_label.set_text(&format!("[ERR] Could not refresh entity before freeze: {error}"));
            return;
        }
    };
    let targets = freeze_fields(&entity);
    if targets.is_empty() {
        state.status_label.set_text("[INFO] This entity has no present attributes or CA/PA to freeze.");
        return;
    }

    let all_frozen = {
        let freezes = state.freezes.borrow();
        targets.iter().all(|(path, _)| freezes.is_frozen(entity_id, path))
    };
    if all_frozen {
        let mut freezes = state.freezes.borrow_mut();
        for (path, _) in &targets {
            freezes.remove(entity_id, path);
        }
    } else {
        let mut freezes = state.freezes.borrow_mut();
        for (path, value) in &targets {
            freezes.add(FreezeRule { entity_id, field: path.clone(), value: value.clone() });
        }
    }

    let warning = state.persist_freezes_safe();
    let action = if all_frozen { "UNFREEZE ALL" } else { "FREEZE ALL" };
    let message = format!("[{action}] {} field(s) on entity #{}", targets.len(), entity_id.0);
    state.notify_changed(&match warning {
        Some(warning) => format!("{message} ({warning})"),
        None => message,
    });
}

fn update_freeze_button(button: &gtk::Button, entity: &Entity, state: &AppState) {
    let targets = freeze_fields(entity);
    let all_frozen = !targets.is_empty()
        && targets.iter().all(|(path, _)| state.freezes.borrow().is_frozen(entity.id, path));
    if all_frozen {
        button.set_label("[❄ UNFREEZE ALL]");
        button.add_css_class("retro-freeze-on");
    } else {
        button.set_label("[❄ FREEZE ALL]");
        button.remove_css_class("retro-freeze-on");
    }
}

fn freeze_fields(entity: &Entity) -> Vec<(FieldPath, FieldValue)> {
    let mut fields = attr_20_fields(entity, false);
    for name in ["attributes.ca", "attributes.pa"] {
        let path = FieldPath::from(name);
        if let Some(value) = entity.fields.get(&path) {
            fields.push((path, value.clone()));
        }
    }
    fields
}
