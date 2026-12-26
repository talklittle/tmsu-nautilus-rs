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

pub fn show_error_dialog(parent: Option<&gtk::Window>, message: &str) {
    let dialog = gtk::MessageDialog::new(
        parent,
        gtk::DialogFlags::MODAL | gtk::DialogFlags::DESTROY_WITH_PARENT,
        gtk::MessageType::Error,
        gtk::ButtonsType::Close,
        message,
    );
    dialog.set_title("TMSU");
    dialog.run();
    dialog.close();
}
