**An interactive UI for ripgrep.**


<p align="center">
  <img src="etc/rgi.png" width=600 alt="rgi UI screenshot" style="border: 1px solid #ccc;" />
</p>


## Usage

Enter `rgi`, then use [ripgrep](https://manpages.ubuntu.com/manpages/jammy/man1/rg.1.html) as usual: search results will update dynamically.


**Keyboard shortcuts**

- **`Enter`**: Open the line in your editor / IDE
- **`Alt+Enter`**: Open the line in `$RGI_ALT_EDITOR` (default `wormhole`)
- **`Ctrl+C`**: Copy the current `rg` command to the clipboard, then exit
- **`Ctrl+R`**: Replace all matches with text you type (literal, not a regex; empty cancels)
- **`Ctrl+\`**: Toggle `rg` options inline for editing vs pinned in footer
- **`Alt+Up/Down`**: Navigate history of past `rgi` searches (kept per directory)

<br>

**`rg` usage notes**

Consider using:
- `-g` for on-the-fly file path filtering
- [config file](https://manpages.ubuntu.com/manpages/jammy/man1/rg.1.html#configuration%20files) for file path inclusions/exclusions. `--type-add` definitions in it are treated as vocabulary: always applied, but kept out of the footer, since they name file sets rather than filter by them. Defining `--type-add=T:*_test.go` and friends turns "exclude tests" into `-TT` and "only tests" into `-tT`.
- a `.ignore` file for things a repository should never show. ripgrep reads the nearest one at or above the search path, and `-g` or `-u` overrides it.

<br>

**Per-directory defaults**

A `.rgi` file supplies default `rg` options for everything at or below its directory. rgi uses the nearest one at or above the current directory; the options appear in the footer, where **`Ctrl+\`** pulls them inline for editing. Blank lines and `#` comments are ignored.

```
# ~/src/temporalio/temporal/.rgi
-TT -TD
```

See `rg --help` or an [rg manpage](https://manpages.ubuntu.com/manpages/jammy/man1/rg.1.html).


<br>

**`fzf` usage notes**

Use the `FZF_DEFAULT_OPTS` environment variable to set `fzf` options.
Please open an issue if `rgi` is setting `fzf` options that you wish to control yourself.
See the environment variables section of `fzf --man`.

<br>

**Editor configuration**

Set `RGI_EDITOR` to one of the values with built-in support (`vscode`, `cursor`, `idea`, `zed`, `vim`, `emacs`, `pycharm`, `helix`, `wormhole`). Alternatively set it to the absolute path of an executable that accepts two arguments: an absolute file path, and a line number.


## Installation

Install [uv](https://docs.astral.sh/uv/getting-started/installation/), [ripgrep](https://github.com/BurntSushi/ripgrep), [fzf](https://github.com/junegunn/fzf), [bat](https://github.com/sharkdp/bat), [delta](https://dandavison.github.io/delta/installation.html) (e.g. on macos `brew install uv ripgrep fzf bat git-delta`).

Then:

```
uv tool install git+https://github.com/dandavison/rgi
export RGI_EDITOR=vscode  # vscode | cursor | idea | zed | vim | emacs | pycharm | helix | wormhole | /path/to/custom-editor
```

<br>

**Update to latest version**

```
uv tool uninstall rgi
uv tool install git+https://github.com/dandavison/rgi
```

