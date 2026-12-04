//! `_toggle-pinned`: toggle between inline and pinned options modes in fzf.

use std::fs;
use std::path::PathBuf;

const VALUE_OPTIONS: &[&str] = &[
    "-g",
    "--glob",
    "-t",
    "--type",
    "-e",
    "--regexp",
    "-f",
    "--file",
    "-A",
    "--after-context",
    "-B",
    "--before-context",
    "-C",
    "--context",
    "-m",
    "--max-count",
    "-M",
    "--max-columns",
    "--max-depth",
    "--type-add",
    "--type-clear",
    "--ignore-file",
    "--path-separator",
    "-r",
    "--replace",
    "--field-match-separator",
];

pub fn run() -> Result<i32, Box<dyn std::error::Error>> {
    let state_file = get_state_file();
    let query = std::env::var("FZF_QUERY").unwrap_or_default();
    let output = toggle_with_state_file(&state_file, &query)?;
    println!("{output}");
    Ok(0)
}

pub fn toggle_with_state_file(
    state_file: &PathBuf,
    query: &str,
) -> Result<String, Box<dyn std::error::Error>> {
    let (mode, mut pinned_opts) = read_state(state_file);

    let (new_footer, new_query, new_mode) = if mode == "pinned" {
        let (footer, q) = inject_to_inline(&pinned_opts, query);
        (footer, q, "inline")
    } else {
        let (footer, q) = eject_to_pinned(query);
        pinned_opts = footer.clone();
        (footer, q, "pinned")
    };

    write_state(state_file, new_mode, &pinned_opts)?;

    let footer_action = format!("change-footer({new_footer})");
    let query_action = format!("change-query({new_query})");
    Ok(format!("{footer_action}+{query_action}"))
}

fn get_state_file() -> PathBuf {
    if let Ok(path) = std::env::var("RGI_STATE_FILE") {
        if !path.is_empty() {
            return PathBuf::from(path);
        }
    }
    #[cfg(unix)]
    let pid = std::os::unix::process::parent_id();
    #[cfg(not(unix))]
    let pid = std::process::id();
    std::env::temp_dir().join(format!("rgi-pinned-{pid}.state"))
}

pub fn read_state(state_file: &PathBuf) -> (String, String) {
    if let Ok(content) = fs::read_to_string(state_file) {
        let trimmed = content.trim();
        if let Some((mode, pinned)) = trimmed.split_once('|') {
            return (mode.to_string(), pinned.to_string());
        }
    }
    ("inline".to_string(), String::new())
}

pub fn write_state(
    state_file: &PathBuf,
    mode: &str,
    pinned_opts: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    fs::write(state_file, format!("{mode}|{pinned_opts}"))?;
    Ok(())
}

pub fn parse_options_and_rest(cmd: &str) -> (String, String, String) {
    let stripped = cmd
        .strip_prefix("rg ")
        .or_else(|| cmd.strip_prefix("rg"))
        .unwrap_or(cmd)
        .trim();

    if stripped.is_empty() {
        return (String::new(), String::new(), ".".to_string());
    }

    let tokens: Vec<String> = shell_words::split(stripped)
        .unwrap_or_else(|_| stripped.split_whitespace().map(String::from).collect());

    let mut options: Vec<String> = Vec::new();
    let mut pattern = String::new();
    let mut paths: Vec<String> = Vec::new();

    let mut i = 0;
    while i < tokens.len() {
        let token = &tokens[i];
        if token.starts_with('-') {
            if token.contains(' ') {
                options.push(shell_words::quote(token).into_owned());
            } else {
                options.push(token.clone());
            }

            if token.contains('=') {
                i += 1;
                continue;
            }

            let base_opt = token.split('=').next().unwrap_or(token);
            if VALUE_OPTIONS.contains(&base_opt) && i + 1 < tokens.len() {
                let val = &tokens[i + 1];
                if val.chars().any(|c| " '\"*?[]{}".contains(c)) {
                    options.push(shell_words::quote(val).into_owned());
                } else {
                    options.push(val.clone());
                }
                i += 1;
            }
            i += 1;
        } else if pattern.is_empty() {
            pattern = token.clone();
            i += 1;
        } else {
            paths.push(token.clone());
            i += 1;
        }
    }

    let options_str = options.join(" ");
    let paths_str = if paths.is_empty() {
        ".".to_string()
    } else {
        paths.join(" ")
    };

    (options_str, pattern, paths_str)
}

pub fn inject_to_inline(pinned_opts: &str, query: &str) -> (String, String) {
    let rest = query
        .strip_prefix("rg ")
        .or_else(|| query.strip_prefix("rg"))
        .unwrap_or(query)
        .trim();

    let raw = if !pinned_opts.trim().is_empty() {
        format!("rg {} {rest}", pinned_opts.trim())
    } else {
        format!("rg {rest}")
    };

    let new_query = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    (String::new(), new_query)
}

pub fn eject_to_pinned(query: &str) -> (String, String) {
    let (options_str, pattern, paths_str) = parse_options_and_rest(query);

    let mut new_query = if !pattern.is_empty() {
        let pat = if needs_quoting(&pattern) {
            shell_words::quote(&pattern).into_owned()
        } else {
            pattern
        };
        format!("rg {pat} {paths_str}")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    } else {
        let collapsed = format!("rg {paths_str}")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        collapsed.replacen("rg ", "rg  ", 1)
    };

    if new_query == "rg" {
        new_query = "rg  .".to_string();
    }

    (options_str, new_query)
}

fn needs_quoting(s: &str) -> bool {
    s.chars().any(|c| " '\"*?[]{}|&;<>()$`\\!".contains(c))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inject_to_inline_moves_pinned_into_query() {
        let (footer, query) = inject_to_inline("--smart-case --hidden", "rg test .");
        assert_eq!(footer, "");
        assert_eq!(query, "rg --smart-case --hidden test .");
    }

    #[test]
    fn eject_to_pinned_extracts_options() {
        let (footer, query) = eject_to_pinned("rg --smart-case --hidden test .");
        assert_eq!(footer, "--smart-case --hidden");
        assert_eq!(query, "rg test .");
    }

    #[test]
    fn eject_handles_glob_option() {
        let (footer, query) = eject_to_pinned("rg --smart-case -g '*.py' test src/");
        assert!(footer.contains("--smart-case"));
        assert!(footer.contains("-g"));
        assert!(footer.contains("'*.py'"));
        assert_eq!(query, "rg test src/");
    }

    #[test]
    fn roundtrip_inject_and_eject() {
        let (_, inline) = inject_to_inline("--smart-case --hidden", "rg test .");
        assert_eq!(inline, "rg --smart-case --hidden test .");
        let (footer, query) = eject_to_pinned(&inline);
        assert_eq!(footer, "--smart-case --hidden");
        assert_eq!(query, "rg test .");
    }

    #[test]
    fn state_file_toggle_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path().join("state");
        write_state(&state, "pinned", "-i").unwrap();

        let actions1 = toggle_with_state_file(&state, "rg foo .").unwrap();
        assert_eq!(actions1, "change-footer()+change-query(rg -i foo .)");
        assert_eq!(read_state(&state), ("inline".into(), "-i".into()));

        let actions2 = toggle_with_state_file(&state, "rg -i foo .").unwrap();
        assert_eq!(actions2, "change-footer(-i)+change-query(rg foo .)");
        assert_eq!(read_state(&state), ("pinned".into(), "-i".into()));
    }
}
