//! `_preview`: render file previews using `delta cat`.

use std::path::Path;
use std::process::Command;

use crate::{expand_tilde, Host};

pub fn run(args: &[String], host: &Host) -> Result<i32, Box<dyn std::error::Error>> {
    let raw_file = args.first().map(String::as_str).unwrap_or("");
    let line = args.get(1).map(String::as_str).unwrap_or("");

    let file = expand_tilde(raw_file);
    let is_markdown = is_markdown_path(&file);
    let preview_raw = !std::env::var("RGI_PREVIEW_RAW")
        .unwrap_or_default()
        .is_empty();

    let mut cmd = Command::new(&host.delta_exe);

    if is_markdown && !preview_raw {
        cmd.env("DELTA_FEATURES", "+render-markdown").args([
            "--paging=never",
            "cat",
            "--color=always",
            &file,
        ]);
    } else {
        cmd.env("DELTA_FEATURES", "+-render-markdown").args([
            "--paging=never",
            "--width=999",
            "--line-numbers",
            "cat",
            "--color=always",
        ]);
        if !line.is_empty() {
            cmd.args(["-H", line]);
        }
        cmd.arg(&file);
    }

    let status = cmd.status()?;
    Ok(status.code().unwrap_or(1))
}

fn is_markdown_path(path: &str) -> bool {
    let ext = Path::new(path).extension().and_then(|e| e.to_str());
    matches!(ext, Some("md" | "markdown"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_markdown_extensions() {
        assert!(is_markdown_path("README.md"));
        assert!(is_markdown_path("/a/b/notes.markdown"));
        assert!(!is_markdown_path("main.rs"));
        assert!(!is_markdown_path("README"));
    }
}
