#![cfg(unix)]

use std::ffi::OsString;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;

fn rgi_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_rgi"))
}

fn write_executable(path: &Path, script: &str) {
    fs::write(path, script).unwrap();
    let mut perms = fs::metadata(path).unwrap().permissions();
    perms.set_mode(0o755);
    fs::set_permissions(path, perms).unwrap();
}

#[test]
fn preview_invokes_delta_for_code_markdown_and_raw() {
    let dir = tempfile::tempdir().unwrap();
    let mock_delta = dir.path().join("mock-delta");
    let log_file = dir.path().join("delta-invocations.log");

    write_executable(
        &mock_delta,
        &format!(
            "#!/bin/bash\nprintf 'FEATURES=%s ARGS=%s\\n' \"$DELTA_FEATURES\" \"$*\" >> {}\n",
            shell_words::quote(&log_file.to_string_lossy())
        ),
    );

    let code_file = dir.path().join("sample.rs");
    fs::write(&code_file, "fn main() {}\n").unwrap();
    let md_file = dir.path().join("notes.md");
    fs::write(&md_file, "# Heading\n").unwrap();

    let host = rgi::Host {
        callback_argv: vec![rgi_bin().into_os_string()],
        delta_exe: mock_delta.clone(),
    };

    // Code file with line number
    let code = rgi::run(
        [
            OsString::from("_preview"),
            code_file.as_os_str().to_os_string(),
            OsString::from("2"),
        ],
        host.clone(),
    )
    .unwrap();
    assert_eq!(code, 0);

    // Create `delta` symlink pointing to mock-delta so subprocess `_preview` uses it too
    let delta_link = dir.path().join("delta");
    std::os::unix::fs::symlink(&mock_delta, &delta_link).unwrap();

    // Markdown file without RGI_PREVIEW_RAW
    let out = Command::new(rgi_bin())
        .args(["_preview", md_file.to_str().unwrap(), "1"])
        .env_remove("RGI_PREVIEW_RAW")
        .env("PATH", format!("{}:/bin:/usr/bin", dir.path().display()))
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    // Markdown file with RGI_PREVIEW_RAW=1
    let out = Command::new(rgi_bin())
        .args(["_preview", md_file.to_str().unwrap(), "1"])
        .env("RGI_PREVIEW_RAW", "1")
        .env("PATH", format!("{}:/bin:/usr/bin", dir.path().display()))
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    let log = fs::read_to_string(&log_file).unwrap();
    let lines: Vec<&str> = log.lines().collect();
    assert!(
        lines
            .iter()
            .any(|l| l.contains("FEATURES=+-render-markdown")
                && l.contains("--paging=never --width=999 --line-numbers cat --color=always -H 2")
                && l.contains("sample.rs")),
        "missing code invocation in log:\n{log}"
    );
    assert!(
        lines.iter().any(|l| l.contains("FEATURES=+render-markdown")
            && l.contains("--paging=never cat --color=always")
            && l.contains("notes.md")),
        "missing rendered markdown invocation in log:\n{log}"
    );
    assert!(
        lines
            .iter()
            .any(|l| l.contains("FEATURES=+-render-markdown")
                && l.contains("--paging=never --width=999 --line-numbers cat --color=always -H 1")
                && l.contains("notes.md")),
        "missing raw markdown invocation in log:\n{log}"
    );
}

#[test]
fn preview_and_open_ignore_match_text_in_place_of_a_line_number() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("sample.txt");
    fs::write(&file, "some match\n").unwrap();
    write_executable(
        &dir.path().join("delta"),
        "#!/bin/sh\nprintf '%s\\n' \"$@\"\n",
    );

    for callback in ["_preview", "_open"] {
        let invoke = |field: &str| {
            let out = Command::new(rgi_bin())
                .args([callback, file.to_str().unwrap(), field])
                .env("PATH", dir.path())
                .env("RGI_EDITOR", "delta")
                .output()
                .unwrap();
            assert!(out.status.success());
            out.stdout
        };
        let without_line = invoke("");
        assert_ne!(invoke("2"), without_line);
        for field in ["some match", "2-3", "0"] {
            assert_eq!(invoke(field), without_line, "{callback} {field}");
        }
    }
}

#[test]
fn abbrev_home_subcommand_preserves_osc8_hyperlinks() {
    let esc = "\x1b";
    let url =
        format!("{esc}]8;;http://wormhole:7117/file//Users/dan/p/f.md:9?land-in=editor{esc}\\");
    let visible = format!("{esc}[31m/Users/dan/p/f.md{esc}[0m");
    let line = format!("{url}{visible}:{esc}[32m9{esc}[0m:hit\n");

    let mut child = Command::new(rgi_bin())
        .arg("_abbrev-home")
        .env("HOME", "/Users/dan")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();

    child
        .stdin
        .take()
        .unwrap()
        .write_all(line.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());

    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(stdout.contains(&format!("{esc}[31m~/p/f.md{esc}[0m")));
    assert!(stdout.contains("file//Users/dan/p/f.md:9?land-in=editor"));
}

#[test]
fn open_subcommand_expands_tilde_and_respects_editor_precedence() {
    let dir = tempfile::tempdir().unwrap();
    let test_file = dir.path().join("test.py");
    fs::write(&test_file, "# line 1\n# line 2\n").unwrap();

    // Tilde expansion with RGI_EDITOR=echo
    let out = Command::new(rgi_bin())
        .args(["_open", "~/some/file.py", "7"])
        .env("HOME", "/Users/testuser")
        .env("RGI_EDITOR", "echo")
        .output()
        .unwrap();
    assert!(out.status.success());
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("/Users/testuser/some/file.py"),
        "stdout: {stdout}"
    );
    assert!(!stdout.contains("~/some/file.py"), "stdout: {stdout}");

    // 3rd arg overrides RGI_EDITOR
    let out = Command::new(rgi_bin())
        .args(["_open", test_file.to_str().unwrap(), "2", "echo"])
        .env("RGI_EDITOR", "no-such-editor-xyz")
        .output()
        .unwrap();
    assert!(out.status.success());
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("+2"), "stdout: {stdout}");

    // Absolute executable path for RGI_EDITOR
    let custom_ed = dir.path().join("my-editor");
    write_executable(
        &custom_ed,
        "#!/bin/bash\nprintf 'CUSTOM:%s:%s\\n' \"$1\" \"$2\"\n",
    );
    let out = Command::new(rgi_bin())
        .args(["_open", test_file.to_str().unwrap(), "15"])
        .env("RGI_EDITOR", &custom_ed)
        .output()
        .unwrap();
    assert!(out.status.success());
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("CUSTOM:"), "stdout: {stdout}");
    assert!(stdout.contains(":15"), "stdout: {stdout}");

    // Unknown editor fails with clear message
    let out = Command::new(rgi_bin())
        .args(["_open", test_file.to_str().unwrap(), "2"])
        .env("RGI_EDITOR", "definitely-not-an-editor-12345")
        .output()
        .unwrap();
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("Unknown editor"), "stderr: {stderr}");

    // Default editor is delta file view (`delta tui --line <line> <file>`)
    let fake_bin = dir.path().join("delta-bin");
    fs::create_dir(&fake_bin).unwrap();
    let mock_delta = fake_bin.join("delta");
    write_executable(&mock_delta, "#!/bin/bash\nprintf 'DELTA:%s\\n' \"$*\"\n");
    let path_env = format!(
        "{}:{}",
        fake_bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let out = Command::new(rgi_bin())
        .args(["_open", test_file.to_str().unwrap(), "7"])
        .env("PATH", &path_env)
        .env_remove("RGI_EDITOR")
        .env_remove("EDITOR")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("DELTA:tui --line 7 "), "stdout: {stdout}");
    assert!(stdout.contains("test.py"), "stdout: {stdout}");
}

#[test]
fn toggle_pinned_subcommand_roundtrip() {
    let dir = tempfile::tempdir().unwrap();
    let state = dir.path().join("rgi.state");
    fs::write(&state, "pinned|--smart-case -g '*.rs'").unwrap();

    let out1 = Command::new(rgi_bin())
        .arg("_toggle-pinned")
        .env("RGI_STATE_FILE", &state)
        .env("FZF_QUERY", "rg TODO src")
        .output()
        .unwrap();
    assert!(out1.status.success());
    assert_eq!(
        String::from_utf8_lossy(&out1.stdout).trim(),
        "change-footer()+change-query(rg --smart-case -g '*.rs' TODO src)"
    );
    assert_eq!(
        fs::read_to_string(&state).unwrap(),
        "inline|--smart-case -g '*.rs'"
    );

    let out2 = Command::new(rgi_bin())
        .arg("_toggle-pinned")
        .env("RGI_STATE_FILE", &state)
        .env("FZF_QUERY", "rg --smart-case -g '*.rs' TODO src")
        .output()
        .unwrap();
    assert!(out2.status.success());
    assert_eq!(
        String::from_utf8_lossy(&out2.stdout).trim(),
        "change-footer(--smart-case -g '*.rs')+change-query(rg TODO src)"
    );
    assert_eq!(
        fs::read_to_string(&state).unwrap(),
        "pinned|--smart-case -g '*.rs'"
    );
}

#[test]
fn vscode_open_subcommand_posts_exact_json_boolean_focus() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();

    let server = thread::spawn(move || {
        let mut received = Vec::new();
        for _ in 0..2 {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut content_length = 0usize;
            let mut line = String::new();
            loop {
                line.clear();
                let n = reader.read_line(&mut line).unwrap();
                if n == 0 || line == "\r\n" {
                    break;
                }
                if let Some(rest) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    content_length = rest.trim().parse().unwrap();
                }
            }
            let mut body = vec![0u8; content_length];
            reader.read_exact(&mut body).unwrap();
            let val: serde_json::Value = serde_json::from_slice(&body).unwrap();
            received.push(val);
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n");
        }
        received
    });

    let dir = tempfile::tempdir().unwrap();
    let test_file = dir.path().join("test.txt");
    fs::write(&test_file, "Line 1\nLine 2\n").unwrap();
    let expected_path = test_file.to_str().unwrap();

    for focus_arg in ["0", "1"] {
        let out = Command::new(rgi_bin())
            .args(["_vscode-open", expected_path, "2", focus_arg])
            .env("RGI_VSCODE_PORT", port.to_string())
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "_vscode-open failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    let payloads = server.join().unwrap();
    assert_eq!(payloads.len(), 2);
    assert_eq!(payloads[0]["file"], expected_path);
    assert_eq!(payloads[0]["line"], 2);
    assert_eq!(payloads[0]["focus"], serde_json::Value::Bool(false));
    assert_eq!(payloads[1]["file"], expected_path);
    assert_eq!(payloads[1]["line"], 2);
    assert_eq!(payloads[1]["focus"], serde_json::Value::Bool(true));
}

#[test]
fn copy_subcommand_echoes_to_stderr_and_pipes_to_clipboard() {
    let dir = tempfile::tempdir().unwrap();
    let clip_out = dir.path().join("clipboard.txt");
    let mock_pbcopy = dir.path().join("pbcopy");
    write_executable(
        &mock_pbcopy,
        &format!(
            "#!/bin/bash\ncat > {}\n",
            shell_words::quote(&clip_out.to_string_lossy())
        ),
    );

    let cmd = "rg -il 'conflict policy' .";
    let out = Command::new(rgi_bin())
        .args(["_copy", cmd])
        .env("PATH", format!("{}:/bin:/usr/bin", dir.path().display()))
        .output()
        .unwrap();
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains(cmd));
    assert_eq!(fs::read_to_string(&clip_out).unwrap(), cmd);

    // Without any clipboard tool on PATH, still echoes command and returns error
    let empty_dir = tempfile::tempdir().unwrap();
    let out = Command::new(rgi_bin())
        .args(["_copy", cmd])
        .env("PATH", empty_dir.path())
        .output()
        .unwrap();
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains(cmd));
    assert!(stderr.to_lowercase().contains("clipboard"));
}

#[test]
fn rg_replace_subcommand_cli_and_stdin_modes() {
    if rgi::find_executable("rg").is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("a.txt");
    let sub = dir.path().join("sub");
    fs::create_dir_all(&sub).unwrap();
    let b = sub.join("b.txt");
    let untouched = dir.path().join("c.py");

    fs::write(&a, "é foo ü foo\r\n").unwrap();
    fs::write(&b, "x foo").unwrap();
    fs::write(&untouched, "foo\n").unwrap();

    // CLI mode with -g filter and literal $1
    let out = Command::new(rgi_bin())
        .args(["_rg-replace", "foo", "bär $1", "-g", "*.txt"])
        .current_dir(dir.path())
        .env("RIPGREP_CONFIG_PATH", "")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(fs::read_to_string(&a).unwrap(), "é bär $1 ü bär $1\r\n");
    assert_eq!(fs::read_to_string(&b).unwrap(), "x bär $1");
    assert_eq!(fs::read_to_string(&untouched).unwrap(), "foo\n");

    // Stdin JSON mode with capture groups
    let cap_file = dir.path().join("cap.txt");
    fs::write(&cap_file, "get_foo get_bar\n").unwrap();
    let rg_json = Command::new("rg")
        .args(["--json", "-r", "fetch_$1", r"get_(\w+)", "cap.txt"])
        .current_dir(dir.path())
        .env("RIPGREP_CONFIG_PATH", "")
        .output()
        .unwrap();
    let mut child = Command::new(rgi_bin())
        .arg("_rg-replace")
        .current_dir(dir.path())
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(&rg_json.stdout)
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    assert_eq!(
        fs::read_to_string(&cap_file).unwrap(),
        "fetch_foo fetch_bar\n"
    );

    // Stdin JSON without -r is an error
    let rg_no_r = Command::new("rg")
        .args(["--json", "fetch_foo", "cap.txt"])
        .current_dir(dir.path())
        .env("RIPGREP_CONFIG_PATH", "")
        .output()
        .unwrap();
    let mut child = Command::new(rgi_bin())
        .arg("_rg-replace")
        .current_dir(dir.path())
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(&rg_no_r.stdout)
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("-r"));
}

#[test]
fn replace_interactive_subcommand_cancels_on_empty_and_applies_on_input() {
    if rgi::find_executable("rg").is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("a.txt");
    fs::write(&a, "foo x foo\n").unwrap();

    // Empty input cancels
    let mut child = Command::new(rgi_bin())
        .args(["_replace", "rg --json foo ."])
        .current_dir(dir.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(b"\n").unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    assert_eq!(fs::read_to_string(&a).unwrap(), "foo x foo\n");

    // Non-empty input replaces all matches literally
    let mut child = Command::new(rgi_bin())
        .args(["_replace", "rg --json foo ."])
        .current_dir(dir.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(b"bar\n").unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(fs::read_to_string(&a).unwrap(), "bar x bar\n");
}

#[test]
fn switch_mode_subcommand_validates_args() {
    let out = Command::new(rgi_bin())
        .args(["_switch-mode", "invalid", "TODO"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("Invalid mode"));
}

#[test]
fn missing_fzf_or_rg_produces_clear_error() {
    let empty_dir = tempfile::tempdir().unwrap();
    let out = Command::new(rgi_bin())
        .env("PATH", empty_dir.path())
        .output()
        .unwrap();
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("fzf") || stderr.contains("rg"),
        "expected clear missing-dependency error, got: {stderr}"
    );
}
