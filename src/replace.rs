//! `_replace` and `_rg-replace`: apply ripgrep replacements across files atomically.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, IsTerminal, Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};

use serde::Deserialize;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Edit {
    pub start: usize,
    pub end: usize,
    pub matched: Vec<u8>,
    pub replacement: Vec<u8>,
}

#[derive(Deserialize)]
struct RgMessage {
    #[serde(rename = "type")]
    kind: String,
    data: Option<serde_json::Value>,
}

#[derive(Deserialize)]
struct MatchData {
    path: TextOrBytes,
    absolute_offset: usize,
    submatches: Vec<Submatch>,
}

#[derive(Deserialize)]
struct Submatch {
    start: usize,
    end: usize,
    #[serde(rename = "match")]
    matched: TextOrBytes,
    replacement: Option<TextOrBytes>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum TextOrBytes {
    Text { text: String },
    Bytes { bytes: String },
}

impl TextOrBytes {
    fn into_bytes(self) -> Result<Vec<u8>, String> {
        match self {
            TextOrBytes::Text { text } => Ok(text.into_bytes()),
            TextOrBytes::Bytes { bytes } => decode_base64(&bytes),
        }
    }
}

/// Interactive `_replace <rg-cmd>`: prompts for a replacement string and applies it
/// to every match of `<rg-cmd>` (which must output `rg --json`). Empty input cancels.
pub fn run_interactive(args: &[String]) -> Result<i32, Box<dyn std::error::Error>> {
    let Some(cmd) = args.first() else {
        eprintln!("Usage: _replace <rg-cmd>");
        return Ok(1);
    };

    print!("Replace with: ");
    io::stdout().flush()?;

    let mut replacement = String::new();
    let n = io::stdin().read_line(&mut replacement)?;
    if n == 0 {
        return Ok(0);
    }
    let replacement = replacement.trim_end_matches(&['\r', '\n'][..]);
    if replacement.is_empty() {
        return Ok(0);
    }

    let literal = replacement.replace('$', "$$");
    let quoted_literal = shell_words::quote(&literal);
    let shell_cmd = format!("{cmd} -r {quoted_literal}");

    let output = Command::new("bash")
        .args(["-c", &shell_cmd])
        .env("RIPGREP_CONFIG_PATH", "")
        .stdout(Stdio::piped())
        .output()?;

    let stdout = String::from_utf8_lossy(&output.stdout);
    match apply_rg_json(&stdout) {
        Ok((n_matches, n_files)) => {
            eprintln!("rg-replace: {n_matches} replacements in {n_files} files");
            Ok(0)
        }
        Err(msg) => {
            eprintln!("{msg}");
            Ok(1)
        }
    }
}

/// CLI `_rg-replace [PATTERN REPLACEMENT [RG_ARGS...]]` or stdin pipe mode.
pub fn run_rg_replace(args: &[String]) -> Result<i32, Box<dyn std::error::Error>> {
    if args.is_empty() && !io::stdin().is_terminal() {
        let mut input = String::new();
        io::stdin().read_to_string(&mut input)?;
        return match apply_rg_json(&input) {
            Ok((n_matches, n_files)) => {
                eprintln!("rg-replace: {n_matches} replacements in {n_files} files");
                Ok(0)
            }
            Err(msg) => {
                eprintln!("{msg}");
                Ok(1)
            }
        };
    }

    if args.len() >= 2 {
        let pattern = &args[0];
        let replacement = &args[1];
        let rg_args = &args[2..];
        let literal = replacement.replace('$', "$$");

        let mut cmd = Command::new("rg");
        cmd.args(["--json", "-r", &literal]);
        cmd.args(rg_args);
        cmd.args(["-e", pattern]);
        let output = cmd.stdout(Stdio::piped()).output()?;

        if output.status.code() == Some(2) {
            return Ok(2);
        }

        let stdout = String::from_utf8_lossy(&output.stdout);
        return match apply_rg_json(&stdout) {
            Ok((n_matches, n_files)) => {
                eprintln!("rg-replace: {n_matches} replacements in {n_files} files");
                Ok(0)
            }
            Err(msg) => {
                eprintln!("{msg}");
                Ok(1)
            }
        };
    }

    eprintln!(
        "Usage:\n  rg-replace PATTERN REPLACEMENT [RG_ARGS...]\n  rg --json -r REPLACEMENT [RG_ARGS...] | rg-replace"
    );
    Ok(1)
}

/// Parse `rg --json` output into per-file edits.
pub fn parse_rg_json(rg_json: &str) -> Result<BTreeMap<PathBuf, Vec<Edit>>, String> {
    let mut edits: BTreeMap<PathBuf, Vec<Edit>> = BTreeMap::new();

    for line in rg_json.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let msg: RgMessage =
            serde_json::from_str(trimmed).map_err(|e| format!("rg-replace: invalid JSON: {e}"))?;
        if msg.kind != "match" {
            continue;
        }
        let data_val = msg
            .data
            .ok_or_else(|| "rg-replace: missing data field in match".to_string())?;
        let data: MatchData = serde_json::from_value(data_val)
            .map_err(|e| format!("rg-replace: invalid match data: {e}"))?;

        let path_bytes = data.path.into_bytes()?;
        let path = bytes_to_pathbuf(&path_bytes);
        let offset = data.absolute_offset;

        for submatch in data.submatches {
            let Some(rep) = submatch.replacement else {
                return Err(
                    "rg-replace: rg output contains no replacements; run rg with -r".to_string(),
                );
            };
            edits.entry(path.clone()).or_default().push(Edit {
                start: offset + submatch.start,
                end: offset + submatch.end,
                matched: submatch.matched.into_bytes()?,
                replacement: rep.into_bytes()?,
            });
        }
    }

    Ok(edits)
}

/// Apply edits to a single file's content, verifying each matched byte slice.
pub fn apply_edits_to_file(path: &PathBuf, edits: &[Edit]) -> Result<Vec<u8>, String> {
    let mut content = fs::read(path)
        .map_err(|e| format!("rg-replace: failed to read {}: {e}", path.display()))?;

    let unique_sorted: BTreeSet<&Edit> = edits.iter().collect();
    for edit in unique_sorted.into_iter().rev() {
        if edit.end > content.len() || content[edit.start..edit.end] != edit.matched[..] {
            return Err(format!(
                "rg-replace: {} changed since rg ran; nothing written",
                path.display()
            ));
        }
        content.splice(edit.start..edit.end, edit.replacement.iter().copied());
    }

    Ok(content)
}

/// Parse `rg --json` and apply all replacements atomically across all matched files.
/// Returns `(total_replacements, num_files_modified)`.
pub fn apply_rg_json(rg_json: &str) -> Result<(usize, usize), String> {
    let edits = parse_rg_json(rg_json)?;

    // Compute every file's new content before writing any, so an error leaves all files unchanged.
    let mut new_contents = Vec::with_capacity(edits.len());
    for (path, file_edits) in &edits {
        let updated = apply_edits_to_file(path, file_edits)?;
        new_contents.push((path, updated));
    }

    for (path, content) in new_contents {
        fs::write(path, content)
            .map_err(|e| format!("rg-replace: failed to write {}: {e}", path.display()))?;
    }

    let n_matches: usize = edits.values().map(Vec::len).sum();
    Ok((n_matches, edits.len()))
}

#[cfg(unix)]
fn bytes_to_pathbuf(bytes: &[u8]) -> PathBuf {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    PathBuf::from(OsStr::from_bytes(bytes))
}

#[cfg(not(unix))]
fn bytes_to_pathbuf(bytes: &[u8]) -> PathBuf {
    PathBuf::from(String::from_utf8_lossy(bytes).into_owned())
}

fn decode_base64(input: &str) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut buf: u32 = 0;
    let mut bits: u32 = 0;

    for b in input.bytes() {
        let val = match b {
            b'A'..=b'Z' => (b - b'A') as u32,
            b'a'..=b'z' => (b - b'a' + 26) as u32,
            b'0'..=b'9' => (b - b'0' + 52) as u32,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            b' ' | b'\n' | b'\r' | b'\t' => continue,
            _ => return Err(format!("rg-replace: invalid base64 byte: {b}")),
        };
        buf = (buf << 6) | val;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xff) as u8);
        }
    }

    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_decodes_standard_inputs() {
        assert_eq!(decode_base64("").unwrap(), b"");
        assert_eq!(decode_base64("Zg==").unwrap(), b"f");
        assert_eq!(decode_base64("Zm8=").unwrap(), b"fo");
        assert_eq!(decode_base64("Zm9v").unwrap(), b"foo");
        assert_eq!(decode_base64("Zm9vYmFy").unwrap(), b"foobar");
    }

    #[test]
    fn applies_multiple_edits_on_same_line_and_preserves_crlf() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.txt");
        fs::write(&file, b"foo x foo\r\n").unwrap();

        let edits = vec![
            Edit {
                start: 0,
                end: 3,
                matched: b"foo".to_vec(),
                replacement: b"longer".to_vec(),
            },
            Edit {
                start: 6,
                end: 9,
                matched: b"foo".to_vec(),
                replacement: b"longer".to_vec(),
            },
        ];

        let updated = apply_edits_to_file(&file, &edits).unwrap();
        assert_eq!(updated, b"longer x longer\r\n");
    }

    #[test]
    fn stale_file_errors_without_writing() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.txt");
        fs::write(&file, b"xyz\n").unwrap();

        let edits = vec![Edit {
            start: 0,
            end: 3,
            matched: b"foo".to_vec(),
            replacement: b"bar".to_vec(),
        }];

        assert!(apply_edits_to_file(&file, &edits).is_err());
        assert_eq!(fs::read(&file).unwrap(), b"xyz\n");
    }
}
