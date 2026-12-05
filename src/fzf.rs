//! Building an `fzf` command line from a configuration and raw bindings.
//!
//! Ported from `fzfui.fzf`.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Binding {
    pub key: String,
    pub action: String,
    pub description: String,
}

#[derive(Debug, Clone)]
pub struct Config {
    pub height: String,
    pub layout: String,
    pub prompt: String,
    pub info: String,
    pub ansi: bool,
    pub disabled: bool,
    pub delimiter: String,
    pub initial_query: String,
    pub preview_command: Option<String>,
    pub preview_window: String,
    pub history_file: Option<String>,
    pub footer: String,
    pub no_border: bool,
    pub shell: String,
    pub bindings: Vec<(String, String)>,
    pub fzf_options: Vec<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            height: "100%".into(),
            layout: "reverse".into(),
            prompt: " ".into(),
            info: "hidden".into(),
            ansi: true,
            disabled: false,
            delimiter: String::new(),
            initial_query: String::new(),
            preview_command: None,
            preview_window: "up,70%,~3,noinfo".into(),
            history_file: None,
            footer: String::new(),
            no_border: true,
            shell: "bash -c".into(),
            bindings: default_bindings(),
            fzf_options: Vec::new(),
        }
    }
}

pub fn default_bindings() -> Vec<(String, String)> {
    vec![
        ("ctrl-k".into(), "kill-line".into()),
        ("alt-right".into(), "forward-word".into()),
        ("alt-left".into(), "backward-word".into()),
        ("alt-up".into(), "prev-history".into()),
        ("alt-down".into(), "next-history".into()),
        ("ctrl-p".into(), "up".into()),
        ("ctrl-n".into(), "down".into()),
    ]
}

#[derive(Debug, Clone)]
pub struct Fzf {
    pub config: Config,
    pub bindings: Vec<Binding>,
}

impl Fzf {
    pub fn new(config: Config) -> Self {
        Self {
            config,
            bindings: Vec::new(),
        }
    }

    pub fn bind(
        &mut self,
        key: impl Into<String>,
        action: impl Into<String>,
        description: impl Into<String>,
    ) -> &mut Self {
        self.bindings.push(Binding {
            key: key.into(),
            action: action.into(),
            description: description.into(),
        });
        self
    }

    pub fn build_args(&self) -> Vec<String> {
        let cfg = &self.config;
        let mut args = vec![
            "fzf".into(),
            "--with-shell".into(),
            cfg.shell.clone(),
            "--height".into(),
            cfg.height.clone(),
            "--layout".into(),
            cfg.layout.clone(),
            "--prompt".into(),
            cfg.prompt.clone(),
            "--info".into(),
            cfg.info.clone(),
        ];

        if cfg.ansi {
            args.push("--ansi".into());
        }
        if cfg.disabled {
            args.push("--disabled".into());
        }
        if !cfg.delimiter.is_empty() {
            args.push("-d".into());
            args.push(cfg.delimiter.clone());
        }
        if cfg.no_border {
            args.push("--no-border".into());
        }
        if !cfg.initial_query.is_empty() {
            args.push("--query".into());
            args.push(cfg.initial_query.clone());
        }
        if let Some(ref preview_cmd) = cfg.preview_command {
            args.push("--preview".into());
            args.push(preview_cmd.clone());
            args.push("--preview-window".into());
            args.push(cfg.preview_window.clone());
        }
        if let Some(ref history_file) = cfg.history_file {
            args.push("--history".into());
            args.push(history_file.clone());
        }

        // Always given so an empty footer is empty rather than fzf's default.
        args.push("--footer".into());
        args.push(cfg.footer.clone());

        for (key, action) in &cfg.bindings {
            args.push("--bind".into());
            args.push(format!("{key}:{action}"));
        }
        for b in &self.bindings {
            args.push("--bind".into());
            args.push(format!("{}:{}", b.key, b.action));
        }

        args.extend(cfg.fzf_options.iter().cloned());
        args
    }
}
