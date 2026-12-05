//! `_copy`: echo the command to stderr and copy it to the system clipboard.

use std::io::Write;
use std::process::{Command, Stdio};

use crate::find_executable;

const CLIPBOARD_TOOLS: &[(&str, &[&str])] = &[
    ("pbcopy", &[]),
    ("xclip", &["-selection", "clipboard"]),
    ("xsel", &["--clipboard", "--input"]),
    ("wl-copy", &[]),
];

pub fn run(args: &[String]) -> Result<i32, Box<dyn std::error::Error>> {
    let command = args.first().map(String::as_str).unwrap_or("");

    // Always echo the command so it lands in terminal scrollback on exit.
    eprintln!("{command}");

    let Some((tool, tool_args)) = CLIPBOARD_TOOLS
        .iter()
        .find(|(name, _)| find_executable(name).is_some())
    else {
        eprintln!("rgi: no clipboard tool found (install pbcopy, xclip, xsel, or wl-copy)");
        return Ok(1);
    };

    let mut child = Command::new(tool)
        .args(*tool_args)
        .stdin(Stdio::piped())
        .spawn()?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(command.as_bytes())?;
    }

    let status = child.wait()?;
    Ok(status.code().unwrap_or(1))
}
