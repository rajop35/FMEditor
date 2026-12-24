use crate::AppState;
use adw::prelude::*;
use fmeditor_core::{
    bulk::{preview_bulk_edit, transaction_from_preview, BulkDiffPreview, BulkOp},
    export,
    journal::{FieldChange, JournalBatch},
    model::{numeric_bounds, Entity, EntityId, EntityKind, FieldPath, FieldValue},
    template::EditTemplate,
};
use gtk::glib;
use std::{cell::RefCell, collections::HashMap, path::PathBuf, rc::Rc, sync::Arc};

pub fn build_stack(state: &AppState) -> gtk::Stack {
    let stack = gtk::Stack::new();
    stack.set_transition_type(gtk::StackTransitionType::Crossfade);
    for (name, title) in views() {
        let page = page(title);
        match name {
            "dashboard" => dashboard(&page, state),
            "players" => players(&page, state),
            "bulk" => bulk_edit(&page, state),
            "clubs" => entity_browser(&page, state, EntityKind::Club),
            "staff" => entity_browser(&page, state, EntityKind::Staff),
            "templates" => templates(&page),
            "journal" => journal(&page, state),
            "profile" => profile(&page),
            _ => {}
        }
        stack.add_titled(&page, Some(name), title);
    }
    stack
}

pub fn navigation_list(stack: &gtk::Stack) -> gtk::Widget {
    let sidebar = gtk::StackSidebar::new();
    sidebar.set_stack(stack);
    sidebar.upcast()
}

fn page(title: &str) -> gtk::Box {
    let page = gtk::Box::new(gtk::Orientation::Vertical, 12);
    page.set_margin_top(18);
    page.set_margin_bottom(18);
    page.set_margin_start(20);
    page.set_margin_end(20);
    let heading = gtk::Label::new(Some(title));
    heading.add_css_class("title-1");
    heading.set_xalign(0.0);
    page.append(&heading);
    page
}

fn views() -> [(&'static str, &'static str); 8] {
    [
        ("dashboard", "Dashboard"),
        ("players", "Players"),
        ("bulk", "Bulk Edit"),
        ("clubs", "Clubs"),
        ("staff", "Staff"),
        ("templates", "Templates"),
        ("journal", "Journal & Export"),
        ("profile", "Profile & Scanner"),
    ]
}

fn dashboard(page: &gtk::Box, state: &AppState) {
    let info = gtk::Label::new(Some("Demo data is active. FMEditor never guesses FM26 offsets; live writes remain locked until a verified, version-matched game_plugin.dll profile passes every runtime witness."));
    info.set_wrap(true);
    info.set_xalign(0.0);
    page.append(&info);
    let stats = state.backend.list_entities(EntityKind::Player).map(|p| p.len()).unwrap_or_default();
    page.append(&gtk::Label::new(Some(&format!("{stats} deterministic demo players • 12 clubs • 45 staff"))));
    for diagnostic in fmeditor_linux::env_check::diagnostics(None).into_iter().chain(state.backend.diagnostics()) {
        let label = gtk::Label::new(Some(&format!("{}: {}", diagnostic.severity.to_uppercase(), diagnostic.message)));
        label.set_xalign(0.0);
        label.set_wrap(true);
        page.append(&label);
    }
    let scan = gtk::Button::with_label("Scan for FM26 Wine/Proton processes");
    let result = gtk::Label::new(Some("No scan performed."));
    result.set_xalign(0.0);
    let result_clone = result.clone();
    scan.connect_clicked(move |_| {
        result_clone.set_text("Scanning /proc for FM26 Wine/Proton processes…");
        let output = result_clone.clone();
        let (sender, receiver) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let _ = sender.send_blocking(fmeditor_linux::discovery::scan_processes());
        });
        glib::spawn_future_local(async move {
            match receiver.recv().await {
                Ok(candidates) => {
                    let summary = candidates.iter().map(|candidate| {
                        let module = candidate.plugin_info.as_ref().map(|info| format!("game_plugin.dll {} • timestamp {} • SizeOfImage {:#x}", info.product_version.as_deref().unwrap_or("version unavailable"), info.time_date_stamp, info.size_of_image)).unwrap_or_else(|| "game_plugin.dll metadata unavailable".into());
                        format!("PID {} • {:?} • {}\n{}", candidate.pid, candidate.launcher, candidate.executable.display(), module)
                    }).collect::<Vec<_>>().join("\n\n");
                    let text = if summary.is_empty() {
                        "No FM26 process candidates found. A verified profile is still required for live access.".to_owned()
                    } else {
                        format!("A verified profile is still required for live access.\n\n{summary}")
                    };
                    output.set_text(&text);
                }
                Err(error) => output.set_text(&format!("Process scan worker stopped: {error}")),
            }
        });
    });
    page.append(&scan);
    page.append(&result);
}

fn players(page: &gtk::Box, state: &AppState) {
    let controls = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let search = gtk::SearchEntry::new();
    search.set_placeholder_text(Some("Search players"));
    let field = gtk::ComboBoxText::new();
    for (id, label) in [
        ("attributes.ca", "Current Ability"),
        ("attributes.pa", "Potential Ability"),
        ("attributes.technical.finishing", "Finishing"),
        ("attributes.mental.composure", "Composure"),
        ("attributes.physical.acceleration", "Acceleration"),
        ("condition.morale", "Morale"),
        ("condition.fitness", "Fitness"),
    ] { field.append(Some(id), label); }
    field.set_active_id(Some("attributes.technical.finishing"));
    controls.append(&search);
    controls.append(&field);
    page.append(&controls);

    let body = gtk::Paned::new(gtk::Orientation::Horizontal);
    body.set_vexpand(true);
    let list = gtk::ListBox::new();
    list.add_css_class("boxed-list");
    list.set_selection_mode(gtk::SelectionMode::Single);
    let scroll = gtk::ScrolledWindow::builder().min_content_width(300).vexpand(true).child(&list).build();
    body.set_start_child(Some(&scroll));

    let editor = gtk::Box::new(gtk::Orientation::Vertical, 10);
    editor.set_margin_start(18);
    let name = gtk::Label::new(Some("Select a player"));
    name.add_css_class("title-2");
    name.set_xalign(0.0);
    let attributes = [
        ("CA", "attributes.ca"), ("PA", "attributes.pa"), ("RCA", "attributes.rca"),
        ("Finishing", "attributes.technical.finishing"), ("First Touch", "attributes.technical.first_touch"),
        ("Composure", "attributes.mental.composure"), ("Decisions", "attributes.mental.decisions"),
        ("Vision", "attributes.mental.vision"), ("Acceleration", "attributes.physical.acceleration"),
        ("Pace", "attributes.physical.pace"), ("Stamina", "attributes.physical.stamina"),
        ("Reflexes", "attributes.goalkeeping.reflexes"),
    ];
    let grid = gtk::Grid::new();
    grid.set_row_spacing(6);
    grid.set_column_spacing(6);
    let mut attribute_labels = HashMap::new();
    for (index, (label, path)) in attributes.iter().enumerate() {
        let value_label = gtk::Label::new(Some(&format!("{label}: —")));
        value_label.add_css_class("card");
        value_label.set_margin_top(5);
        value_label.set_margin_bottom(5);
        value_label.set_margin_start(5);
        value_label.set_margin_end(5);
        grid.attach(&value_label, (index % 3) as i32, (index / 3) as i32, 1, 1);
        attribute_labels.insert((*path).to_owned(), value_label);
    }
    let value = gtk::SpinButton::with_range(0.0, 200.0, 1.0);
    let freeze = gtk::CheckButton::with_label("Freeze this field (demo drift rule)");
    let apply = gtk::Button::with_label("Apply field change");
    apply.set_sensitive(false);
    let status = gtk::Label::new(Some("Edits require an explicit field selection and pass expected-value verification."));
    status.set_wrap(true);
    status.set_xalign(0.0);
    editor.append(&name);
    editor.append(&grid);
    editor.append(&value);
    editor.append(&freeze);
    editor.append(&apply);
    editor.append(&status);
    body.set_end_child(Some(&editor));
    page.append(&body);

    let visible = Rc::new(RefCell::new(Vec::<Entity>::new()));
    let chosen = Rc::new(RefCell::new(None::<Entity>));
    let (sender, receiver) = async_channel::bounded(1);
    let backend = Arc::clone(&state.backend);
    std::thread::spawn(move || {
        let _ = sender.send_blocking(backend.list_entities(EntityKind::Player));
    });
    let list_for_load = list.clone();
    let visible_for_load = Rc::clone(&visible);
    let search_for_load = search.clone();
    let status_for_load = status.clone();
    glib::spawn_future_local(async move {
        match receiver.recv().await {
            Ok(Ok(players)) => {
                *visible_for_load.borrow_mut() = players;
                rebuild_player_rows(&list_for_load, &visible_for_load.borrow(), search_for_load.text().as_str());
            }
            Ok(Err(error)) => status_for_load.set_text(&format!("Could not load players: {error}")),
            Err(error) => status_for_load.set_text(&format!("Player worker stopped: {error}")),
        }
    });

    let visible_for_search = Rc::clone(&visible);
    let list_for_search = list.clone();
    search.connect_search_changed(move |entry| {
        rebuild_player_rows(&list_for_search, &visible_for_search.borrow(), entry.text().as_str());
    });

    let chosen_for_selection = Rc::clone(&chosen);
    let visible_for_selection = Rc::clone(&visible);
    let name_for_selection = name.clone();
    let value_for_selection = value.clone();
    let apply_for_selection = apply.clone();
    let search_for_selection = search.clone();
    let field_for_selection = field.clone();
    let attribute_labels_for_selection = attribute_labels.clone();
    list.connect_row_selected(move |_, row| {
        let Some(row) = row else { return };
        let index = row.index() as usize;
        if let Some(player) = visible_for_selection.borrow().iter().filter(|entity| entity.name.to_lowercase().contains(&search_for_selection.text().to_lowercase())).nth(index).cloned() {
            name_for_selection.set_text(&player.name);
            for (path, label) in &attribute_labels_for_selection {
                let value = player.field(path).and_then(FieldValue::as_f64).map(|v| format!("{v:.0}")).unwrap_or_else(|| "—".into());
                label.set_text(&format!("{}: {value}", path.rsplit('.').next().unwrap_or(path)));
                for class in ["error", "warning", "success"] { label.remove_css_class(class); }
                if let Some(value) = player.field(path).and_then(FieldValue::as_f64) {
                    label.add_css_class(if value <= 7.0 { "error" } else if value >= 15.0 { "success" } else { "warning" });
                }
            }
            if let Some(field_id) = field_for_selection.active_id() {
                let path = FieldPath::from(field_id.as_str());
                if let Some(number) = player.fields.get(&path).and_then(FieldValue::as_f64) { value_for_selection.set_value(number); }
            }
            *chosen_for_selection.borrow_mut() = Some(player);
            apply_for_selection.set_sensitive(true);
        }
    });

    let selected_backend = Arc::clone(&state.backend);
    let selected_field = field.clone();
    let selected_value = value.clone();
    let selected_player = Rc::clone(&chosen);
    let selected_status = status.clone();
    let selected_journal = Rc::clone(&state.journal);
    let selected_freezes = Rc::clone(&state.freezes);
    let selected_freeze_button = freeze.clone();
    apply.connect_clicked(move |_| {
        let Some(player) = selected_player.borrow().clone() else { return };
        let Some(field_id) = selected_field.active_id() else { return };
        let path = FieldPath::from(field_id.as_str());
        let Some(old) = player.fields.get(&path).cloned() else { selected_status.set_text("Selected player does not have this field."); return };
        let requested = selected_value.value();
        let bounded = numeric_bounds(&path).map_or(requested, |(min, max)| requested.clamp(min, max));
        let Some(new) = old.with_numeric(bounded) else { selected_status.set_text("Value is incompatible with the selected field."); return };
        let expected = [(path.clone(), old.clone())].into();
        let changes = [(path.clone(), new.clone())].into();
        match selected_backend.apply_changes(player.id, &expected, &changes) {
            Ok(()) => {
                selected_journal.borrow_mut().push(JournalBatch::new("Player field edit", vec![FieldChange { entity_id: player.id, field: path.clone(), before: old.clone(), after: new.clone() }]));
                let rule = fmeditor_core::freeze::FreezeRule { entity_id: player.id, field: path.clone(), value: new };
                if selected_freeze_button.is_active() { selected_freezes.borrow_mut().add(rule); }
                else { selected_freezes.borrow_mut().remove(player.id, &path); }
                let freeze_result = fmeditor_core::freeze::default_freeze_path("demo-save-v1")
                    .ok_or_else(|| anyhow::anyhow!("no user data directory"))
                    .and_then(|path| selected_freezes.borrow().save(&path));
                let journal_result = fmeditor_core::journal::default_journal_path()
                    .ok_or_else(|| anyhow::anyhow!("no user data directory"))
                    .and_then(|path| selected_journal.borrow().persist_jsonl(&path));
                match (freeze_result, journal_result) {
                    (Ok(()), Ok(())) => selected_status.set_text("Field updated, journaled, and freeze state saved."),
                    (Err(freeze_error), Ok(())) => selected_status.set_text(&format!("Field updated and journaled, but freeze state could not be saved: {freeze_error}")),
                    (Ok(()), Err(journal_error)) => selected_status.set_text(&format!("Field updated and freeze state saved, but journal persistence failed: {journal_error}")),
                    (Err(freeze_error), Err(journal_error)) => selected_status.set_text(&format!("Field updated; freeze save failed ({freeze_error}) and journal save failed ({journal_error}).")),
                }
            }
            Err(error) => selected_status.set_text(&format!("Edit rejected: {error}")),
        }
    });

    let chosen_for_field = Rc::clone(&chosen);
    let value_for_field = value.clone();
    field.connect_changed(move |combo| {
        if let (Some(player), Some(id)) = (chosen_for_field.borrow().as_ref(), combo.active_id()) {
            let path = FieldPath::from(id.as_str());
            if let Some(number) = player.fields.get(&path).and_then(FieldValue::as_f64) { value_for_field.set_value(number); }
        }
    });
}

fn rebuild_player_rows(list: &gtk::ListBox, players: &[Entity], query: &str) {
    while let Some(child) = list.first_child() { list.remove(&child); }
    for player in players.iter().filter(|p| p.name.to_lowercase().contains(&query.to_lowercase())) {
        let label = gtk::Label::new(Some(&player.name));
        label.set_xalign(0.0);
        label.set_margin_start(8);
        label.set_margin_top(6);
        label.set_margin_bottom(6);
        let row = gtk::ListBoxRow::new();
        row.set_child(Some(&label));
        list.append(&row);
    }
}

fn bulk_edit(page: &gtk::Box, state: &AppState) {
    let help = gtk::Label::new(Some("A preview is mandatory. Applying a preview verifies every old value and commits one all-or-nothing demo batch."));
    help.set_xalign(0.0);
    help.set_wrap(true);
    page.append(&help);
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let scope = gtk::ComboBoxText::new();
    for (id, name) in [("players", "Players"), ("staff", "Staff"), ("clubs", "Clubs")] { scope.append(Some(id), name); }
    scope.set_active_id(Some("players"));
    let filter = gtk::Entry::new();
    filter.set_placeholder_text(Some("Name filter (optional)"));
    let path = gtk::Entry::new();
    path.set_text("attributes.technical.finishing");
    path.set_placeholder_text(Some("Field path"));
    let operation = gtk::ComboBoxText::new();
    for op in ["Add", "Set", "Subtract", "Multiply", "Percent", "Floor", "Cap", "Clamp", "Extend contract", "Transfer to club", "Heal injury", "Clear ban", "Max morale/fitness"] { operation.append_text(op); }
    operation.set_active(Some(0));
    let amount = gtk::SpinButton::with_range(0.0, 200.0, 1.0);
    amount.set_value(2.0);
    let preview_button = gtk::Button::with_label("Preview diff");
    let apply_button = gtk::Button::with_label("Apply preview");
    apply_button.set_sensitive(false);
    row.append(&scope);
    row.append(&filter);
    row.append(&path);
    row.append(&operation);
    row.append(&amount);
    row.append(&preview_button);
    row.append(&apply_button);
    page.append(&row);
    let diff = gtk::Label::new(Some("No preview yet."));
    diff.set_xalign(0.0);
    diff.set_yalign(0.0);
    diff.set_selectable(true);
    diff.set_wrap(true);
    let diff_scroll = gtk::ScrolledWindow::builder().vexpand(true).child(&diff).build();
    page.append(&diff_scroll);
    let status = gtk::Label::new(Some(""));
    status.set_xalign(0.0);
    page.append(&status);
    let pending = Rc::new(RefCell::new(None::<BulkDiffPreview>));
    let preview_backend = Arc::clone(&state.backend);
    let preview_scope = scope.clone();
    let preview_filter = filter.clone();
    let preview_path = path.clone();
    let preview_op = operation.clone();
    let preview_amount = amount.clone();
    let preview_diff = diff.clone();
    let preview_apply = apply_button.clone();
    let pending_preview = Rc::clone(&pending);
    preview_button.connect_clicked(move |_| {
        let field = FieldPath::from(preview_path.text().as_str());
        let kind = match preview_scope.active_id().as_deref() {
            Some("staff") => EntityKind::Staff,
            Some("clubs") => EntityKind::Club,
            _ => EntityKind::Player,
        };
        let entities = match preview_backend.list_entities(kind) {
            Ok(entities) => entities.into_iter().filter(|entity| entity.name.to_lowercase().contains(&preview_filter.text().to_lowercase())).collect::<Vec<_>>(),
            Err(error) => { preview_diff.set_text(&format!("Could not load players: {error}")); return; }
        };
        let value = preview_amount.value();
        let op = match preview_op.active_text().as_deref() {
            Some("Set") => entities.first().and_then(|entity| entity.fields.get(&field)).and_then(|v| v.with_numeric(value)).map(BulkOp::Set),
            Some("Subtract") => Some(BulkOp::Sub(value)),
            Some("Multiply") => Some(BulkOp::Multiply(value)),
            Some("Percent") => Some(BulkOp::Percent(value)),
            Some("Floor") => Some(BulkOp::Floor(value)),
            Some("Cap") => Some(BulkOp::Cap(value)),
            Some("Clamp") => Some(BulkOp::Clamp { min: 1.0, max: value.max(1.0) }),
            Some("Extend contract") => Some(BulkOp::ExtendContractYears(value as u8)),
            Some("Transfer to club") => Some(BulkOp::TransferToClub(value as u32)),
            Some("Heal injury") => Some(BulkOp::HealInjury),
            Some("Clear ban") => Some(BulkOp::ClearBan),
            Some("Max morale/fitness") => Some(BulkOp::MaxMoraleAndFitness),
            _ => Some(BulkOp::Add(value)),
        };
        let Some(op) = op else { preview_diff.set_text("Selected field does not support a numeric Set value."); return };
        let preview = preview_bulk_edit(&entities, &field, &op);
        let text = preview.entries.iter().take(30).map(|entry| format!("{}: {:?} → {:?} ({:?})", entry.entity_name, entry.old, entry.new, entry.status)).collect::<Vec<_>>().join("\n");
        preview_diff.set_text(&format!("{} change(s), {} skipped.\n\n{}", preview.entries.iter().filter(|e| !matches!(e.status, fmeditor_core::bulk::DiffStatus::Skipped | fmeditor_core::bulk::DiffStatus::Unchanged)).count(), preview.entries.iter().filter(|e| e.status == fmeditor_core::bulk::DiffStatus::Skipped).count(), text));
        preview_apply.set_sensitive(!transaction_from_preview(&preview).is_empty());
        *pending_preview.borrow_mut() = Some(preview);
    });
    let apply_backend = Arc::clone(&state.backend);
    let apply_pending = Rc::clone(&pending);
    let apply_journal = Rc::clone(&state.journal);
    let apply_status = status.clone();
    let apply_button_for_click = apply_button.clone();
    apply_button.connect_clicked(move |_| {
        apply_button_for_click.set_sensitive(false);
        let Some(preview) = apply_pending.borrow_mut().take() else { apply_status.set_text("Create a fresh preview before applying."); return };
        let transaction = transaction_from_preview(&preview);
        let mut journal_changes = Vec::new();
        for (entity_id, (before, after)) in &transaction {
            for (field, old) in before {
                if let Some(new) = after.get(field) {
                    journal_changes.push(FieldChange { entity_id: *entity_id, field: field.clone(), before: old.clone(), after: new.clone() });
                }
            }
        }
        match apply_backend.apply_batch(&transaction) {
            Ok(()) => {
                apply_journal.borrow_mut().push(JournalBatch::new("Bulk edit", journal_changes));
                match fmeditor_core::journal::default_journal_path() {
                    Some(path) => match apply_journal.borrow().persist_jsonl(&path) {
                        Ok(()) => apply_status.set_text("Preview applied as a single verified batch and journaled."),
                        Err(error) => apply_status.set_text(&format!("Batch applied, but journal persistence failed: {error}")),
                    },
                    None => apply_status.set_text("Batch applied, but no user data directory is available for journaling."),
                }
            }
            Err(error) => apply_status.set_text(&format!("Batch rejected; no demo entities were changed: {error}")),
        }
    });
    let invalidate = {
        let pending = Rc::clone(&pending);
        let button = apply_button.clone();
        let status = status.clone();
        move || {
            *pending.borrow_mut() = None;
            button.set_sensitive(false);
            status.set_text("Inputs changed; create a new preview before applying.");
        }
    };
    let invalidate_scope = invalidate.clone();
    scope.connect_changed(move |_| invalidate_scope());
    let invalidate_filter = invalidate.clone();
    filter.connect_changed(move |_| invalidate_filter());
    let invalidate_path = invalidate.clone();
    path.connect_changed(move |_| invalidate_path());
    let invalidate_operation = invalidate.clone();
    operation.connect_changed(move |_| invalidate_operation());
    amount.connect_value_changed(move |_| invalidate());
}

fn entity_browser(page: &gtk::Box, state: &AppState, kind: EntityKind) {
    let entities = match state.backend.list_entities(kind) {
        Ok(entities) => entities,
        Err(error) => { page.append(&gtk::Label::new(Some(&format!("Could not load entities: {error}")))); return; }
    };
    let list = gtk::ListBox::new();
    list.add_css_class("boxed-list");
    for entity in &entities {
        let details = match kind {
            EntityKind::Club => format!("{} • reputation {}", entity.name, entity.field("reputation").and_then(FieldValue::as_f64).unwrap_or_default()),
            EntityKind::Staff => format!("{} • {}", entity.name, entity.field("role").and_then(|v| if let FieldValue::String(s) = v { Some(s.as_str()) } else { None }).unwrap_or("staff")),
            EntityKind::Player => entity.name.clone(),
        };
        let label = gtk::Label::new(Some(&details));
        label.set_xalign(0.0);
        label.set_margin_start(8);
        label.set_margin_top(6);
        label.set_margin_bottom(6);
        list.append(&label);
    }
    let split = gtk::Paned::new(gtk::Orientation::Horizontal);
    split.set_vexpand(true);
    split.set_start_child(Some(&gtk::ScrolledWindow::builder().min_content_width(300).vexpand(true).child(&list).build()));
    let detail = gtk::Box::new(gtk::Orientation::Vertical, 10);
    detail.set_margin_start(16);
    let name = gtk::Label::new(Some("Select an item"));
    name.add_css_class("title-2");
    name.set_xalign(0.0);
    let field = gtk::ComboBoxText::new();
    let selected = Rc::new(RefCell::new(None::<Entity>));
    let initial_fields = entities.first().map(|entity| entity.fields.iter().filter(|(_, value)| value.as_f64().is_some()).map(|(path, _)| path.0.clone()).collect::<Vec<_>>()).unwrap_or_default();
    for field_path in initial_fields { field.append(Some(&field_path), &field_path); }
    let amount = gtk::SpinButton::with_range(-1_000_000_000_000.0, 1_000_000_000_000.0, 1.0);
    let apply = gtk::Button::with_label("Apply verified change");
    let status = gtk::Label::new(Some("Changes are checked against the selected entity's current value."));
    status.set_wrap(true);
    status.set_xalign(0.0);
    detail.append(&name);
    detail.append(&field);
    detail.append(&amount);
    detail.append(&apply);
    detail.append(&status);
    split.set_end_child(Some(&detail));
    page.append(&split);
    let entities = Rc::new(entities);
    let selected_for_row = Rc::clone(&selected);
    let name_for_row = name.clone();
    let field_for_row = field.clone();
    let amount_for_row = amount.clone();
    let entities_for_row = Rc::clone(&entities);
    list.connect_row_selected(move |_, row| {
        let Some(row) = row else { return };
        let Some(entity) = entities_for_row.get(row.index() as usize).cloned() else { return };
        name_for_row.set_text(&entity.name);
        field_for_row.remove_all();
        for (path, _value) in entity.fields.iter().filter(|(_, value)| value.as_f64().is_some()) {
            field_for_row.append(Some(&path.0), &path.0);
        }
        if let Some((path, value)) = entity.fields.iter().find(|(_, value)| value.as_f64().is_some()) {
            field_for_row.set_active_id(Some(&path.0));
            if let Some(value) = value.as_f64() { amount_for_row.set_value(value); }
        }
        *selected_for_row.borrow_mut() = Some(entity);
    });
    let selected_entity = Rc::clone(&selected);
    let selected_field = field.clone();
    let selected_amount = amount.clone();
    let selected_backend = Arc::clone(&state.backend);
    let selected_journal = Rc::clone(&state.journal);
    let selected_status = status.clone();
    apply.connect_clicked(move |_| {
        let Some(entity) = selected_entity.borrow().clone() else { return };
        let Some(path) = selected_field.active_id() else { return };
        let path = FieldPath::from(path.as_str());
        let Some(before) = entity.fields.get(&path).cloned() else { return };
        let requested = selected_amount.value();
        let bounded = numeric_bounds(&path).map_or(requested, |(min, max)| requested.clamp(min, max));
        let Some(after) = before.with_numeric(bounded) else { selected_status.set_text("Value is incompatible with the selected field."); return };
        let transaction = [(entity.id, ([(path.clone(), before.clone())].into(), [(path.clone(), after.clone())].into()))].into();
        match selected_backend.apply_batch(&transaction) {
            Ok(()) => {
                selected_journal.borrow_mut().push(JournalBatch::new(format!("{:?} edit", entity.kind), vec![FieldChange { entity_id: entity.id, field: path, before, after }]));
                selected_status.set_text("Change applied and added to the journal.");
            }
            Err(error) => selected_status.set_text(&format!("Change rejected: {error}")),
        }
    });
    if kind == EntityKind::Staff { mass_staff_transfer(page, state); }
}

fn mass_staff_transfer(page: &gtk::Box, state: &AppState) {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let target = gtk::SpinButton::with_range(100.0, 111.0, 1.0);
    target.set_value(100.0);
    let transfer = gtk::Button::with_label("Mass transfer staff to club ID");
    let status = gtk::Label::new(Some("Staff roles are preserved during transfer."));
    status.set_xalign(0.0);
    row.append(&target);
    row.append(&transfer);
    page.append(&row);
    page.append(&status);
    let backend = Arc::clone(&state.backend);
    let journal = Rc::clone(&state.journal);
    let target = target.clone();
    transfer.connect_clicked(move |_| {
        let staff = match backend.list_entities(EntityKind::Staff) {
            Ok(staff) => staff,
            Err(error) => { status.set_text(&format!("Could not load staff: {error}")); return; }
        };
        let path = FieldPath::from("club_id");
        let club_id = target.value() as i32;
        let mut transaction = std::collections::BTreeMap::new();
        let mut journal_changes = Vec::new();
        for entity in staff {
            let Some(before) = entity.fields.get(&path).cloned() else { continue };
            let after = FieldValue::I32(club_id);
            transaction.insert(entity.id, ([(path.clone(), before.clone())].into(), [(path.clone(), after.clone())].into()));
            journal_changes.push(FieldChange { entity_id: entity.id, field: path.clone(), before, after });
        }
        match backend.apply_batch(&transaction) {
            Ok(()) => {
                journal.borrow_mut().push(JournalBatch::new("Mass staff transfer", journal_changes));
                status.set_text(&format!("Transferred {} staff; roles were preserved.", transaction.len()));
            }
            Err(error) => status.set_text(&format!("Transfer rejected; no staff were changed: {error}")),
        }
    });
}

fn templates(page: &gtk::Box) {
    let list = gtk::ListBox::new();
    list.add_css_class("boxed-list");
    for (name, source) in [
        ("Wonderkid Booster", include_str!("../../../../templates/player/wonderkid_booster.toml")),
        ("Elite Striker", include_str!("../../../../templates/player/elite_striker.toml")),
        ("Match Ready", include_str!("../../../../templates/player/match_ready_heal.toml")),
        ("World Class Coach", include_str!("../../../../templates/staff/world_class_coach.toml")),
        ("Tycoon Takeover", include_str!("../../../../templates/club/tycoon_takeover.toml")),
        ("Youth Academy Max", include_str!("../../../../templates/club/youth_academy_max.toml")),
    ] {
        let summary = match EditTemplate::from_toml(source) {
            Ok(template) => format!("{name} • {} rule(s)", template.rules.len()),
            Err(error) => format!("{name} • invalid template: {error}"),
        };
        list.append(&gtk::Label::new(Some(&summary)));
    }
    page.append(&gtk::ScrolledWindow::builder().vexpand(true).child(&list).build());
}

fn journal(page: &gtk::Box, state: &AppState) {
    let controls = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let undo = gtk::Button::with_label("Undo");
    let redo = gtk::Button::with_label("Redo");
    let checkpoint_name = gtk::Entry::new();
    checkpoint_name.set_placeholder_text(Some("Checkpoint name"));
    let checkpoint = gtk::Button::with_label("Create checkpoint");
    let export_csv = gtk::Button::with_label("Export players CSV");
    controls.append(&undo);
    controls.append(&redo);
    controls.append(&checkpoint_name);
    controls.append(&checkpoint);
    controls.append(&export_csv);
    page.append(&controls);
    let status = gtk::Label::new(Some("Undo/redo is active for edits made this session."));
    status.set_xalign(0.0);
    let history = gtk::Label::new(Some(""));
    history.set_xalign(0.0);
    page.append(&status);
    page.append(&history);

    let undo_backend = Arc::clone(&state.backend);
    let undo_journal = Rc::clone(&state.journal);
    let undo_status = status.clone();
    undo.connect_clicked(move |_| {
        let Some(batch) = undo_journal.borrow_mut().undo_batch() else { undo_status.set_text("Nothing to undo."); return };
        let transaction = journal_transaction(&batch, false);
        match undo_backend.apply_batch(&transaction) {
            Ok(()) => {
                let persist = fmeditor_core::journal::default_journal_path().and_then(|path| undo_journal.borrow().persist_jsonl(&path).ok());
                if persist.is_some() { undo_status.set_text(&format!("Undid {}.", batch.name)); }
                else { undo_status.set_text("Undo applied, but the updated journal could not be persisted."); }
            }
            Err(error) => { undo_journal.borrow_mut().redo_batch(); undo_status.set_text(&format!("Undo rejected: {error}")); }
        }
    });
    let redo_backend = Arc::clone(&state.backend);
    let redo_journal = Rc::clone(&state.journal);
    let redo_status = status.clone();
    redo.connect_clicked(move |_| {
        let Some(batch) = redo_journal.borrow_mut().redo_batch() else { redo_status.set_text("Nothing to redo."); return };
        let transaction = journal_transaction(&batch, true);
        match redo_backend.apply_batch(&transaction) {
            Ok(()) => {
                let persist = fmeditor_core::journal::default_journal_path().and_then(|path| redo_journal.borrow().persist_jsonl(&path).ok());
                if persist.is_some() { redo_status.set_text(&format!("Redid {}.", batch.name)); }
                else { redo_status.set_text("Redo applied, but the updated journal could not be persisted."); }
            }
            Err(error) => { redo_journal.borrow_mut().undo_batch(); redo_status.set_text(&format!("Redo rejected: {error}")); }
        }
    });
    let checkpoint_journal = Rc::clone(&state.journal);
    let checkpoint_entry = checkpoint_name.clone();
    let checkpoint_status = status.clone();
    checkpoint.connect_clicked(move |_| {
        let name = checkpoint_entry.text();
        if name.trim().is_empty() { checkpoint_status.set_text("Enter a name for the checkpoint."); }
        else {
            checkpoint_journal.borrow_mut().checkpoint(name.to_string());
            match fmeditor_core::journal::default_journal_path() {
                Some(path) => {
                    let checkpoints = path.with_file_name("checkpoints.json");
                    match checkpoint_journal.borrow().persist_checkpoints(&checkpoints) {
                        Ok(()) => checkpoint_status.set_text("Checkpoint saved."),
                        Err(error) => checkpoint_status.set_text(&format!("Checkpoint created in memory but could not be saved: {error}")),
                    }
                }
                None => checkpoint_status.set_text("No user data directory is available for checkpoint persistence."),
            }
        }
    });
    let export_backend = Arc::clone(&state.backend);
    let export_status = status.clone();
    export_csv.connect_clicked(move |_| {
        let path = export_path("fmeditor-players.csv");
        match export_backend.list_entities(EntityKind::Player).and_then(|entities| {
            export::export_csv(&path, &entities).map_err(|error| fmeditor_core::BackendError::Other(error.to_string()))
        }) {
            Ok(()) => export_status.set_text(&format!("CSV exported to {}", path.display())),
            Err(error) => export_status.set_text(&format!("Export failed: {error}")),
        }
    });
    let journal = Rc::clone(&state.journal);
    glib::timeout_add_seconds_local(1, move || {
        history.set_text(&journal.borrow().batches().iter().rev().take(20).map(|batch| format!("{} • {} change(s)", batch.name, batch.changes.len())).collect::<Vec<_>>().join("\n"));
        glib::ControlFlow::Continue
    });
}

pub fn journal_transaction(batch: &JournalBatch, forward: bool) -> std::collections::BTreeMap<EntityId, (std::collections::BTreeMap<FieldPath, FieldValue>, std::collections::BTreeMap<FieldPath, FieldValue>)> {
    let mut transaction: std::collections::BTreeMap<EntityId, (std::collections::BTreeMap<FieldPath, FieldValue>, std::collections::BTreeMap<FieldPath, FieldValue>)> = std::collections::BTreeMap::new();
    for change in &batch.changes {
        let (expected, new) = if forward { (&change.before, &change.after) } else { (&change.after, &change.before) };
        let pair = transaction.entry(change.entity_id).or_insert_with(|| (Default::default(), Default::default()));
        pair.0.insert(change.field.clone(), expected.clone());
        pair.1.insert(change.field.clone(), new.clone());
    }
    transaction
}

fn profile(page: &gtk::Box) {
    let warning = gtk::Label::new(Some("Live writes are blocked by default. Only a verified profile matching the PE timestamp, SizeOfImage, and product version, with all runtime witnesses passing, can open the write gate."));
    warning.set_wrap(true);
    warning.set_xalign(0.0);
    page.append(&warning);
    let bundled_profile = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../profiles/fm26-template.toml");
    match fmeditor_linux::profile::Profile::load(&bundled_profile) {
        Ok(profile) => page.append(&gtk::Label::new(Some(&format!("Bundled profile: {} • status: {} • module: {}", profile.name, profile.status, profile.module)))),
        Err(error) => page.append(&gtk::Label::new(Some(&format!("Bundled profile could not be loaded: {error}")))),
    }
    let pattern = gtk::Entry::new();
    pattern.set_placeholder_text(Some("AOB pattern, e.g. 48 8B ?? ??"));
    let scan = gtk::Button::with_label("Scan demo bytes");
    let result = gtk::Label::new(Some("Scanner operates on supplied bytes; no addresses are assumed."));
    result.set_xalign(0.0);
    let result_clone = result.clone();
    let pattern_entry = pattern.clone();
    scan.connect_clicked(move |_| {
        let parsed = fmeditor_linux::scanner::parse_pattern(pattern_entry.text().as_str());
        match parsed {
            Ok(pattern) => {
                let matches = fmeditor_linux::scanner::scan_pattern(&[0x48, 0x8b, 0x11, 0x90, 0x48, 0x8b, 0x22, 0x90], &pattern);
                result_clone.set_text(&format!("Demo byte-buffer matches at {matches:?}. This is not a game address scan."));
            }
            Err(error) => result_clone.set_text(&format!("Invalid AOB pattern: {error}")),
        }
    });
    page.append(&pattern);
    page.append(&scan);
    page.append(&result);
}

fn export_path(filename: &str) -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join(filename)
}

