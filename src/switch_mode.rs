//! `_switch-mode`: switch between `pattern` and `command` modes by parsing the
//! current query and re-execing the host binary.

use std::process::Command;

use crate::Host;

const VALUE_OPTIONS: &[&str] = &[
    "-g", "--glob", "-t", "--type", "-e", "--regexp", "-f", "--file",
];

/// Parse an `rg` command string into `(pattern, options, paths)`.
///
/// Supports both legacy `--json` format and standard `rg [options] pattern [paths]`.
/// Strips implicit `--json` from the returned options.
pub fn parse_rg_command(cmd: &str) -> (String, String, String) {
    let (raw_options, after_json) = if let Some(json_pos) = find_flag_with_space(cmd, "--json") {
        let options_part = if let Some(rg_end) = find_word_rg(cmd) {
            if rg_end <= json_pos {
                cmd[rg_end..json_pos].trim().to_string()
            } else {
                String::new()
            }
        } else {
            String::new()
        };
        let after = cmd[json_pos + "--json".len()..].trim().to_string();
        (options_part, after)
    } else {
        let Some(rg_end) = find_word_rg(cmd) else {
            return (cmd.trim().to_string(), String::new(), ".".to_string());
        };
        let after_rg = cmd[rg_end..].trim();
        let tokens: Vec<String> = shell_words::split(after_rg)
            .unwrap_or_else(|_| after_rg.split_whitespace().map(String::from).collect());

        let mut options = Vec::new();
        let mut pattern = String::new();
        let mut paths = Vec::new();

        let mut i = 0;
        while i < tokens.len() {
            let token = &tokens[i];
            if token.starts_with('-') {
                options.push(token.clone());
                if VALUE_OPTIONS.contains(&token.as_str()) && i + 1 < tokens.len() {
                    options.push(tokens[i + 1].clone());
                    i += 1;
                }
            } else if pattern.is_empty() {
                pattern = token.clone();
            } else {
                paths.push(token.clone());
            }
            i += 1;
        }

        let options_part = options.join(" ");
        let after = if paths.is_empty() {
            pattern
        } else {
            format!("{pattern} {}", paths.join(" "))
        };
        (options_part, after)
    };

    // Strip implicit `--json` from options_part
    let options_part = raw_options
        .split_whitespace()
        .filter(|t| *t != "--json")
        .collect::<Vec<_>>()
        .join(" ");

    let (pattern, after_pattern) = if let Some(rest) = after_json.strip_prefix('"') {
        if let Some(end) = rest.find('"') {
            (rest[..end].to_string(), rest[end + 1..].trim().to_string())
        } else {
            (after_json.trim_matches('"').to_string(), String::new())
        }
    } else if let Some(rest) = after_json.strip_prefix('\'') {
        if let Some(end) = rest.find('\'') {
            (rest[..end].to_string(), rest[end + 1..].trim().to_string())
        } else {
            (after_json.trim_matches('\'').to_string(), String::new())
        }
    } else {
        let mut parts = after_json.splitn(2, char::is_whitespace);
        let pat = parts.next().unwrap_or("").to_string();
        let rest = parts.next().unwrap_or("").trim().to_string();
        (pat, rest)
    };

    let paths = if after_pattern.is_empty() {
        ".".to_string()
    } else {
        after_pattern
    };

    (pattern, options_part, paths)
}

fn find_word_rg(cmd: &str) -> Option<usize> {
    let bytes = cmd.as_bytes();
    let mut i = 0;
    while i + 2 < bytes.len() {
        let at_word_start = i == 0 || !bytes[i - 1].is_ascii_alphanumeric() && bytes[i - 1] != b'_';
        if at_word_start && &bytes[i..i + 2] == b"rg" && bytes[i + 2].is_ascii_whitespace() {
            let mut end = i + 2;
            while end < bytes.len() && bytes[end].is_ascii_whitespace() {
                end += 1;
            }
            return Some(end);
        }
        i += 1;
    }
    None
}

fn find_flag_with_space(cmd: &str, flag: &str) -> Option<usize> {
    let mut start = 0;
    while let Some(rel) = cmd[start..].find(flag) {
        let pos = start + rel;
        let after = pos + flag.len();
        if after < cmd.len() && cmd.as_bytes()[after].is_ascii_whitespace() {
            return Some(pos);
        }
        start = after;
    }
    None
}

/// Build the argv (excluding the host callback prefix) for switching modes.
pub fn build_switch_args(
    target_mode: &str,
    query: &str,
    rg_opts: &str,
    paths: &[String],
) -> Result<Vec<String>, String> {
    match target_mode {
        "pattern" => {
            let (pattern, options, parsed_paths) = parse_rg_command(query);
            let effective_paths: Vec<String> = if !parsed_paths.is_empty() && parsed_paths != "." {
                parsed_paths.split_whitespace().map(String::from).collect()
            } else if paths.is_empty() || paths == ["."] {
                vec![".".to_string()]
            } else {
                paths.to_vec()
            };

            let mut args = Vec::new();
            if !rg_opts.is_empty() {
                args.extend(
                    shell_words::split(rg_opts)
                        .unwrap_or_else(|_| rg_opts.split_whitespace().map(String::from).collect()),
                );
            }
            if !options.is_empty() {
                args.extend(
                    shell_words::split(&options)
                        .unwrap_or_else(|_| options.split_whitespace().map(String::from).collect()),
                );
            }
            args.push("--rgi-pattern-mode".to_string());
            args.push(pattern);
            args.extend(effective_paths);
            Ok(args)
        }
        "command" => {
            let mut args = Vec::new();
            if !rg_opts.is_empty() {
                args.extend(
                    shell_words::split(rg_opts)
                        .unwrap_or_else(|_| rg_opts.split_whitespace().map(String::from).collect()),
                );
            }
            args.push("--rgi-command-mode".to_string());
            args.push(query.to_string());
            if paths.is_empty() {
                args.push(".".to_string());
            } else {
                args.extend(paths.iter().cloned());
            }
            Ok(args)
        }
        other => Err(format!(
            "Error: Invalid mode '{other}'. Use 'pattern' or 'command'."
        )),
    }
}

pub fn run(args: &[String], host: &Host) -> Result<i32, Box<dyn std::error::Error>> {
    if args.len() < 2 {
        eprintln!("Usage: _switch-mode <target-mode> <query> [rg-opts] [paths...]");
        return Ok(1);
    }

    let target_mode = &args[0];
    let query = &args[1];
    let remaining = &args[2..];

    let mut rg_opts = Vec::new();
    let mut paths = Vec::new();

    let mut i = 0;
    while i < remaining.len() {
        let arg = &remaining[i];
        if arg.starts_with('-') {
            rg_opts.push(arg.clone());
            if i + 1 < remaining.len() && !remaining[i + 1].starts_with('-') {
                rg_opts.push(remaining[i + 1].clone());
                i += 1;
            }
        } else {
            paths.extend(remaining[i..].iter().cloned());
            break;
        }
        i += 1;
    }

    if paths.is_empty() {
        paths.push(".".to_string());
    }

    let new_args = match build_switch_args(target_mode, query, &rg_opts.join(" "), &paths) {
        Ok(a) => a,
        Err(msg) => {
            eprintln!("{msg}");
            return Ok(1);
        }
    };

    // Terminate parent fzf process
    #[cfg(unix)]
    {
        let ppid = std::os::unix::process::parent_id();
        let _ = Command::new("kill")
            .args(["-TERM", &ppid.to_string()])
            .status();
    }

    let Some((exe, prefix_args)) = host.callback_argv.split_first() else {
        return Err("Host::callback_argv is empty".into());
    };

    let mut cmd = Command::new(exe);
    cmd.args(prefix_args);
    cmd.args(&new_args);

    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let err = cmd.exec();
        Err(err.into())
    }
    #[cfg(not(unix))]
    {
        let status = cmd.status()?;
        Ok(status.code().unwrap_or(1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_standard_rg_command() {
        let (pattern, opts, paths) = parse_rg_command("rg -i -g '*.rs' TODO src tests");
        assert_eq!(pattern, "TODO");
        assert_eq!(opts, "-i -g *.rs");
        assert_eq!(paths, "src tests");
    }

    #[test]
    fn parses_legacy_json_rg_command() {
        let (pattern, opts, paths) = parse_rg_command("rg -i --json 'hello world' src");
        assert_eq!(pattern, "hello world");
        assert_eq!(opts, "-i");
        assert_eq!(paths, "src");
    }

    #[test]
    fn builds_pattern_mode_switch_args() {
        let args = build_switch_args("pattern", "rg -i TODO src", "", &[".".into()]).unwrap();
        assert_eq!(args, vec!["-i", "--rgi-pattern-mode", "TODO", "src"]);
    }

    #[test]
    fn builds_command_mode_switch_args() {
        let args = build_switch_args("command", "TODO", "-i", &["src".into()]).unwrap();
        assert_eq!(args, vec!["-i", "--rgi-command-mode", "TODO", "src"]);
    }

    #[test]
    fn rejects_invalid_mode() {
        assert!(build_switch_args("bogus", "TODO", "", &[]).is_err());
    }
}
