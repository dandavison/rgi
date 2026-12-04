//! `_abbrev-home`: abbreviate `$HOME/` to `~/` in delta grep output while
//! leaving OSC8 hyperlink targets (`\x1b]8;;URL\x1b\\`) untouched.

use std::io::{self, BufRead, BufWriter, Write};

const OSC8_PREFIX: &[u8] = b"\x1b]8;;";
const ST: &[u8] = b"\x1b\\";

pub fn run() -> Result<i32, Box<dyn std::error::Error>> {
    let home = std::env::var("HOME").unwrap_or_default();
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut out = BufWriter::new(stdout.lock());
    let mut buf = Vec::new();
    let mut reader = stdin.lock();

    while reader.read_until(b'\n', &mut buf)? > 0 {
        if home.is_empty() {
            out.write_all(&buf)?;
        } else {
            let replaced = abbrev_home_bytes(&buf, home.as_bytes());
            out.write_all(&replaced)?;
        }
        buf.clear();
    }
    out.flush()?;
    Ok(0)
}

/// Replace occurrences of `<home>/` with `~/` in `input`, preserving OSC8
/// hyperlink sequences (`\x1b]8;;...\x1b\\`) verbatim.
pub fn abbrev_home_bytes(input: &[u8], home: &[u8]) -> Vec<u8> {
    if home.is_empty() {
        return input.to_vec();
    }
    let mut home_slash = Vec::with_capacity(home.len() + 1);
    home_slash.extend_from_slice(home);
    home_slash.push(b'/');

    let mut out = Vec::with_capacity(input.len());
    let mut i = 0;
    while i < input.len() {
        if input[i..].starts_with(OSC8_PREFIX) {
            let start = i;
            i += OSC8_PREFIX.len();
            // Advance until ESC (matching Perl's [^\e]*\e\\)
            while i < input.len() && input[i] != 0x1b {
                i += 1;
            }
            if input[i..].starts_with(ST) {
                i += ST.len();
                out.extend_from_slice(&input[start..i]);
                continue;
            }
            // Unterminated OSC8; emit prefix as-is and continue scanning after it
            out.extend_from_slice(&input[start..start + OSC8_PREFIX.len()]);
            i = start + OSC8_PREFIX.len();
            continue;
        }

        if input[i..].starts_with(&home_slash) {
            out.extend_from_slice(b"~/");
            i += home_slash.len();
        } else {
            out.push(input[i]);
            i += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn abbreviates_visible_path_and_preserves_osc8_hyperlink() {
        let esc = "\x1b";
        let url =
            format!("{esc}]8;;http://wormhole:7117/file//Users/dan/p/f.md:9?land-in=editor{esc}\\");
        let visible = format!("{esc}[31m/Users/dan/p/f.md{esc}[0m");
        let line = format!("{url}{visible}:{esc}[32m9{esc}[0m:hit\n");

        let result = String::from_utf8(abbrev_home_bytes(line.as_bytes(), b"/Users/dan")).unwrap();
        assert!(result.contains(&format!("{esc}[31m~/p/f.md{esc}[0m")));
        assert!(result.contains("file//Users/dan/p/f.md:9?land-in=editor"));
    }

    #[test]
    fn empty_home_is_noop() {
        let line = b"/Users/dan/foo.rs:1:hello\n";
        assert_eq!(abbrev_home_bytes(line, b""), line);
    }
}
