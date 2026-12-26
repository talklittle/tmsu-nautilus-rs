use std::env;
use std::ffi::{CString, OsStr};
use std::io::{self, Read};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

const TAGS_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_TAGS_OUTPUT: u64 = 1024 * 1024;

pub fn tags(path: &Path) -> Vec<String> {
    let output_result = tmsu_command(path).and_then(|mut command| {
        command
            .arg("tags")
            .arg("-1") // one tag per line
            .arg(path);
        limited_output(&mut command, TAGS_TIMEOUT, MAX_TAGS_OUTPUT)
    });

    match output_result {
        Ok(stdout) => parse_tags(&stdout, path),
        Err(err) => {
            eprintln!("could not query tmsu tags: {}", err);
            Vec::new()
        }
    }
}

fn limited_output(command: &mut Command, timeout: Duration, max_len: u64) -> io::Result<Vec<u8>> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let stdout = child.stdout.take();
    let (sender, receiver) = mpsc::channel();
    // read on another thread, because a blocking read has no timeout
    thread::spawn(move || {
        let mut output = Vec::new();
        let result = stdout.map_or(Ok(0), |stdout| {
            stdout.take(max_len + 1).read_to_end(&mut output)
        });
        let _ = sender.send(result.map(|_| output));
    });
    let received = receiver.recv_timeout(timeout);
    // kill on every path, because tmsu may still run after a timeout or too much output
    let _ = child.kill();
    let _ = child.wait();

    let output =
        received.map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "tmsu took too long"))??;
    if output.len() as u64 > max_len {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "tmsu printed too much output",
        ));
    }
    Ok(output)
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
        tmsu_command(paths[0].as_ref())
            .and_then(|mut command| {
                command
                    .arg("tag")
                    .arg(format!("--tags=\"{}\"", tag.as_ref()))
                    .args(paths.iter().map(|path| path.as_ref()))
                    .output()
            })
            .expect("failed to tag files");
    }
}

pub fn untag(path: &Path, tag: &str) {
    tmsu_command(path)
        .and_then(|mut command| command.arg("untag").arg("--").arg(path).arg(tag).output())
        .expect("could not untag");
}

fn tmsu_command(path: &Path) -> io::Result<Command> {
    let path_var = env::var_os("PATH").unwrap_or_default();
    let program = find_in_path("tmsu", &path_var)
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "tmsu was not found in PATH"))?;
    let mut command = Command::new(program);
    command.current_dir(working_dir(path));
    Ok(command)
}

fn find_in_path(name: &str, path_var: &OsStr) -> Option<PathBuf> {
    env::split_paths(path_var)
        // skip relative and empty entries, because the command runs in the file's folder and
        // would resolve such an entry there
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(name))
        .find(|candidate| is_executable_file(candidate))
}

fn is_executable_file(path: &Path) -> bool {
    let c_path = match CString::new(path.as_os_str().as_bytes()) {
        Ok(c_path) => c_path,
        Err(_) => return false,
    };
    // call access, because the mode bits alone do not tell whether this user may execute the file
    path.is_file() && unsafe { libc::access(c_path.as_ptr(), libc::X_OK) } == 0
}

fn working_dir(path: &Path) -> &Path {
    // use the path itself for the filesystem root, which has no parent
    path.parent().unwrap_or(path)
}

#[cfg(test)]
mod tests {
    use super::{find_in_path, limited_output, parse_tags};
    use std::env;
    use std::fs;
    use std::io;
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::time::{Duration, Instant};

    fn temp_dir(test_name: &str) -> PathBuf {
        let name = format!("tmsu-nautilus-{}-{}", std::process::id(), test_name);
        let dir = env::temp_dir().join(name);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn create_file(path: &Path, mode: u32) {
        fs::write(path, "").unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }

    #[test]
    fn find_in_path_skips_relative_and_empty_entries() {
        let dir = temp_dir("relative");
        create_file(&dir.join("tool"), 0o755);
        let up = "../".repeat(env::current_dir().unwrap().components().count());
        let relative = Path::new(&up).join(dir.strip_prefix("/").unwrap());
        let relative_tool = relative.join("tool");
        assert!(relative_tool.is_file());

        let path_var = env::join_paths(&[relative]).unwrap();
        assert_eq!(find_in_path("tool", &path_var), None);
        let path_var = env::join_paths(&["", "."]).unwrap();
        assert_eq!(
            find_in_path(relative_tool.to_str().unwrap(), &path_var),
            None
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn find_in_path_picks_first_executable() {
        let dir = temp_dir("executable");
        let plain = dir.join("plain");
        let executable = dir.join("executable");
        fs::create_dir_all(&plain).unwrap();
        fs::create_dir_all(&executable).unwrap();
        create_file(&plain.join("tool"), 0o644);
        create_file(&executable.join("tool"), 0o755);

        let path_var = env::join_paths(&[plain, executable.clone()]).unwrap();
        assert_eq!(
            find_in_path("tool", &path_var),
            Some(executable.join("tool"))
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn find_in_path_skips_file_that_only_others_can_execute() {
        if unsafe { libc::geteuid() } == 0 {
            return; // root can execute a file if anyone can
        }
        let dir = temp_dir("others");
        let others = dir.join("others");
        let everyone = dir.join("everyone");
        fs::create_dir_all(&others).unwrap();
        fs::create_dir_all(&everyone).unwrap();
        create_file(&others.join("tool"), 0o611);
        create_file(&everyone.join("tool"), 0o755);

        let path_var = env::join_paths(&[others, everyone.clone()]).unwrap();
        assert_eq!(find_in_path("tool", &path_var), Some(everyone.join("tool")));
        fs::remove_dir_all(&dir).unwrap();
    }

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

    #[test]
    fn limited_output_returns_stdout() {
        let mut command = Command::new("printf");
        command.arg("abc");
        let output = limited_output(&mut command, Duration::from_secs(5), 3).unwrap();
        assert_eq!(output, b"abc");
    }

    #[test]
    fn limited_output_times_out() {
        let mut command = Command::new("sleep");
        command.arg("10");
        let start = Instant::now();
        let err = limited_output(&mut command, Duration::from_millis(100), 100).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::TimedOut);
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn limited_output_rejects_long_output() {
        let start = Instant::now();
        let timeout = Duration::from_secs(5);
        let err = limited_output(&mut Command::new("yes"), timeout, 100).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        assert!(start.elapsed() < timeout);
    }
}
