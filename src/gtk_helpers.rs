use crate::gtk_ffi::gtk_init;
use gtk::prelude::*;
use std::ptr;

// workaround for https://github.com/gtk-rs/gtk/issues/405
pub fn init_gtk() {
    let mut argc = 0;
    unsafe {
        gtk_init(&mut argc, ptr::null_mut());
        gtk::set_initialized();
    }
}

pub fn toplevel_window(widget: &impl IsA<gtk::Widget>) -> Option<gtk::Window> {
    widget
        .toplevel()
        .and_then(|toplevel| toplevel.downcast::<gtk::Window>().ok())
}

/// Returns while the dialog is still open.
pub fn show_error_dialog(parent: Option<&gtk::Window>, message: &str) -> gtk::MessageDialog {
    let dialog = gtk::MessageDialog::new(
        parent,
        gtk::DialogFlags::MODAL | gtk::DialogFlags::DESTROY_WITH_PARENT,
        gtk::MessageType::Error,
        gtk::ButtonsType::Close,
        message,
    );
    dialog.set_title("TMSU");
    // do not call run, because the user can open another TMSU window during the call: run would then
    // return only after that window closes, but the dialog blocks all input to that window
    dialog.connect_response(|dialog, _| dialog.close());
    dialog.show();
    dialog
}

/// Closes `window` once the user has closed the dialog.
pub fn show_error_dialog_and_close(window: &gtk::Window, message: &str) {
    let dialog = show_error_dialog(Some(window), message);
    let window = window.clone();
    // wait for the end of the dialog, because GTK ignores close requests for other windows while a
    // modal dialog is open
    dialog.connect_destroy(move |_| window.close());
}
