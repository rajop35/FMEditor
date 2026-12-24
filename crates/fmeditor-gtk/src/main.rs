mod views;

use adw::prelude::*;
use fmeditor_core::{
    freeze::FreezeManager,
    journal::EditJournal,
    mock::MockFm26Backend,
    GameBackend,
};
use gtk::glib;
use std::{cell::RefCell, rc::Rc, sync::Arc};

pub struct AppState {
    backend: Arc<dyn GameBackend>,
    journal: Rc<RefCell<EditJournal>>,
    freezes: Rc<RefCell<FreezeManager>>,
}

fn main() -> glib::ExitCode {
    tracing_subscriber::fmt().with_env_filter("info").init();
    let app = adw::Application::builder().application_id("io.github.fmeditor.FMEditor").build();
    app.connect_activate(build_ui);
    let args: Vec<_> = std::env::args().take(1).collect();
    app.run_with_args(&args)
}

fn build_ui(app: &adw::Application) {
    adw::StyleManager::default().set_color_scheme(adw::ColorScheme::Default);
    let state = AppState {
        backend: Arc::new(MockFm26Backend::new()),
        journal: Rc::new(RefCell::new(EditJournal::default())),
        freezes: Rc::new(RefCell::new(FreezeManager::default())),
    };
    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("FMEditor")
        .default_width(1180)
        .default_height(760)
        .build();
    let undo = gtk::gio::SimpleAction::new("undo", None);
    let undo_state = AppState {
        backend: Arc::clone(&state.backend),
        journal: Rc::clone(&state.journal),
        freezes: Rc::clone(&state.freezes),
    };
    undo.connect_activate(move |_, _| apply_history_batch(&undo_state, false));
    app.add_action(&undo);
    app.set_accels_for_action("app.undo", &["<Control>z"]);
    let redo = gtk::gio::SimpleAction::new("redo", None);
    let redo_state = AppState {
        backend: Arc::clone(&state.backend),
        journal: Rc::clone(&state.journal),
        freezes: Rc::clone(&state.freezes),
    };
    redo.connect_activate(move |_, _| apply_history_batch(&redo_state, true));
    app.add_action(&redo);
    app.set_accels_for_action("app.redo", &["<Control><Shift>z"]);

    let toolbar = adw::HeaderBar::new();
    let title = gtk::Label::new(Some("FMEditor"));
    title.add_css_class("title");
    toolbar.set_title_widget(Some(&title));
    let mode = gtk::Label::new(Some("DEMO"));
    mode.add_css_class("success");
    mode.set_margin_end(12);
    toolbar.pack_end(&mode);
    let freezes = gtk::Label::new(Some("Freezes: 0"));
    freezes.set_margin_end(12);
    toolbar.pack_end(&freezes);
    let backend = Arc::clone(&state.backend);
    let manager = Rc::clone(&state.freezes);
    let freeze_count = freezes.clone();
    glib::timeout_add_seconds_local(1, move || {
        let rules = manager.borrow().rules.clone();
        freeze_count.set_text(&format!("Freezes: {}", rules.len()));
        for rule in rules {
            match backend.read_fields(rule.entity_id, std::slice::from_ref(&rule.field)) {
                Ok(actual) => {
                    if let Some(current) = actual.get(&rule.field) {
                        if current != &rule.value && matches!(backend.mode(), fmeditor_core::backend::BackendMode::Demo | fmeditor_core::backend::BackendMode::LiveReadWrite) {
                            let expected = actual;
                            let changes = [(rule.field.clone(), rule.value.clone())].into();
                            if let Err(error) = backend.apply_changes(rule.entity_id, &expected, &changes) {
                                tracing::warn!(%error, "freeze rule could not be reapplied");
                            }
                        }
                    }
                }
                Err(error) => tracing::warn!(%error, entity_id = rule.entity_id.0, "could not read frozen field"),
            }
        }
        glib::ControlFlow::Continue
    });

    let split = adw::NavigationSplitView::new();
    let stack = views::build_stack(&state);
    let sidebar_widget = views::navigation_list(&stack);
    let sidebar = adw::NavigationPage::new(&sidebar_widget, "FMEditor");
    let content = adw::NavigationPage::new(&stack, "FM26 Editor");
    split.set_sidebar(Some(&sidebar));
    split.set_content(Some(&content));
    let layout = gtk::Box::new(gtk::Orientation::Vertical, 0);
    layout.append(&toolbar);
    layout.append(&split);
    window.set_content(Some(&layout));
    window.present();
}

fn apply_history_batch(state: &AppState, forward: bool) {
    let batch = if forward { state.journal.borrow_mut().redo_batch() } else { state.journal.borrow_mut().undo_batch() };
    let Some(batch) = batch else { return };
    let mut transaction = std::collections::BTreeMap::new();
    for change in &batch.changes {
        let (expected, new) = if forward { (&change.before, &change.after) } else { (&change.after, &change.before) };
        let pair = transaction.entry(change.entity_id).or_insert_with(|| (std::collections::BTreeMap::new(), std::collections::BTreeMap::new()));
        pair.0.insert(change.field.clone(), expected.clone());
        pair.1.insert(change.field.clone(), new.clone());
    }
    if let Err(error) = state.backend.apply_batch(&transaction) {
        if forward { state.journal.borrow_mut().undo_batch(); } else { state.journal.borrow_mut().redo_batch(); }
        tracing::error!(%error, "keyboard undo/redo was rejected");
        return;
    }
    if let Some(path) = fmeditor_core::journal::default_journal_path() {
        if let Err(error) = state.journal.borrow().persist_jsonl(&path) {
            tracing::error!(%error, "could not persist keyboard undo/redo");
        }
    }
}
