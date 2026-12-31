mod auto_pick;
mod bulk_edit;
mod attribute_toolbar;
mod clubs;
mod compare;
mod dashboard;
mod journal;
mod logs;
mod nations;
mod player_filters;
mod players;
mod profile;
mod saved_lists;
mod staff;
mod templates;

use crate::AppState;
use adw::prelude::*;
use fmeditor_core::{
    journal::JournalBatch,
    model::{EntityId, FieldPath, FieldValue},
};
use std::{collections::BTreeMap, path::PathBuf};

pub fn build_stack(state: &AppState) -> gtk::Stack {
    let stack = gtk::Stack::new();
    stack.set_transition_type(gtk::StackTransitionType::Crossfade);
    stack.set_transition_duration(120);
    for (name, title, subtitle) in views() {
        let page = page(title, subtitle);
        match name {
            "dashboard" => dashboard::build(&page, state),
            "players" => players::build(&page, state),
            "compare" => compare::build(&page, state),
            "bulk" => bulk_edit::build(&page, state),
            "clubs" => clubs::build(&page, state),
            "nations" => nations::build(&page, state),
            "staff" => staff::build(&page, state),
            "autopick" => auto_pick::build(&page, state),
            "templates" => templates::build(&page, state),
            "journal" => journal::build(&page, state),
            "logs" => logs::build(&page, state),
            "profile" => profile::build(&page),
            _ => {}
        }
        stack.add_titled(&page, Some(name), title);
    }
    stack
}

pub fn navigation_list(stack: &gtk::Stack) -> gtk::Widget {
    let wrapper = gtk::Box::new(gtk::Orientation::Vertical, 6);
    wrapper.add_css_class("retro-sidebar");
    let label = gtk::Label::new(Some("MODULES"));
    label.add_css_class("retro-section");
    label.set_xalign(0.0);
    label.set_margin_top(6);
    label.set_margin_start(6);
    wrapper.append(&label);

    let sidebar = gtk::StackSidebar::new();
    sidebar.set_stack(stack);
    sidebar.set_vexpand(true);
    wrapper.append(&sidebar);

    let footer = gtk::Label::new(Some(concat!("v", env!("CARGO_PKG_VERSION"), " • Linux")));
    footer.add_css_class("retro-subtitle");
    footer.set_xalign(0.0);
    footer.set_margin_start(8);
    footer.set_margin_bottom(8);
    wrapper.append(&footer);

    wrapper.upcast()
}

fn page(title: &str, subtitle: &str) -> gtk::Box {
    let page = gtk::Box::new(gtk::Orientation::Vertical, 10);
    page.set_margin_top(14);
    page.set_margin_bottom(14);
    page.set_margin_start(18);
    page.set_margin_end(18);

    let header = gtk::Box::new(gtk::Orientation::Vertical, 2);
    let heading = gtk::Label::new(Some(&title.to_uppercase()));
    heading.add_css_class("retro-heading");
    heading.set_xalign(0.0);
    let sub = gtk::Label::new(Some(subtitle));
    sub.add_css_class("retro-subtitle");
    sub.set_xalign(0.0);
    header.append(&heading);
    header.append(&sub);
    page.append(&header);

    let sep = gtk::Separator::new(gtk::Orientation::Horizontal);
    page.append(&sep);
    page
}

fn views() -> [(&'static str, &'static str, &'static str); 12] {
    [
        ("dashboard", "Dashboard", "Process link, save files, and status"),
        ("players", "Players", "Search and edit player attributes"),
        ("compare", "Compare", "Compare two players side-by-side"),
        ("bulk", "Bulk Edit", "Apply formulas with preview and undo"),
        ("clubs", "Clubs", "Finances, facilities, kits, and squad"),
        ("nations", "Nations", "National pools, safe boosts, and stats"),
        ("staff", "Staff", "Coaches, scouts, and transfers"),
        ("autopick", "Scout Drafts", "Draft balanced players from any league"),
        ("templates", "Templates", "Saved lists and reusable presets"),
        ("journal", "Journal", "History, checkpoints, freezes, exports"),
        ("logs", "Logs", "Health, Save Guard, RAM & readable error log"),
        ("profile", "Scanner", "PE64 inspector and memory profiles"),
    ]
}

pub fn journal_transaction(
    batch: &JournalBatch,
    forward: bool,
) -> BTreeMap<EntityId, (BTreeMap<FieldPath, FieldValue>, BTreeMap<FieldPath, FieldValue>)> {
    let mut tx: BTreeMap<EntityId, (BTreeMap<FieldPath, FieldValue>, BTreeMap<FieldPath, FieldValue>)> =
        BTreeMap::new();
    for change in &batch.changes {
        let (expected, new) = if forward {
            (&change.before, &change.after)
        } else {
            (&change.after, &change.before)
        };
        let pair = tx
            .entry(change.entity_id)
            .or_insert_with(|| (BTreeMap::new(), BTreeMap::new()));
        pair.0.insert(change.field.clone(), expected.clone());
        pair.1.insert(change.field.clone(), new.clone());
    }
    tx
}

pub fn export_path(filename: &str) -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join(filename)
}
