//! Cross-platform protection against stdout/stderr `BrokenPipe` panics.
//!
//! Rust's `println!` / `eprintln!` macros panic when writing to a closed pipe
//! (`EPIPE` on Unix, `ERROR_BROKEN_PIPE` / `ERROR_NO_DATA` on Windows). Under
//! `panic = "abort"`, that turns a routine downstream close (such as piping to
//! `head`) into `SIGABRT` and a core dump. Installing this panic hook exits
//! cleanly with status `0` for stdio broken-pipe panics while leaving socket
//! `SIGPIPE` behavior and all other panics untouched.

use std::io::{self, Write};
use std::sync::Once;

static GUARD_ONCE: Once = Once::new();

/// Install a process-wide panic hook that exits cleanly on stdio `BrokenPipe`.
///
/// Safe to call multiple times; subsequent calls are no-ops.
pub fn install_broken_pipe_guard() {
    GUARD_ONCE.call_once(|| {
        let prev = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let location_file = info.location().map(|l| l.file()).unwrap_or("");
            let rendered = info.to_string();
            if matches_stdio_broken_pipe(location_file, &rendered) {
                std::process::exit(0);
            }
            prev(info);
        }));
    });
}

/// Write a single line to locked stdout, exiting cleanly with status `0` on `BrokenPipe`.
pub fn write_stdout_line(line: &str) {
    let mut out = io::stdout().lock();
    if let Err(err) = writeln!(out, "{}", line) {
        if err.kind() == io::ErrorKind::BrokenPipe {
            std::process::exit(0);
        }
    }
}

pub(crate) fn matches_stdio_broken_pipe(location_file: &str, rendered: &str) -> bool {
    let is_stdio_location =
        location_file.ends_with("io/stdio.rs") || location_file.ends_with("io\\stdio.rs");
    if !is_stdio_location {
        return false;
    }

    let is_stdio_print_msg = rendered.contains("failed printing to stdout:")
        || rendered.contains("failed printing to stderr:");
    if !is_stdio_print_msg {
        return false;
    }

    if rendered.to_ascii_lowercase().contains("broken pipe")
        || rendered.contains("(os error 32)")
        || rendered.contains("(os error 109)")
        || rendered.contains("(os error 232)")
    {
        return true;
    }

    #[cfg(unix)]
    {
        let epipe = io::Error::from_raw_os_error(32).to_string();
        if !epipe.is_empty() && rendered.contains(&epipe) {
            return true;
        }
    }

    #[cfg(windows)]
    {
        for code in [109, 232] {
            let msg = io::Error::from_raw_os_error(code).to_string();
            if !msg.is_empty() && rendered.contains(&msg) {
                return true;
            }
        }
    }

    false
}

#[cfg(test)]
mod tests {
    use super::matches_stdio_broken_pipe;

    #[test]
    fn matches_unix_stdout_and_stderr_broken_pipe() {
        assert!(matches_stdio_broken_pipe(
            "/rustc/58cf8f9c3/library/std/src/io/stdio.rs",
            "panicked at library/std/src/io/stdio.rs:1168:9:\nfailed printing to stdout: Broken pipe (os error 32)"
        ));
        assert!(matches_stdio_broken_pipe(
            "/rustc/58cf8f9c3/library/std/src/io/stdio.rs",
            "panicked at library/std/src/io/stdio.rs:1168:9:\nfailed printing to stderr: Broken pipe (os error 32)"
        ));
    }

    #[test]
    fn matches_windows_broken_pipe_codes() {
        assert!(matches_stdio_broken_pipe(
            r"C:\rustc\library\std\src\io\stdio.rs",
            "failed printing to stdout: The pipe has been ended. (os error 109)"
        ));
        assert!(matches_stdio_broken_pipe(
            r"C:\rustc\library\std\src\io\stdio.rs",
            "failed printing to stderr: The pipe is being closed. (os error 232)"
        ));
    }

    #[test]
    fn matches_localized_epipe_error_code() {
        assert!(matches_stdio_broken_pipe(
            "/rustc/58cf8f9c3/library/std/src/io/stdio.rs",
            "failed printing to stdout: Tube brisé (os error 32)"
        ));
    }

    #[test]
    fn rejects_non_stdio_or_non_broken_pipe_panics() {
        assert!(!matches_stdio_broken_pipe(
            "src/net/client.rs",
            "failed printing to stdout: Broken pipe (os error 32)"
        ));
        assert!(!matches_stdio_broken_pipe(
            "/rustc/58cf8f9c3/library/std/src/io/stdio.rs",
            "failed printing to stdout: No space left on device (os error 28)"
        ));
        assert!(!matches_stdio_broken_pipe(
            "/rustc/58cf8f9c3/library/std/src/io/stdio.rs",
            "index out of bounds: the len is 2 but the index is 5"
        ));
    }
}
