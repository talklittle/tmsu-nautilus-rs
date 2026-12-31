// GTK List Box widget

use crate::file_helpers::local_path;
use crate::gtk_helpers;
use crate::tmsu_commands;
use gtk;
use gtk::gio;
use gtk::prelude::*;
use nautilus_extension3::FileInfo;
use std::io;
use std::path::PathBuf;

/// Returns `None` if any file is not local, because TMSU only handles local paths.
pub fn new_widget(files: &[FileInfo]) -> Option<gtk::Widget> {
    if files.iter().any(|file| local_path(file).is_none()) {
        return None;
    }

    let frame = gtk::Frame::new(None);

    let scrolled_window = gtk::ScrolledWindow::builder().build();
    scrolled_window.set_policy(gtk::PolicyType::Automatic, gtk::PolicyType::Always);
    frame.add(&scrolled_window);

    let list_box = gtk::ListBox::new();
    for file in files {
        add_tag_rows_from_file(&list_box, file);
    }

    list_box.connect_row_activated(move |list_box, list_box_row| {
        on_row_activated(list_box, list_box_row);
    });
    list_box.show();

    scrolled_window.add(&list_box);
    scrolled_window.show();

    frame.show();

    Some(frame.upcast::<gtk::Widget>())
}

/// Do not keep the returned path for later edits, because the user can rename the file while the list
/// is open.
fn current_path(file: &FileInfo) -> io::Result<PathBuf> {
    local_path(file).ok_or_else(|| {
        let message = "The file is no longer in a local folder";
        io::Error::new(io::ErrorKind::Other, message)
    })
}

fn add_tag_rows_from_file(list_box: &gtk::ListBox, file: &FileInfo) {
    if let Some(value) = file.attributes.get("tmsu_tags") {
        let tags = value.split_whitespace().map(|s| s.to_owned()).collect();
        add_tag_rows(list_box, file, Ok(tags));
        return;
    }

    let loading_row = message_row("Loading tags\u{2026}");
    list_box.add(&loading_row);
    replace_rows_after_lookup(list_box, vec![loading_row.upcast()], file);
}

fn replace_rows_after_lookup(list_box: &gtk::ListBox, old_rows: Vec<gtk::Widget>, file: &FileInfo) {
    let path = current_path(file);
    let lookup = gio::spawn_blocking(move || tmsu_commands::tags(&path?));

    let list_box = list_box.clone();
    let file = file.clone();
    glib::spawn_future_local(async move {
        let result = lookup.await.unwrap_or_else(|_| {
            let message = "The tag lookup stopped unexpectedly";
            Err(io::Error::new(io::ErrorKind::Other, message))
        });
        // drop the result if the list box has no parent, because the window was closed during the
        // lookup
        if list_box.parent().is_none() {
            return;
        }
        for row in &old_rows {
            list_box.remove(row);
        }
        add_tag_rows(&list_box, &file, result);
        list_box.set_sensitive(true);
    });
}

fn add_tag_rows(list_box: &gtk::ListBox, file: &FileInfo, result: io::Result<Vec<String>>) {
    match result {
        Ok(tags) => {
            for tag in tags {
                let row = list_box_row(&tag, file);
                list_box.add(&row);
            }
        }
        Err(err) if tmsu_commands::is_no_database_error(&err) => {
            list_box.add(&message_row("No TMSU database for this folder"));
        }
        Err(err) => list_box.add(&message_row(&format!("Could not show tags. {}", err))),
    }
}

fn message_row(message: &str) -> gtk::ListBoxRow {
    let label = gtk::Label::new(Some(message));
    label.set_halign(gtk::Align::Start);
    label.set_line_wrap(true);

    let row = gtk::ListBoxRow::new();
    // disable activation, because on_row_activated expects a row with a tag
    row.set_activatable(false);
    row.set_selectable(false);
    row.add(&label);
    row.show_all();
    row
}

fn list_box_row(tag: &str, file: &FileInfo) -> gtk::ListBoxRow {
    let list_box_row = gtk::ListBoxRow::new();

    let hbox = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    list_box_row.add(&hbox);

    let tag_and_file_count_vbox = gtk::Box::new(gtk::Orientation::Vertical, 0);
    hbox.pack_start(&tag_and_file_count_vbox, true, true, 6);

    let tag_label = gtk::Label::new(Some(tag));
    tag_label.set_halign(gtk::Align::Start);
    tag_and_file_count_vbox.pack_start(&tag_label, true, true, 0);

    let entry = gtk::Entry::new();
    tag_and_file_count_vbox.pack_start(&entry, true, true, 0);

    let tag_label_clone = tag_label.clone();
    entry.connect_focus_out_event(move |entry, _| {
        // user clicked away; ignore changes
        entry.hide();
        tag_label_clone.show();
        glib::Propagation::Proceed
    });

    let tag_label_clone = tag_label;
    let file_clone = file.clone();
    entry.connect_activate(move |entry| {
        // untag old and tag new

        let old_tag = tag_label_clone.text();
        let new_tags: Vec<String> = entry
            .text()
            .as_str()
            .split_whitespace()
            .map(String::from)
            .collect();

        let result = current_path(&file_clone).and_then(|path| {
            tmsu_commands::untag(&path, old_tag.as_str())?;
            tmsu_commands::add_tags(&[path], &new_tags)
        });
        file_clone.invalidate_extension_info();

        // reload even after an error, because the old tag is gone if only adding the new tags failed
        if let Some(list_box) = entry
            .ancestor(gtk::ListBox::static_type())
            .and_then(|widget| widget.downcast::<gtk::ListBox>().ok())
        {
            reload_tag_rows(&list_box, &file_clone);
        }

        if let Err(err) = result {
            let message = format!("Could not edit tag. {}", err);
            let window = gtk_helpers::toplevel_window(entry);
            gtk_helpers::show_error_dialog(window.as_ref(), &message);
        }
    });

    let remove_button = gtk::Button::new();
    remove_button.set_label("Remove");
    hbox.pack_end(&remove_button, false, false, 0);

    let file_clone = file.clone();
    remove_button.connect_clicked(move |remove_button| {
        on_clicked_remove_cb(remove_button, &file_clone);
    });

    list_box_row.show_all();
    entry.hide();

    list_box_row
}

fn on_clicked_remove_cb(button: &gtk::Button, file: &FileInfo) {
    let hbox = button.parent().unwrap();
    let list_box_row = hbox.parent().unwrap();
    let list_box = list_box_row
        .parent()
        .unwrap()
        .downcast::<gtk::ListBox>()
        .unwrap();

    let tag_and_file_count_vbox = hbox.downcast::<gtk::Container>().unwrap().children()[0].clone();

    let tag_label = tag_and_file_count_vbox
        .downcast::<gtk::Container>()
        .unwrap()
        .children()[0]
        .clone();
    let tag = tag_label.downcast::<gtk::Label>().unwrap().text();

    let result = current_path(file).and_then(|path| tmsu_commands::untag(&path, tag.as_str()));
    file.invalidate_extension_info();

    // reload even after an error, because untag also fails if the file no longer has the tag
    reload_tag_rows(&list_box, file);

    if let Err(err) = result {
        let message = format!("Could not remove tag. {}", err);
        let window = gtk_helpers::toplevel_window(&list_box);
        gtk_helpers::show_error_dialog(window.as_ref(), &message);
    }
}

fn reload_tag_rows(list_box: &gtk::ListBox, file: &FileInfo) {
    // keep the old rows until the lookup finishes, because a shorter list would lose the scroll
    // position
    let old_rows = list_box.children();
    // prevent further edits until then, because the old rows can include a tag that is gone
    list_box.set_sensitive(false);
    replace_rows_after_lookup(list_box, old_rows, file);
}

fn on_row_activated(_list_box: &gtk::ListBox, list_box_row: &gtk::ListBoxRow) {
    let hbox = list_box_row.children()[0]
        .clone()
        .downcast::<gtk::Box>()
        .unwrap();
    let tag_and_file_count_vbox = hbox.children()[0].clone().downcast::<gtk::Box>().unwrap();

    let tag_label = tag_and_file_count_vbox.children()[0]
        .clone()
        .downcast::<gtk::Label>()
        .unwrap();
    let entry = tag_and_file_count_vbox.children()[1]
        .clone()
        .downcast::<gtk::Entry>()
        .unwrap();

    tag_label.hide();
    entry.show();

    entry.set_text(tag_label.text().as_str());
    // lay out the window before focusing the entry, because GTK scrolls to the position of the
    // focused widget, and a widget that was just shown has no position yet
    if let Some(window) = gtk_helpers::toplevel_window(&entry) {
        window.check_resize();
    }
    entry.grab_focus();
}
