use crate::file_helpers::local_path;
use crate::tmsu_commands;
use nautilus_extension3::{FileInfo, InfoProvider};
use std::io;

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
        let tags = tmsu_commands::tags(&path).unwrap_or_else(|err| {
            // do not log errors that tmsu itself reports, because most folders have no tmsu database
            if err.kind() != io::ErrorKind::Other {
                eprintln!("could not query tmsu tags: {}", err);
            }
            Vec::new()
        });
        let attr_value = tags.join(" ");

        file_info.add_attribute(attr_name, &attr_value);
    }

    fn allow_parallel_updates(&self) -> bool {
        true
    }
}
