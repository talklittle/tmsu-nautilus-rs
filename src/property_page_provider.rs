use crate::gtk_helpers;
use crate::tags_list;
use glib::translate::*;
use gtk;
use gtk::prelude::*;
use nautilus_extension3::{FileInfo, PropertyPage, PropertyPageProvider};

pub struct TmsuPropertyPageProvider {}

impl PropertyPageProvider for TmsuPropertyPageProvider {
    fn get_pages(&self, files: &[FileInfo]) -> Vec<PropertyPage> {
        // TODO Edit tags for multiple selected files
        if files.len() != 1 {
            return Vec::new();
        }

        gtk_helpers::init_gtk();

        let label_text = "TMSU tags";
        let label = gtk::Label::new(Some(label_text));

        let page = tags_list::new_widget(files).unwrap_or_else(|| {
            gtk::Label::new(Some("Could not show tags. Unsupported file selected."))
                .upcast::<gtk::Widget>()
        });
        let margin = 10;
        page.set_margin_top(margin);
        page.set_margin_bottom(margin);
        page.set_margin_start(margin);
        page.set_margin_end(margin);

        page.show();

        vec![PropertyPage::new(
            "TMSU tags",
            label.upcast::<gtk::Widget>().to_glib_full(),
            page.to_glib_full(),
        )]
    }
}
