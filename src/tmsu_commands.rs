use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::process::Command;

pub fn tags(path: &Path) -> Vec<String> {
    let output_result = Command::new("tmsu")
        .arg("tags")
        .arg("-1") // one tag per line
        .arg(path)
        .current_dir(working_dir(path))
        .output();

    match output_result {
        Ok(output) => parse_tags(&output.stdout, path),
        Err(err) => {
            eprintln!("could not query tmsu tags: {}", err);
            Vec::new()
        }
    }
}

fn parse_tags(stdout: &[u8], path: &Path) -> Vec<String> {
    // skip one header line plus one per newline in the path, because the header is the path
    let newlines_in_path = path.as_os_str().as_bytes().iter().filter(|&&b| b == b'\n');
    let header_lines = 1 + newlines_in_path.count();

    String::from_utf8_lossy(stdout)
        // replace NUL, because GTK and nautilus-extension panic on strings with NUL
        .replace('\0', "\u{FFFD}")
        .lines()
        .skip(header_lines)
        .map(|s| s.to_owned())
        .collect()
}

pub fn add_tags<P: AsRef<Path>, T: AsRef<str>>(paths: &[P], tags: &[T]) {
    if paths.is_empty() {
        return;
    }

    for tag in tags {
        Command::new("tmsu")
            .arg("tag")
            .arg(format!("--tags=\"{}\"", tag.as_ref()))
            .args(paths.iter().map(|path| path.as_ref()))
            .current_dir(working_dir(paths[0].as_ref()))
            .output()
            .expect("failed to tag files");
    }
}

pub fn untag(path: &Path, tag: &str) {
    Command::new("tmsu")
        .arg("untag")
        .arg(path)
        .arg(tag)
        .current_dir(working_dir(path))
        .output()
        .expect("could not untag");
}

fn working_dir(path: &Path) -> &Path {
    // use the path itself for the filesystem root, which has no parent
    path.parent().unwrap_or(path)
}

#[cfg(test)]
mod tests {
    use super::parse_tags;
    use std::path::Path;

    #[test]
    fn parse_tags_skips_header() {
        let tags = parse_tags(b"/tmp/a:\none\ntwo\n", Path::new("/tmp/a"));
        assert_eq!(tags, ["one", "two"]);
    }

    #[test]
    fn parse_tags_skips_header_of_path_with_newlines() {
        let tags = parse_tags(b"/tmp/a\nb\n:\none\n", Path::new("/tmp/a\nb\n"));
        assert_eq!(tags, ["one"]);
    }

    #[test]
    fn parse_tags_replaces_invalid_utf8_and_nul() {
        let tags = parse_tags(b"/tmp/a:\n\xE9\nx\0y\n", Path::new("/tmp/a"));
        assert_eq!(tags, ["\u{FFFD}", "x\u{FFFD}y"]);
    }

    #[test]
    fn parse_tags_without_tags() {
        assert!(parse_tags(b"", Path::new("/tmp/a")).is_empty());
        assert!(parse_tags(b"/tmp/a:\n", Path::new("/tmp/a")).is_empty());
    }
}
