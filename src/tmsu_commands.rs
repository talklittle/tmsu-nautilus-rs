use std::ffi::OsStr;
use std::path::Path;
use std::process::Command;

pub fn tags(path: &str) -> Vec<String> {
    let output_result = Command::new("tmsu")
        .arg("tags")
        .arg("-1") // one tag per line
        .arg(&path)
        .current_dir(working_dir(path))
        .output();

    match output_result {
        Ok(output) => {
            let output_string = String::from_utf8(output.stdout).unwrap();
            output_string
                .lines()
                .skip(1)
                .map(|s| s.to_owned())
                .collect()
        }
        Err(err) => {
            eprintln!("could not query tmsu tags: {}", err);
            Vec::new()
        }
    }
}

pub fn add_tags<S: AsRef<OsStr>, T: AsRef<str>>(filenames: &[S], tags: &[T]) {
    if filenames.is_empty() {
        return;
    }

    for tag in tags {
        Command::new("tmsu")
            .arg("tag")
            .arg(format!("--tags=\"{}\"", tag.as_ref()))
            .args(filenames)
            .current_dir(working_dir(&filenames[0]))
            .output()
            .expect("failed to tag files");
    }
}

pub fn untag(path: &str, tag: &str) {
    Command::new("tmsu")
        .arg("untag")
        .arg(path)
        .arg(tag)
        .current_dir(working_dir(path))
        .output()
        .expect("could not untag");
}

fn working_dir<S: AsRef<OsStr> + ?Sized>(path: &S) -> &Path {
    let path = Path::new(path);
    // use the path itself for the filesystem root, which has no parent
    path.parent().unwrap_or(path)
}
