use std::env;
use std::ffi::{CString, OsStr};
use std::io::{self, Read};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

// leave enough time for files and databases on slow network mounts
const TAGS_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_TAGS_OUTPUT: u64 = 1024 * 1024;
const MAX_ERROR_LINES: usize = 10;

/// Returns an error of kind `Other` if tmsu ran but reported an error, for example because it
/// found no database for `path`.
pub fn tags(path: &Path) -> io::Result<Vec<String>> {
    let mut command = tmsu_command(path)?;
    command
        .arg("tags")
        .arg("-1") // one tag per line
        .arg(path);
    let output = limited_output(command, TAGS_TIMEOUT, MAX_TAGS_OUTPUT)?;
    check_status(&output)?;
    Ok(parse_tags(&output.stdout, path))
}

/// Tells whether an error from `tags` means that no database covers the path.
pub fn is_no_database_error(err: &io::Error) -> bool {
    // compare the message, because tmsu exits with status 1 for every error
    err.to_string().starts_with("tmsu: no database found")
}

fn limited_output(mut command: Command, timeout: Duration, max_len: u64) -> io::Result<Output> {
    let (sender, receiver) = mpsc::channel();
    // start and kill tmsu on another thread, because both can hang if the file is on a mount that
    // does not respond
    thread::spawn(move || {
        let _ = sender.send(run_with_limits(&mut command, timeout, max_len));
    });
    receiver
        .recv_timeout(timeout)
        .unwrap_or_else(|_| Err(timed_out()))
}

fn timed_out() -> io::Error {
    io::Error::new(io::ErrorKind::TimedOut, "tmsu took too long")
}

fn run_with_limits(command: &mut Command, timeout: Duration, max_len: u64) -> io::Result<Output> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let result = wait_with_limits(&mut child, timeout, max_len);
    // kill on every path, because tmsu may still run after a timeout or too much output
    let _ = child.kill();
    let _ = child.wait();
    result
}

fn wait_with_limits(child: &mut Child, timeout: Duration, max_len: u64) -> io::Result<Output> {
    let deadline = Instant::now() + timeout;

    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let (sender, receiver) = mpsc::channel();
    // read on another thread, because a blocking read has no timeout
    thread::spawn(move || {
        let result = read_limited(stdout, max_len)
            .and_then(|stdout| Ok((stdout, read_limited(stderr, max_len)?)));
        let _ = sender.send(result);
    });
    let (stdout, stderr) = receiver.recv_timeout(timeout).map_err(|_| timed_out())??;

    // poll for the exit status, because wait has no timeout
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(Output {
                status,
                stdout,
                stderr,
            });
        }
        if Instant::now() >= deadline {
            return Err(timed_out());
        }
        thread::sleep(Duration::from_millis(1));
    }
}

fn read_limited<R: Read>(reader: Option<R>, max_len: u64) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    if let Some(reader) = reader {
        reader.take(max_len + 1).read_to_end(&mut bytes)?;
    }
    if bytes.len() as u64 > max_len {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "tmsu printed too much output",
        ));
    }
    Ok(bytes)
}

fn check_status(output: &Output) -> io::Result<()> {
    if output.status.success() {
        return Ok(());
    }

    let stderr = displayable(&output.stderr);
    let mut lines: Vec<&str> = stderr.trim().lines().collect();
    // keep only the last lines to fit in a dialog, because tmsu prints harmless notices about the
    // files before the errors
    if lines.len() > MAX_ERROR_LINES {
        lines.drain(..lines.len() - MAX_ERROR_LINES);
        lines.insert(0, "\u{2026}");
    }
    let message = if lines.is_empty() {
        format!("tmsu failed ({})", output.status)
    } else {
        lines.join("\n")
    };
    Err(io::Error::new(io::ErrorKind::Other, message))
}

fn parse_tags(stdout: &[u8], path: &Path) -> Vec<String> {
    // skip one header line plus one per newline in the path, because the header is the path
    let newlines_in_path = path.as_os_str().as_bytes().iter().filter(|&&b| b == b'\n');
    let header_lines = 1 + newlines_in_path.count();

    displayable(stdout)
        .lines()
        .skip(header_lines)
        .map(|s| s.to_owned())
        .collect()
}

fn displayable(bytes: &[u8]) -> String {
    // replace NUL, because GTK panics on strings with NUL and nautilus-extension cuts them off at the NUL
    String::from_utf8_lossy(bytes).replace('\0', "\u{FFFD}")
}

pub fn add_tags<P: AsRef<Path>, T: AsRef<str>>(paths: &[P], tags: &[T]) -> io::Result<()> {
    if paths.is_empty() {
        return Ok(());
    }

    let mut result = Ok(());
    for tag in tags {
        let mut command = tmsu_command(paths[0].as_ref())?;
        command
            .arg("tag")
            .arg(format!("--tags=\"{}\"", tag.as_ref()))
            .args(paths.iter().map(|path| path.as_ref()));
        // add the other tags even after an error, because tmsu reports an error if it could not
        // tag one of the files, although it tagged the rest
        result = result.and(run(&mut command));
    }
    result
}

pub fn untag(path: &Path, tag: &str) -> io::Result<()> {
    let mut command = tmsu_command(path)?;
    command.arg("untag").arg("--").arg(path).arg(tag);
    run(&mut command)
}

fn run(command: &mut Command) -> io::Result<()> {
    check_status(&command.output()?)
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
    use super::{check_status, find_in_path, is_no_database_error, limited_output, parse_tags};
    use std::env;
    use std::fs;
    use std::io;
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::process::CommandExt;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Output};
    use std::thread;
    use std::time::{Duration, Instant};

    fn temp_dir(test_name: &str) -> PathBuf {
        let name = format!("tmsu-nautilus-{}-{}", std::process::id(), test_name);
        let dir = env::temp_dir().join(name);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn shell(script: &str) -> Output {
        let mut command = Command::new("sh");
        command.arg("-c").arg(script);
        limited_output(command, Duration::from_secs(5), 100).unwrap()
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
        let output = limited_output(command, Duration::from_secs(5), 3).unwrap();
        assert_eq!(output.stdout, b"abc");
        assert!(check_status(&output).is_ok());
    }

    #[test]
    fn check_status_returns_stderr() {
        let output = shell("echo ignored; printf 'tmsu: a\\000b\\n' >&2; exit 1");
        let err = check_status(&output).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::Other);
        assert_eq!(err.to_string(), "tmsu: a\u{FFFD}b");
    }

    #[test]
    fn is_no_database_error_checks_start_of_message() {
        let script = "echo \"tmsu: no database found: use 'tmsu init' to create one\" >&2; exit 1";
        let err = check_status(&shell(script)).unwrap_err();
        assert!(is_no_database_error(&err));

        let script = "echo 'tmsu: /no database found/a: permission denied' >&2; exit 1";
        let err = check_status(&shell(script)).unwrap_err();
        assert!(!is_no_database_error(&err));
    }

    #[test]
    fn check_status_without_stderr() {
        let err = check_status(&shell("exit 3")).unwrap_err();
        assert_eq!(err.to_string(), "tmsu failed (exit status: 3)");
    }

    #[test]
    fn check_status_shortens_long_stderr() {
        let err = check_status(&shell("seq 1 11 >&2; exit 1")).unwrap_err();
        assert_eq!(err.to_string(), "\u{2026}\n2\n3\n4\n5\n6\n7\n8\n9\n10\n11");
    }

    #[test]
    fn check_status_ignores_stderr_of_successful_command() {
        assert!(check_status(&shell("echo \"tmsu: new tag 'a'\" >&2")).is_ok());
    }

    #[test]
    fn limited_output_times_out() {
        let mut command = Command::new("sleep");
        command.arg("10");
        let start = Instant::now();
        let err = limited_output(command, Duration::from_millis(100), 100).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::TimedOut);
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn limited_output_times_out_after_output_is_closed() {
        let mut command = Command::new("sh");
        command.arg("-c").arg("exec sleep 10 >&- 2>&-");
        let start = Instant::now();
        let err = limited_output(command, Duration::from_millis(100), 100).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::TimedOut);
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn limited_output_times_out_while_starting() {
        // keep this well below the 5 second limit of the other tests, because the child process
        // holds copies of their pipes open until exec
        let startup = Duration::from_secs(2);
        let mut command = Command::new("true");
        // sleep before exec to block spawn, as a folder on an unresponsive mount would
        unsafe {
            command.pre_exec(move || {
                thread::sleep(startup);
                Ok(())
            });
        }
        let start = Instant::now();
        let err = limited_output(command, Duration::from_millis(100), 100).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::TimedOut);
        assert!(start.elapsed() < startup);
    }

    #[test]
    fn limited_output_rejects_long_output() {
        let start = Instant::now();
        let timeout = Duration::from_secs(5);
        let err = limited_output(Command::new("yes"), timeout, 100).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        assert!(start.elapsed() < timeout);
    }
}
