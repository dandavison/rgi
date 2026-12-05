//! Shell script templates for fzf bindings.
//!
//! All callbacks use `cb` (the shell-quoted `Host::callback_argv` prefix)
//! and `delta_cmd` (the shell-quoted `Host::delta_exe` with `--grep-output-type classic`),
//! so no `PATH` injection or external helper scripts are required.

pub fn oneline(script: &str) -> String {
    script.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Path prefix glob expansion.
/// Expands last word with glob if it does not exist as-is, filtering against
/// exclusion patterns from `$pinned_opts` and `$cmd`.
const GLOB_EXPAND: &str = r#"
    if [[ ! "$cmd" =~ [[:space:]]$ ]]; then
        last="${cmd##* }";
        if [[ "$last" != -* && ! -e "$last" && -n "$last" ]]; then
            shopt -s nullglob;
            matches=( ${last}* );
            shopt -u nullglob;
            if [[ ${#matches[@]} -gt 0 ]]; then
                all_opts="$pinned_opts $cmd";
                if echo "$all_opts" | grep -qE "'![^']*'"; then
                    filtered=();
                    for m in "${matches[@]}"; do
                        excluded=false;
                        while IFS= read -r pattern; do
                            if [[ -n "$pattern" && "$(basename "$m")" == $pattern ]]; then
                                excluded=true;
                                break;
                            fi;
                        done < <(echo "$all_opts" | grep -oE "'![^']*'" | sed "s/^'!//;s/'$//");
                        if [[ "$excluded" == false ]]; then
                            filtered+=("$m");
                        fi;
                    done;
                    matches=("${filtered[@]}");
                fi;
                if [[ ${#matches[@]} -gt 0 ]]; then
                    cmd="${cmd% *} ${matches[*]}";
                fi;
            fi;
        fi;
    fi;
"#;

/// Cursor positioning on startup (only if user hasn't typed).
pub const CURSOR_POSITION: &str = concat!(
    r#"[[ "$FZF_QUERY" == "rg " ]] && "#,
    r#"echo "change-query(rg  .)+backward-char+backward-char+unbind(result)" || "#,
    r#"echo "unbind(result)""#,
);

const TAB_COMPLETE: &str = r#"
    q="$FZF_QUERY";
    last="${q##* }";
    [[ "$last" == -* || -z "$last" ]] && { echo "$q"; exit; };
    IFS=$'\n' read -d '' -ra matches < <(compgen -f -- "$last" 2>/dev/null; printf '\0');
    if [[ ${#matches[@]} -eq 1 ]]; then
        m="${matches[0]}";
        [[ -d "$m" ]] && m="$m/";
        echo "${q% *} $m";
    elif [[ ${#matches[@]} -gt 1 ]]; then
        pfx="${matches[0]}";
        for m in "${matches[@]}"; do
            while [[ "${m:0:${#pfx}}" != "$pfx" && -n "$pfx" ]]; do
                pfx="${pfx:0:-1}";
            done;
        done;
        [[ "$pfx" != "$last" ]] && echo "${q% *} $pfx" || echo "$q";
    else
        echo "$q";
    fi
"#;

pub fn build_cmd(type_args: &str, implicit_opts: &str) -> String {
    let glob_expand = oneline(GLOB_EXPAND);
    format!(
        r#"
    state_file="$RGI_STATE_FILE";
    pinned_opts="";
    if [[ -f "$state_file" ]]; then
        state=$(cat "$state_file");
        mode="${{state%%|*}}";
        if [[ "$mode" == "pinned" ]]; then
            pinned_opts="${{state#*|}}";
        fi;
    fi;
    cmd="$FZF_QUERY";
    {glob_expand}
    if [[ "$cmd" =~ ^rg ]]; then
        cmd="${{cmd#rg}}";
        if [[ -n "$pinned_opts" ]]; then
            cmd="rg {type_args} $pinned_opts {implicit_opts}$cmd";
        else
            cmd="rg {type_args} {implicit_opts}$cmd";
        fi;
    fi;
"#
    )
}

pub fn build_reload_transform(
    type_args: &str,
    implicit_opts: &str,
    delta_cmd: &str,
    cb: &str,
) -> String {
    let cmd_script = build_cmd(type_args, implicit_opts);
    oneline(&format!(
        r#"
    {cmd_script}
    printf 'reload:RIPGREP_CONFIG_PATH= eval %q 2>/dev/null | {delta_cmd} | {cb} _abbrev-home' "$cmd"
"#
    ))
}

pub fn build_replace(type_args: &str, implicit_opts: &str, cb: &str) -> String {
    let cmd_script = build_cmd(type_args, implicit_opts);
    oneline(&format!(
        r#"
    {cmd_script}
    {cb} _replace "$cmd"
"#
    ))
}

pub fn build_start_reload_pinned(
    config_args: &str,
    type_args: &str,
    implicit_opts: &str,
    delta_cmd: &str,
    cb: &str,
) -> String {
    let glob_expand = oneline(GLOB_EXPAND);
    oneline(&format!(
        r#"
    pinned_opts="{config_args}";
    cmd={{q}};
    {glob_expand}
    if [[ "$cmd" =~ ^rg ]]; then
        cmd="${{cmd#rg}}";
        cmd="rg {type_args} {config_args} {implicit_opts}$cmd";
    fi;
    RIPGREP_CONFIG_PATH= eval "$cmd" 2>/dev/null | {delta_cmd} | {cb} _abbrev-home
"#
    ))
}

pub fn build_start_reload_inline(
    type_args: &str,
    implicit_opts: &str,
    delta_cmd: &str,
    cb: &str,
) -> String {
    let glob_expand = oneline(GLOB_EXPAND);
    oneline(&format!(
        r#"
    pinned_opts="";
    cmd={{q}};
    {glob_expand}
    if [[ "$cmd" =~ ^rg ]]; then
        cmd="${{cmd#rg}}";
        cmd="rg {type_args} {implicit_opts}$cmd";
    fi;
    RIPGREP_CONFIG_PATH= eval "$cmd" 2>/dev/null | {delta_cmd} | {cb} _abbrev-home
"#
    ))
}

pub fn build_pattern_reload(
    type_args: &str,
    config_args: &str,
    rg_opts: &str,
    paths: &[String],
    implicit_opts: &str,
    delta_cmd: &str,
    cb: &str,
) -> String {
    let paths_str = if paths.is_empty() {
        ".".to_string()
    } else {
        paths
            .iter()
            .map(|p| shell_words::quote(p).into_owned())
            .collect::<Vec<_>>()
            .join(" ")
    };
    oneline(&format!(
        r#"
    RIPGREP_CONFIG_PATH= rg {type_args} {config_args} {implicit_opts} {rg_opts} -- {{q}} {paths_str} 2>/dev/null | {delta_cmd} | {cb} _abbrev-home
"#
    ))
}

pub fn build_tab_complete() -> String {
    oneline(TAB_COMPLETE)
}
