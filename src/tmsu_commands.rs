use std::collections::BTreeSet;
use std::env;
use std::ffi::{CString, OsStr};
use std::io::{self, Read};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::{mpsc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

// leave enough time for files and databases on slow network mounts
const TAGS_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_TAGS_OUTPUT: u64 = 1024 * 1024;
const MAX_ERROR_LINES: usize = 10;
// allow more than one, so that a hung lookup, such as one for a dead mount point, does not block
// the other files in its folder
const MAX_LOOKUPS_PER_FOLDER: usize = 3;

static RUNNING_LOOKUPS: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());
static LOOKUP_ENDED: Condvar = Condvar::new();

/// Returns an error of kind `Other` if tmsu ran but reported an error, for example because it
/// found no database for `path`.
pub fn tags(path: &Path) -> io::Result<Vec<String>> {
    let mut command = tmsu_command(path)?;
    command
        .arg("tags")
        .arg("-1") // one tag per line
        .arg(path);
    let output = limited_output(path, command, TAGS_TIMEOUT, MAX_TAGS_OUTPUT)?;
    check_status(&output)?;
    Ok(parse_tags(&output.stdout, path))
}

/// Tells whether an error from `tags` means that no database covers the path.
pub fn is_no_database_error(err: &io::Error) -> bool {
    // compare the message, because tmsu exits with status 1 for every error
    err.to_string().starts_with("tmsu: no database found")
}

/// Counts as the running lookup of `path` until dropped.
struct LookupSlot {
    path: PathBuf,
}

impl LookupSlot {
    /// Waits while another lookup of `path` is running, or while `MAX_LOOKUPS_PER_FOLDER` lookups
    /// are running in the folder of `path`.
    fn acquire(path: &Path, timeout: Duration) -> io::Result<LookupSlot> {
        let folder = working_dir(path);
        let (mut running, wait) = LOOKUP_ENDED
            .wait_timeout_while(RUNNING_LOOKUPS.lock().unwrap(), timeout, |running| {
                let in_folder = running.iter().filter(|other| working_dir(other) == folder);
                // allow only one per file, so that repeated lookups of a hung file do not use up
                // the slots of its folder
                running.contains(path) || in_folder.count() >= MAX_LOOKUPS_PER_FOLDER
            })
            .unwrap();
        if wait.timed_out() {
            return Err(timed_out());
        }

        let path = path.to_path_buf();
        running.insert(path.clone());
        Ok(LookupSlot { path })
    }
}

impl Drop for LookupSlot {
    fn drop(&mut self) {
        RUNNING_LOOKUPS.lock().unwrap().remove(&self.path);
        LOOKUP_ENDED.notify_all();
    }
}

/// Waits up to `timeout` for a free lookup slot for `path`, then runs `command` for up to
/// `timeout`. The two limits are separate, so that a slow lookup can still finish after waiting for
/// another slow lookup of the same file.
fn limited_output(
    path: &Path,
    mut command: Command,
    timeout: Duration,
    max_len: u64,
) -> io::Result<Output> {
    let slot = LookupSlot::acquire(path, timeout)?;

    let (sender, receiver) = mpsc::channel();
    // start and kill tmsu on another thread, because both can hang if the file is on a mount that
    // does not respond
    thread::spawn(move || {
        // keep the slot until tmsu has ended, even if the caller stopped waiting, so that hung
        // lookups cannot pile up
        let _slot = slot;
        let _ = sender.send(run_with_limits(&mut command, Some(timeout), Some(max_len)));
    });
    receiver
        .recv_timeout(timeout)
        .unwrap_or_else(|_| Err(timed_out()))
}

fn timed_out() -> io::Error {
    io::Error::new(io::ErrorKind::TimedOut, "tmsu took too long")
}

fn run_with_limits(
    command: &mut Command,
    timeout: Option<Duration>,
    max_len: Option<u64>,
) -> io::Result<Output> {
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

fn wait_with_limits(
    child: &mut Child,
    timeout: Option<Duration>,
    max_len: Option<u64>,
) -> io::Result<Output> {
    let deadline = timeout.map(|timeout| Instant::now() + timeout);

    let mut stdout_pipe = child.stdout.take();
    let mut stderr_pipe = child.stderr.take();
    set_nonblocking(&stdout_pipe)?;
    set_nonblocking(&stderr_pipe)?;
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();

    // poll for the exit status instead of waiting for the end of the pipes, because a process that
    // another thread is starting can hold copies of the pipes open after tmsu has ended
    loop {
        // check the status before reading, so that the last read gets all remaining output
        let status = child.try_wait()?;
        read_available(&mut stdout_pipe, &mut stdout, max_len)?;
        read_available(&mut stderr_pipe, &mut stderr, max_len)?;
        if let Some(status) = status {
            return Ok(Output {
                status,
                stdout,
                stderr,
            });
        }
        if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
            return Err(timed_out());
        }
        thread::sleep(Duration::from_millis(1));
    }
}

fn set_nonblocking<F: AsRawFd>(pipe: &Option<F>) -> io::Result<()> {
    if let Some(pipe) = pipe {
        if unsafe { libc::fcntl(pipe.as_raw_fd(), libc::F_SETFL, libc::O_NONBLOCK) } == -1 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

/// Appends the output that a non-blocking `pipe` holds right now to `bytes`.
fn read_available<R: Read>(
    pipe: &mut Option<R>,
    bytes: &mut Vec<u8>,
    max_len: Option<u64>,
) -> io::Result<()> {
    if let Some(pipe) = pipe {
        let limit = max_len.map_or(u64::MAX, |max_len| max_len + 1 - bytes.len() as u64);
        match pipe.take(limit).read_to_end(bytes) {
            Err(err) if err.kind() != io::ErrorKind::WouldBlock => return Err(err),
            _ => {}
        }
    }
    if max_len.is_some_and(|max_len| bytes.len() as u64 > max_len) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "tmsu printed too much output",
        ));
    }
    Ok(())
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
    // replace NUL, because GTK panics on strings with NUL and nautilus-extension3 cuts them off at the NUL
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
    // set no limits, because tmsu can take long to tag large files, and stopping tmsu early would
    // leave the edit incomplete
    check_status(&run_with_limits(command, None, None)?)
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
    use super::{
        check_status, find_in_path, is_no_database_error, limited_output, parse_tags, run,
        MAX_LOOKUPS_PER_FOLDER,
    };
    use std::env;
    use std::fs;
    use std::io;
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::process::CommandExt;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Output};
    use std::thread;
    use std::time::{Duration, Instant};

    const SLOW_START: Duration = Duration::from_secs(2);

    fn temp_dir(test_name: &str) -> PathBuf {
        let name = format!("tmsu-nautilus-{}-{}", std::process::id(), test_name);
        let dir = env::temp_dir().join(name);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn shell(script: &str) -> Output {
        let mut command = Command::new("sh");
        command.arg("-c").arg(script);
        limited_output(Path::new("/shell/a"), command, Duration::from_secs(5), 100).unwrap()
    }

    fn slow_starting_command() -> Command {
        let mut command = Command::new("true");
        // sleep before exec to block spawn, as a folder on an unresponsive mount would
        unsafe {
            command.pre_exec(|| {
                thread::sleep(SLOW_START);
                Ok(())
            });
        }
        command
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
        let path = Path::new("/stdout/a");
        let output = limited_output(path, command, Duration::from_secs(5), 3).unwrap();
        assert_eq!(output.stdout, b"abc");
        assert!(check_status(&output).is_ok());
    }

    #[test]
    fn limited_output_does_not_wait_for_other_holders_of_the_pipes() {
        // the background process keeps the pipes open after the shell has ended
        let output = shell("sleep 10 & echo abc; echo def >&2");
        assert_eq!(output.stdout, b"abc\n");
        assert_eq!(output.stderr, b"def\n");
    }

    #[test]
    fn run_does_not_wait_for_other_holders_of_the_pipes() {
        let mut command = Command::new("sh");
        // the background process keeps the pipes open after the shell has ended
        command.arg("-c").arg("sleep 10 & echo abc >&2; exit 1");
        let start = Instant::now();
        let err = run(&mut command).unwrap_err();
        assert_eq!(err.to_string(), "abc");
        assert!(start.elapsed() < Duration::from_secs(5));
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
        let path = Path::new("/sleep/a");
        let start = Instant::now();
        let err = limited_output(path, command, Duration::from_millis(100), 100).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::TimedOut);
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn limited_output_times_out_after_output_is_closed() {
        let mut command = Command::new("sh");
        command.arg("-c").arg("exec sleep 10 >&- 2>&-");
        let path = Path::new("/closed-output/a");
        let start = Instant::now();
        let err = limited_output(path, command, Duration::from_millis(100), 100).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::TimedOut);
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn limited_output_times_out_while_starting() {
        let path = Path::new("/slow-start/a");
        let command = slow_starting_command();
        let start = Instant::now();
        let err = limited_output(path, command, Duration::from_millis(100), 100).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::TimedOut);
        assert!(start.elapsed() < SLOW_START);
    }

    #[test]
    fn limited_output_limits_lookups_per_folder() {
        let dir = temp_dir("lookups");
        let marker = dir.join("marker");
        let folder = dir.join("hung");
        let path = folder.join("a");
        let short = Duration::from_millis(100);
        let long = Duration::from_secs(5);
        let start = Instant::now();
        for i in 0..MAX_LOOKUPS_PER_FOLDER {
            let hung = folder.join(format!("hung-{}", i));
            let err = limited_output(&hung, slow_starting_command(), short, 100).unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::TimedOut);
        }

        let mut command = Command::new("touch");
        command.arg(&marker);
        let err = limited_output(&path, command, short, 100).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::TimedOut);
        assert!(!marker.exists());

        limited_output(&dir.join("other/a"), Command::new("true"), long, 100).unwrap();
        assert!(start.elapsed() < SLOW_START);

        limited_output(&path, Command::new("true"), long, 100).unwrap();
        assert!(start.elapsed() >= SLOW_START);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn limited_output_limits_lookups_per_file() {
        let hung = Path::new("/hung-file/hung");
        let short = Duration::from_millis(100);
        let long = Duration::from_secs(5);
        let start = Instant::now();
        for _ in 0..MAX_LOOKUPS_PER_FOLDER {
            let err = limited_output(hung, slow_starting_command(), short, 100).unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::TimedOut);
        }

        let sibling = Path::new("/hung-file/a");
        limited_output(sibling, Command::new("true"), long, 100).unwrap();
        assert!(start.elapsed() < SLOW_START);

        limited_output(hung, Command::new("true"), long, 100).unwrap();
        assert!(start.elapsed() >= SLOW_START);
    }

    #[test]
    fn limited_output_does_not_count_the_wait_for_a_slot() {
        let path = Path::new("/queued/a");
        let short = Duration::from_millis(100);
        let err = limited_output(path, slow_starting_command(), short, 100).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::TimedOut);

        // long enough for the wait or the command, but not for both together
        let timeout = SLOW_START * 3 / 2;
        let start = Instant::now();
        limited_output(path, slow_starting_command(), timeout, 100).unwrap();
        assert!(start.elapsed() > timeout);
    }

    #[test]
    fn limited_output_rejects_long_output() {
        let path = Path::new("/long-output/a");
        let start = Instant::now();
        let timeout = Duration::from_secs(5);
        let err = limited_output(path, Command::new("yes"), timeout, 100).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        assert!(start.elapsed() < timeout);
    }
}
