use crate::file_helpers::local_path;
use crate::tmsu_commands;
use nautilus_extension::{FileInfo, InfoProvider};

pub struct TmsuInfoProvider {}

impl InfoProvider for TmsuInfoProvider {
    fn should_update_file_info(&self, file_info: &FileInfo) -> bool {
        "file" == file_info.get_uri_scheme()
    }

    fn update_file_info(&self, file_info: &mut FileInfo) {
        let path = match local_path(file_info) {
            Some(path) => path,
            None => return,
        };
        let attr_name = "tmsu_tags";
        let attr_value = tmsu_commands::tags(&path).join(" ");

        file_info.add_attribute(attr_name, &attr_value);
    }
}
