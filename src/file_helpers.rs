use nautilus_extension3::FileInfo;
use percent_encoding::percent_decode;
use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;
use std::path::PathBuf;

pub fn local_path(file_info: &FileInfo) -> Option<PathBuf> {
    path_from_uri(&file_info.get_uri())
}

fn path_from_uri(uri: &str) -> Option<PathBuf> {
    let encoded = uri.strip_prefix("file://")?;
    let bytes = percent_decode(encoded.as_bytes()).collect::<Vec<u8>>();
    let path = PathBuf::from(OsString::from_vec(bytes));
    // reject a URI with a host, such as file://host/x, because it names no local path
    if path.is_absolute() {
        Some(path)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::path_from_uri;
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;
    use std::path::PathBuf;

    #[test]
    fn plain_path() {
        assert_eq!(
            path_from_uri("file:///tmp/a.txt"),
            Some(PathBuf::from("/tmp/a.txt"))
        );
    }

    #[test]
    fn escaped_characters() {
        assert_eq!(
            path_from_uri("file:///tmp/a%20b%23c%25d"),
            Some(PathBuf::from("/tmp/a b#c%d"))
        );
    }

    #[test]
    fn non_utf8_byte_is_kept() {
        assert_eq!(
            path_from_uri("file:///tmp/%E9"),
            Some(PathBuf::from(OsString::from_vec(b"/tmp/\xE9".to_vec())))
        );
    }

    #[test]
    fn rejects_non_local_uris() {
        assert_eq!(path_from_uri("sftp://host/x"), None);
        assert_eq!(path_from_uri("file://host/x"), None);
        assert_eq!(path_from_uri(""), None);
    }
}
