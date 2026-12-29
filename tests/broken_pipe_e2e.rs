use std::fs;
use std::io::pipe;
use std::process::{Command, Stdio};

fn assert_clean_broken_pipe_exit(args: &[&str]) -> Result<(), Box<dyn std::error::Error>> {
    let (reader, writer) = pipe()?;
    drop(reader);

    let output = Command::new(env!("CARGO_BIN_EXE_cmp"))
        .args(args)
        .stdout(Stdio::from(writer))
        .stderr(Stdio::piped())
        .output()?;

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "expected exit 0 for cmp {:?}, got {:?}; stderr={}",
        args,
        output.status,
        stderr
    );
    assert!(
        !stderr.contains("panicked") && !stderr.contains("failed printing to"),
        "unexpected panic output for cmp {:?}: {}",
        args,
        stderr
    );
    Ok(())
}

#[test]
fn cmp_help_exits_cleanly_on_broken_pipe() -> Result<(), Box<dyn std::error::Error>> {
    assert_clean_broken_pipe_exit(&["--help"])
}

#[test]
fn cmp_home_audit_exits_cleanly_on_broken_pipe() -> Result<(), Box<dyn std::error::Error>> {
    let ws = std::env::temp_dir().join(format!("cmp_broken_pipe_ws_{}", std::process::id()));
    fs::create_dir_all(&ws)?;
    let ws_str = ws.to_string_lossy().to_string();
    let res = assert_clean_broken_pipe_exit(&["home-audit", "--workspace", &ws_str, "--json"]);
    let _ = fs::remove_dir_all(&ws);
    res
}
