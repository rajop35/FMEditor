use adw::prelude::*;
use fmeditor_core::{
    bulk::{BulkDiffPreview, DiffStatus},
    model::FieldValue,
};
use std::{rc::Rc, time::Duration};

pub fn debounce<F>(delay: Duration, callback: F) -> impl Fn() + 'static
where
    F: Fn() + 'static,
{
    let pending = Rc::new(std::cell::RefCell::new(None::<gtk::glib::SourceId>));
    let callback = Rc::new(callback);
    move || {
        if let Some(source) = pending.borrow_mut().take() {
            source.remove();
        }
        let pending_cb = Rc::clone(&pending);
        let callback = Rc::clone(&callback);
        let source = gtk::glib::timeout_add_local_once(delay, move || {
            pending_cb.borrow_mut().take();
            callback();
        });
        *pending.borrow_mut() = Some(source);
    }
}

pub fn attr_css_class(value: f64) -> &'static str {
    if value <= 5.0 {
        "attr-poor"
    } else if value <= 10.0 {
        "attr-mid"
    } else if value <= 15.0 {
        "attr-good"
    } else {
        "attr-elite"
    }
}

pub fn attr_badge(value: f64) -> gtk::Label {
    let label = gtk::Label::new(Some(&format!("{value:.0}")));
    label.add_css_class("attr-badge");
    label.add_css_class(attr_css_class(value));
    label.set_halign(gtk::Align::Center);
    label
}

pub fn ca_pa_badge(ca: f64, pa: f64) -> gtk::Label {
    let label = gtk::Label::new(Some(&format!("{ca:.0}/{pa:.0}")));
    label.set_tooltip_text(Some("Current Ability / Potential Ability (out of 200)"));
    label.add_css_class("chip");
    label.add_css_class(if pa >= 165.0 {
        "chip-ok"
    } else if pa >= 135.0 {
        "chip-gold"
    } else {
        "attr-mid"
    });
    label
}

pub fn chip(text: &str, css: &str) -> gtk::Label {
    let label = gtk::Label::new(Some(text));
    label.add_css_class("chip");
    label.add_css_class(css);
    label
}

pub fn section_label(text: &str) -> gtk::Label {
    let label = gtk::Label::new(Some(&text.to_uppercase()));
    label.add_css_class("retro-section");
    label.set_xalign(0.0);
    label
}

pub fn stat_tile(label_text: &str, value_text: &str) -> (gtk::Box, gtk::Label) {
    let card = gtk::Box::new(gtk::Orientation::Vertical, 4);
    card.add_css_class("retro-stat");
    card.set_hexpand(true);
    let label = gtk::Label::new(Some(&label_text.to_uppercase()));
    label.add_css_class("retro-stat-label");
    label.set_xalign(0.0);
    let value = gtk::Label::new(Some(value_text));
    value.add_css_class("retro-stat-value");
    value.set_xalign(0.0);
    card.append(&label);
    card.append(&value);
    (card, value)
}

pub fn pretty_field(path: &str) -> String {
    path.rsplit('.')
        .next()
        .unwrap_or(path)
        .replace('_', " ")
        .split_whitespace()
        .map(|w| {
            let mut chars = w.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn format_val(value: Option<&FieldValue>) -> String {
    value.map(FieldValue::format_short).unwrap_or_else(|| "—".into())
}

pub fn show_diff_dialog(
    parent: Option<&gtk::Window>,
    title: &str,
    preview: &BulkDiffPreview,
    on_confirm: Rc<dyn Fn()>,
) {
    let dialog = gtk::Window::builder()
        .title(title)
        .default_width(760)
        .default_height(520)
        .modal(true)
        .build();
    if let Some(p) = parent {
        dialog.set_transient_for(Some(p));
    }

    let root = gtk::Box::new(gtk::Orientation::Vertical, 10);
    root.set_margin_top(14);
    root.set_margin_bottom(14);
    root.set_margin_start(16);
    root.set_margin_end(16);

    let changed = preview
        .entries
        .iter()
        .filter(|e| matches!(e.status, DiffStatus::Changed | DiffStatus::Clamped))
        .count();
    let clamped = preview
        .entries
        .iter()
        .filter(|e| e.status == DiffStatus::Clamped)
        .count();
    let skipped = preview
        .entries
        .iter()
        .filter(|e| e.status == DiffStatus::Skipped)
        .count();
    let unchanged = preview
        .entries
        .iter()
        .filter(|e| e.status == DiffStatus::Unchanged)
        .count();

    let banner = gtk::Box::new(gtk::Orientation::Vertical, 4);
    banner.add_css_class("retro-banner");
    let head = gtk::Label::new(Some(&format!("Preview Changes — {title}")));
    head.add_css_class("retro-section");
    head.set_xalign(0.0);
    let summary = gtk::Label::new(Some(&format!(
        "WILL APPLY: {changed}  |  CLAMPED: {clamped}  |  UNCHANGED: {unchanged}  |  SKIPPED: {skipped}"
    )));
    summary.add_css_class("retro-mono");
    summary.set_xalign(0.0);
    banner.append(&head);
    banner.append(&summary);
    root.append(&banner);

    let list = gtk::ListBox::new();
    list.add_css_class("retro-list");
    list.set_selection_mode(gtk::SelectionMode::None);

    let mut shown = 0usize;
    for entry in &preview.entries {
        if shown >= 500 {
            let more = gtk::Label::new(Some(&format!(
                "... and {} more row(s) omitted from preview display",
                preview.entries.len() - shown
            )));
            more.add_css_class("retro-dim");
            more.set_margin_top(6);
            more.set_margin_bottom(6);
            list.append(&more);
            break;
        }
        shown += 1;
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        row.set_margin_top(3);
        row.set_margin_bottom(3);
        row.set_margin_start(6);
        row.set_margin_end(6);

        let name = gtk::Label::new(Some(&entry.entity_name));
        name.set_xalign(0.0);
        name.set_width_chars(28);
        name.set_ellipsize(gtk::pango::EllipsizeMode::End);

        let field = gtk::Label::new(Some(&pretty_field(&entry.field.0)));
        field.add_css_class("retro-dim");
        field.set_xalign(0.0);
        field.set_width_chars(18);
        field.set_ellipsize(gtk::pango::EllipsizeMode::End);

        let delta = gtk::Label::new(Some(&format!(
            "{}  →  {}",
            format_val(entry.old.as_ref()),
            format_val(entry.new.as_ref())
        )));
        delta.set_hexpand(true);
        delta.set_xalign(0.0);

        let (tag_text, css) = match entry.status {
            DiffStatus::Changed => ("CHANGE", "diff-changed"),
            DiffStatus::Clamped => ("CLAMPED", "diff-clamped"),
            DiffStatus::Skipped => ("SKIP", "diff-skipped"),
            DiffStatus::Unchanged => ("SAME", "diff-unchanged"),
        };
        delta.add_css_class(css);
        let tag = gtk::Label::new(Some(tag_text));
        tag.add_css_class(css);
        tag.set_width_chars(8);

        row.append(&name);
        row.append(&field);
        row.append(&delta);
        row.append(&tag);
        list.append(&row);
    }

    let scroll = gtk::ScrolledWindow::builder()
        .vexpand(true)
        .child(&list)
        .build();
    root.append(&scroll);

    let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    buttons.set_halign(gtk::Align::End);
    let cancel = gtk::Button::with_label("Cancel");
    let confirm = gtk::Button::with_label(&format!("Apply {changed} Change(s)"));
    confirm.add_css_class("retro-accent");
    confirm.set_sensitive(changed > 0);
    buttons.append(&cancel);
    buttons.append(&confirm);
    root.append(&buttons);

    let dialog_cancel = dialog.clone();
    cancel.connect_clicked(move |_| dialog_cancel.close());
    let dialog_ok = dialog.clone();
    confirm.connect_clicked(move |_| {
        on_confirm();
        dialog_ok.close();
    });

    dialog.set_child(Some(&root));
    dialog.present();
}

pub fn apply_kit_swatch_color(widget: &gtk::Box, r: u8, g: u8, b: u8) {
    let provider = gtk::CssProvider::new();
    provider.load_from_data(&format!(
        ".swatch-active {{ background-color: rgb({r}, {g}, {b}); }}"
    ));
    widget.add_css_class("swatch-active");
    // Attach per-widget provider at application priority using StyleContext (still valid in gtk4 0.11).
    #[allow(deprecated)]
    widget
        .style_context()
        .add_provider(&provider, gtk::STYLE_PROVIDER_PRIORITY_USER);
}
