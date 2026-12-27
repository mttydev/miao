//! Slash commands: the TUI's own actions and template commands discovered from
//! the same config documents the host reads.
//!
//! A template command is captured, not executed by the TUI: the prompt is
//! rendered here with the argument text and admitted with a `command`
//! reference, so the engine records the command identity and performs its own
//! preparation (`$` mentions, shell substitutions) after promotion.

use std::path::{Path, PathBuf};

use crate::keybinds::Action;

/// Config documents, lowest to highest priority inside one directory.
pub(crate) const FILE_NAMES: [&str; 4] =
    ["miao.json", "miao.jsonc", "opencode.json", "opencode.jsonc"];
/// Directory names a project may use for markdown commands.
const COMMAND_DIRS: [&str; 2] = ["commands", "command"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Builtin {
    Models,
    Permissions,
    Sandbox,
    WorkspaceChanges,
    Worktrees,
    TurnTimings,
    Theme,
    Sessions,
    NewSession,
    /// Clear the Session's provider context: the next prompt starts fresh,
    /// the durable transcript stays for audit.
    Clear,
    /// Ask the engine for one checkpoint at the next settled boundary, even
    /// when the automatic trigger's budget gate is under its threshold.
    Compact,
    /// Write the project's AGENTS.md when it does not have one.
    Init,
    Rename,
    Tag,
    Status,
    /// Report the window the last turn planned against and how full it is.
    Context,
    Accounts,
    /// The MCP servers this Location knows about.
    Mcp,
    Debug,
    Stash,
    StashDraft,
    Timeline,
    Fork,
    EditLast,
    Retry,
    Undo,
    UndoFiles,
    Redo,
    Editor,
    Redraw,
    Suspend,
    TerminalTitle,
    Recall,
    /// Read the clipboard as the paste the terminal swallowed: Windows
    /// Terminal and conhost bind Ctrl+V themselves, and an image-only
    /// clipboard then sends the app nothing, so the stroke must stay
    /// reachable by name.
    Paste,
    Copy,
    Highlights,
    Help,
    /// Switch or inspect the chrome language.
    Lang,
    Quit,
    /// Raise the turns a Goal's own budget allows. The `goal` tool that could
    /// rewrite it runs inside a provider turn, and a spent Goal budget stops
    /// the drain before that turn exists, so this is the operator's way out of
    /// that deadlock.
    Goal,
}

impl Builtin {
    pub const ALL: [Builtin; 40] = [
        Builtin::Models,
        Builtin::Permissions,
        Builtin::Sandbox,
        Builtin::WorkspaceChanges,
        Builtin::Worktrees,
        Builtin::TurnTimings,
        Builtin::Theme,
        Builtin::Sessions,
        Builtin::NewSession,
        Builtin::Clear,
        Builtin::Compact,
        Builtin::Goal,
        Builtin::Init,
        Builtin::Rename,
        Builtin::Tag,
        Builtin::Status,
        Builtin::Context,
        Builtin::Accounts,
        Builtin::Mcp,
        Builtin::Debug,
        Builtin::Stash,
        Builtin::StashDraft,
        Builtin::Timeline,
        Builtin::Fork,
        Builtin::EditLast,
        Builtin::Retry,
        Builtin::Undo,
        Builtin::UndoFiles,
        Builtin::Redo,
        Builtin::Editor,
        Builtin::Redraw,
        Builtin::Suspend,
        Builtin::TerminalTitle,
        Builtin::Recall,
        Builtin::Paste,
        Builtin::Copy,
        Builtin::Highlights,
        Builtin::Help,
        Builtin::Lang,
        Builtin::Quit,
    ];

    /// The name without the leading `/`.
    pub fn name(self) -> &'static str {
        match self {
            Builtin::Models => "model",
            Builtin::Permissions => "permissions",
            Builtin::Sandbox => "sandbox",
            Builtin::WorkspaceChanges => "changes",
            Builtin::Worktrees => "worktree",
            Builtin::TurnTimings => "timings",
            Builtin::Theme => "theme",
            Builtin::Sessions => "sessions",
            Builtin::NewSession => "new",
            Builtin::Clear => "clear",
            Builtin::Compact => "compact",
            Builtin::Goal => "goal",
            Builtin::Init => "init",
            Builtin::Rename => "rename",
            Builtin::Tag => "tag",
            Builtin::Status => "status",
            Builtin::Context => "context",
            Builtin::Accounts => "accounts",
            Builtin::Mcp => "mcp",
            Builtin::Debug => "debug",
            Builtin::Stash => "stash",
            Builtin::StashDraft => "stash-draft",
            Builtin::Timeline => "timeline",
            Builtin::Fork => "fork",
            Builtin::EditLast => "edit-last",
            Builtin::Retry => "retry",
            Builtin::Undo => "undo",
            Builtin::UndoFiles => "undo-files",
            Builtin::Redo => "redo",
            Builtin::Editor => "editor",
            Builtin::Redraw => "redraw",
            Builtin::Suspend => "suspend",
            Builtin::TerminalTitle => "terminal-title",
            Builtin::Recall => "recall",
            Builtin::Paste => "paste",
            Builtin::Copy => "copy",
            Builtin::Highlights => "whats-new",
            Builtin::Help => "help",
            Builtin::Lang => "lang",
            Builtin::Quit => "quit",
        }
    }

    /// Extra spellings a command answers to. Other terminal agents use
    /// different words for the same action, and a verb that answers nothing
    /// reads as a missing feature rather than as a second name for one that
    /// exists: `exit` for `quit`, `diff` for `changes`, `resume` for
    /// `sessions`, `approvals` for `permissions`, `doctor` for `debug`, `cost`
    /// for `status`, and `login`/`logout` for `accounts`.
    pub fn aliases(self) -> &'static [&'static str] {
        match self {
            Builtin::Quit => &["exit"],
            Builtin::WorkspaceChanges => &["diff"],
            Builtin::Sessions => &["resume"],
            Builtin::Permissions => &["approvals"],
            Builtin::Debug => &["doctor"],
            Builtin::Status => &["cost"],
            Builtin::Accounts => &["login", "logout"],
            Builtin::Lang => &["language"],
            Builtin::Fork => &["branch"],
            Builtin::EditLast => &["rewind"],
            Builtin::Retry => &["retry-last"],
            Builtin::Highlights => &["highlights", "release-notes"],
            _ => &[],
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Builtin::Models => "Select a model",
            Builtin::Permissions => "Review saved permissions",
            Builtin::Sandbox => "Toggle OS sandbox for shell commands",
            Builtin::WorkspaceChanges => "Show workspace file changes",
            Builtin::Worktrees => "Git worktrees of this checkout",
            Builtin::TurnTimings => "Show phase timings of this turn",
            Builtin::Theme => "Select a theme",
            Builtin::Sessions => "Browse and resume sessions",
            Builtin::NewSession => "New session",
            Builtin::Clear => "Clear this session's context",
            Builtin::Compact => "Compact this Session's history now",
            Builtin::Goal => "Start an autonomous Goal or raise its turn budget",
            Builtin::Init => "Write an AGENTS.md for this project",
            Builtin::Rename => "Rename this session",
            Builtin::Tag => "Tag this session",
            Builtin::Status => "Session status and usage",
            Builtin::Context => "Context window occupancy",
            Builtin::Accounts => "Provider accounts",
            Builtin::Mcp => "MCP servers",
            Builtin::Debug => "Engine and workspace details",
            Builtin::Stash => "Restore a stashed prompt",
            Builtin::StashDraft => "Stash the current prompt",
            Builtin::Timeline => "Rewind to an earlier message",
            Builtin::Fork => "Fork this session into an independent branch",
            Builtin::EditLast => "Recall the last user message into the composer and rewind",
            Builtin::Retry => "Re-run the last user turn: rewind it and send it again as-is",
            Builtin::Undo => "Undo the last turn",
            Builtin::UndoFiles => "Restore the files the last turn changed, keep the transcript",
            Builtin::Redo => "Restore the last undone turn",
            Builtin::Editor => "Compose the prompt in $EDITOR",
            Builtin::Redraw => "Redraw terminal",
            Builtin::Suspend => "Suspend to shell",
            Builtin::TerminalTitle => "Toggle terminal title",
            Builtin::Recall => "Restore an archived tool output by handle",
            Builtin::Paste => "Paste the clipboard (image or text)",
            Builtin::Copy => "Copy the last assistant response to clipboard",
            Builtin::Highlights => "Show release highlights for this version",
            Builtin::Help => "Keys and commands",
            Builtin::Lang => "Switch the interface language",
            Builtin::Quit => "Quit miao",
        }
    }

    /// The key action that runs this command.
    ///
    /// The palette and the help list name the chord beside each command, so
    /// this is the one place that answers "which action is this?". A second
    /// table of spelled-out chords drifted the moment an operator remapped a
    /// key: the list kept advertising `<leader>t` while the keymap had moved
    /// elsewhere. `None` means the command has no chord of its own.
    pub fn action(self) -> Option<Action> {
        match self {
            Builtin::Models => Some(Action::ModelList),
            Builtin::Permissions => None,
            Builtin::Sandbox => None,
            Builtin::WorkspaceChanges => Some(Action::WorkspaceChanges),
            // Worktrees have no chord of their own: the palette is where an
            // operator looks for a rare action like this one.
            Builtin::Worktrees => None,
            Builtin::TurnTimings => None,
            Builtin::Theme => Some(Action::ThemeList),
            Builtin::Sessions => Some(Action::SessionList),
            Builtin::NewSession => Some(Action::SessionNew),
            // Clearing is asked for by name: /clear, no chord.
            Builtin::Clear => None,
            // Compaction, the context report, the guidance file and the MCP
            // list have no chord: they are asked for by name.
            Builtin::Compact => None,
            // Lifting a Goal budget is asked for by name: /goal budget <n>.
            Builtin::Goal => None,
            Builtin::Init => None,
            Builtin::Rename => Some(Action::SessionRename),
            Builtin::Tag => None,
            Builtin::Status => Some(Action::StatusView),
            Builtin::Context => None,
            Builtin::Accounts => Some(Action::Accounts),
            Builtin::Mcp => Some(Action::McpList),
            Builtin::Debug => Some(Action::DebugView),
            Builtin::Stash => Some(Action::Stash),
            Builtin::StashDraft => Some(Action::StashDraft),
            Builtin::Timeline => None,
            Builtin::Fork => None,
            Builtin::EditLast => None,
            Builtin::Retry => None,
            Builtin::Undo => None,
            Builtin::UndoFiles => None,
            Builtin::Redo => None,
            Builtin::Editor => Some(Action::EditorOpen),
            Builtin::Redraw => Some(Action::TerminalRedraw),
            // Windows has no default suspend stroke; the keymap, not this
            // table, decides whether the palette can offer one.
            Builtin::Suspend => Some(Action::TerminalSuspend),
            Builtin::TerminalTitle => Some(Action::TerminalTitleToggle),
            Builtin::Recall => None,
            // Pasting is asked for by name: /paste, no chord.
            Builtin::Paste => None,
            Builtin::Copy => Some(Action::CopyMessage),
            Builtin::Highlights => None,
            Builtin::Help => Some(Action::Help),
            Builtin::Lang => None,
            Builtin::Quit => Some(Action::AppExit),
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|builtin| builtin.name() == name || builtin.aliases().contains(&name))
    }
}

/// One discovered template command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Template {
    pub name: String,
    pub description: String,
    pub template: String,
}

/// Names offered by slash completion: every builtin and its unique aliases,
/// then discovered templates that do not shadow one.
pub fn completion_names(templates: &[Template]) -> Vec<String> {
    let mut names = Vec::new();
    for builtin in Builtin::ALL {
        let primary = builtin.name();
        if !names.iter().any(|name| name == primary) {
            names.push(primary.to_string());
        }
        for &alias in builtin.aliases() {
            if !names.iter().any(|name| name == alias) {
                names.push(alias.to_string());
            }
        }
    }
    for template in templates {
        if !names.contains(&template.name) {
            names.push(template.name.clone());
        }
    }
    names
}

/// What each completion offers, as `(name, one-line meaning)`. Builtins and
/// their aliases carry the builtin's dialog label; a template carries its own
/// description. The palette shows this beside the name so the operator does not
/// have to open each one.
pub fn completion_details(templates: &[Template]) -> Vec<(String, String)> {
    let mut details: Vec<(String, String)> = Vec::new();
    for builtin in Builtin::ALL {
        let primary = builtin.name();
        let label = builtin.label();
        if !details.iter().any(|(name, _)| name == primary) {
            details.push((primary.to_string(), label.to_string()));
        }
        for &alias in builtin.aliases() {
            if !details.iter().any(|(name, _)| name == alias) {
                details.push((alias.to_string(), label.to_string()));
            }
        }
    }
    for template in templates {
        if !details.iter().any(|(name, _)| name == &template.name) {
            details.push((template.name.clone(), template.description.clone()));
        }
    }
    details
}

/// Load every template command that applies to `workspace`, lowest priority
/// first; a later definition of the same name replaces the earlier one but
/// keeps its original position.
pub fn templates(workspace: &Path) -> Vec<Template> {
    let mut found: Vec<Template> = Vec::new();
    if let Some(directory) = global_config_dir() {
        load_directory(&directory, &mut found);
    }
    if let Some(path) = env_path("MIAO_CONFIG") {
        load_document(&path, &mut found);
    }
    if env_path("MIAO_DISABLE_PROJECT_CONFIG").is_none() {
        let levels = levels(workspace);
        for level in levels.iter().rev() {
            for name in FILE_NAMES {
                load_document(&level.join(name), &mut found);
            }
        }
        for level in levels.iter().rev() {
            load_directory(&level.join(".opencode"), &mut found);
            load_directory(&level.join(".miao"), &mut found);
        }
    }
    if let Some(directory) = env_path("MIAO_CONFIG_DIR") {
        load_directory(&directory, &mut found);
    }
    if let Ok(content) = std::env::var("MIAO_CONFIG_CONTENT") {
        merge_document(&content, &mut found);
    }
    found
}

/// `$XDG_CONFIG_HOME/miao`, falling back to `~/.config/miao`.
fn global_config_dir() -> Option<PathBuf> {
    if let Some(config) = std::env::var_os("XDG_CONFIG_HOME") {
        return Some(PathBuf::from(config).join("miao"));
    }
    std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config/miao"))
}

/// `workspace` up to the project root, nearest first, both inclusive. The
/// project root is the closest ancestor holding `.git`.
fn levels(workspace: &Path) -> Vec<PathBuf> {
    let mut levels: Vec<PathBuf> = Vec::new();
    for ancestor in workspace.ancestors() {
        levels.push(ancestor.to_path_buf());
        if ancestor.join(".git").exists() {
            break;
        }
    }
    levels
}

fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

fn load_document(path: &Path, found: &mut Vec<Template>) {
    let Ok(text) = std::fs::read_to_string(path) else {
        return;
    };
    merge_document(&text, found);
}

/// A config document names commands under `commands`; the legacy singular key
/// is still read so a hand-written document keeps working.
fn merge_document(text: &str, found: &mut Vec<Template>) {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&crate::theme::strip_jsonc(text))
    else {
        return;
    };
    let commands = value
        .get("commands")
        .or_else(|| value.get("command"))
        .and_then(serde_json::Value::as_object);
    let Some(commands) = commands else {
        return;
    };
    for (name, command) in commands {
        let Some(template) = command.get("template").and_then(serde_json::Value::as_str) else {
            continue;
        };
        upsert(
            found,
            Template {
                name: name.clone(),
                description: command
                    .get("description")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                template: template.to_string(),
            },
        );
    }
}

/// Read the documents and `{command,commands}/**/*.md` files of one config
/// directory. A missing directory is simply no commands.
fn load_directory(directory: &Path, found: &mut Vec<Template>) {
    for name in FILE_NAMES {
        load_document(&directory.join(name), found);
    }
    // Keep each file's command base: `commands/review.md` is named `review`,
    // and sorting the absolute paths matches the host's glob order.
    let mut files: Vec<(PathBuf, PathBuf)> = Vec::new();
    for name in COMMAND_DIRS {
        let base = directory.join(name);
        let mut found_here = Vec::new();
        collect_markdown(&base, &mut found_here);
        files.extend(found_here.into_iter().map(|path| (base.clone(), path)));
    }
    files.sort();
    for (base, path) in files {
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let Some(name) = command_name(&base, &path) else {
            continue;
        };
        let (description, template) = parse_markdown(&text);
        if template.is_empty() {
            continue;
        }
        upsert(
            found,
            Template {
                name,
                description,
                template,
            },
        );
    }
}

fn collect_markdown(directory: &Path, files: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            collect_markdown(&path, files);
            continue;
        }
        if kind.is_file() && path.extension().and_then(|extension| extension.to_str()) == Some("md")
        {
            files.push(path);
        }
    }
}

/// `review.md` in a command directory is `review`; nested directories keep
/// their path.
fn command_name(directory: &Path, path: &Path) -> Option<String> {
    let relative = path.strip_prefix(directory).ok()?;
    let mut parts = relative
        .components()
        .map(|part| part.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    let file = parts.pop()?;
    let name = file.strip_suffix(".md")?;
    if name.is_empty() {
        return None;
    }
    parts.push(name.to_string());
    Some(parts.join("/"))
}

/// Frontmatter is a YAML subset here: only `description` is read, and the
/// template is everything after the closing fence.
fn parse_markdown(text: &str) -> (String, String) {
    let trimmed = text.strip_prefix("\u{feff}").unwrap_or(text);
    let Some(rest) = trimmed.strip_prefix("---") else {
        return (String::new(), trimmed.trim().to_string());
    };
    let rest = rest
        .strip_prefix("\r\n")
        .or_else(|| rest.strip_prefix('\n'));
    let Some(rest) = rest else {
        return (String::new(), trimmed.trim().to_string());
    };
    let Some(end) = rest
        .find("\n---")
        .filter(|index| rest[*index + 4..].starts_with('\n') || rest[*index + 4..].is_empty())
    else {
        return (String::new(), trimmed.trim().to_string());
    };
    let frontmatter = &rest[..end];
    let template = rest[end + 4..].trim_start_matches(['\r', '\n']);
    let description = frontmatter
        .lines()
        .find_map(|line| {
            let value = line.strip_prefix("description:")?;
            Some(unquote(value.trim()))
        })
        .unwrap_or_default();
    (description, template.trim().to_string())
}

fn unquote(value: &str) -> String {
    value
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .or_else(|| {
            value
                .strip_prefix('\'')
                .and_then(|rest| rest.strip_suffix('\''))
        })
        .unwrap_or(value)
        .to_string()
}

fn upsert(found: &mut Vec<Template>, template: Template) {
    match found.iter_mut().find(|item| item.name == template.name) {
        Some(item) => *item = template,
        None => found.push(template),
    }
}

/// Render a template the way `SessionCommand.renderTemplate` does: positional
/// `$1`…`$n` (the highest one captures the rest), `$ARGUMENTS` verbatim, and a
/// template with no placeholder appends the arguments as a trailing paragraph.
pub fn render_template(template: &str, arguments: &str) -> String {
    let args = arguments_of(arguments);
    let positions = positions(template);
    let last = positions.iter().copied().max().unwrap_or(0);
    let with_args = replace_positions(template, &args, last);
    let uses_arguments = template.contains("$ARGUMENTS");
    let mut result = with_args.replace("$ARGUMENTS", arguments);
    if positions.is_empty() && !uses_arguments && !arguments.trim().is_empty() {
        result = format!("{result}\n\n{arguments}");
    }
    result.trim().to_string()
}

/// `$1`…`$n` at the current scan position, in order, as the TS matcher finds
/// them. A `$` followed by digits names a placeholder.
fn positions(template: &str) -> Vec<usize> {
    let bytes = template.as_bytes();
    let mut found = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] != b'$' {
            index += 1;
            continue;
        }
        let start = index + 1;
        let mut end = start;
        while end < bytes.len() && bytes[end].is_ascii_digit() {
            end += 1;
        }
        if end > start {
            if let Ok(position) = template[start..end].parse::<usize>() {
                found.push(position);
            }
            index = end;
            continue;
        }
        index += 1;
    }
    found
}

fn replace_positions(template: &str, args: &[String], last: usize) -> String {
    let bytes = template.as_bytes();
    let mut out = String::with_capacity(template.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] != b'$' {
            let next = template[index..].chars().next().expect("char at index");
            out.push(next);
            index += next.len_utf8();
            continue;
        }
        let start = index + 1;
        let mut end = start;
        while end < bytes.len() && bytes[end].is_ascii_digit() {
            end += 1;
        }
        if end == start {
            out.push('$');
            index += 1;
            continue;
        }
        let position = template[start..end].parse::<usize>().unwrap_or_default();
        out.push_str(&position_value(position, args, last));
        index = end;
    }
    out
}

fn position_value(position: usize, args: &[String], last: usize) -> String {
    if position == 0 {
        return String::new();
    }
    let index = position - 1;
    if index >= args.len() {
        return String::new();
    }
    if position == last {
        return args[index..].join(" ");
    }
    args[index].clone()
}

/// Tokenize argument text like the TS matcher: `[Image N]` blocks stay whole,
/// quoted runs lose their quotes, and everything else ends at whitespace or a
/// quote character.
pub fn arguments_of(arguments: &str) -> Vec<String> {
    let chars = arguments.char_indices().collect::<Vec<_>>();
    let mut args = Vec::new();
    let mut index = 0;
    while index < chars.len() {
        let (offset, c) = chars[index];
        if c.is_whitespace() {
            index += 1;
            continue;
        }
        if let Some(token) = image_token(arguments, offset) {
            args.push(token.0);
            index = token.1;
            continue;
        }
        if c == '"' || c == '\'' {
            let start = offset + c.len_utf8();
            let rest = &arguments[start..];
            let (value, consumed) = match rest.find(c) {
                Some(end) => (rest[..end].to_string(), start + end + c.len_utf8()),
                None => (rest.to_string(), arguments.len()),
            };
            args.push(value);
            index = chars
                .iter()
                .position(|(position, _)| *position >= consumed)
                .unwrap_or(chars.len());
            continue;
        }
        let mut end = offset;
        for (position, character) in &chars[index..] {
            if character.is_whitespace() || *character == '"' || *character == '\'' {
                break;
            }
            end = *position + character.len_utf8();
        }
        args.push(trim_quotes(&arguments[offset..end]));
        index = chars
            .iter()
            .position(|(position, _)| *position >= end)
            .unwrap_or(chars.len());
    }
    args
}

/// `[Image 1]` at `offset`, and the index just past it.
fn image_token(text: &str, offset: usize) -> Option<(String, usize)> {
    let inner = text[offset..].strip_prefix('[')?;
    let word_end = inner
        .find(|c: char| !c.is_ascii_alphabetic())
        .unwrap_or(inner.len());
    if word_end == 0 || !inner[..word_end].eq_ignore_ascii_case("image") {
        return None;
    }
    let mut index = word_end;
    let spaces_start = index;
    while let Some(c) = inner[index..].chars().next().filter(|c| c.is_whitespace()) {
        index += c.len_utf8();
    }
    if index == spaces_start {
        return None;
    }
    let digits_start = index;
    while inner[index..]
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_digit())
    {
        index += 1;
    }
    if index == digits_start || !inner[index..].starts_with(']') {
        return None;
    }
    let end = offset + 1 + index + 1;
    Some((text[offset..end].to_string(), end))
}

fn trim_quotes(token: &str) -> String {
    let head = token
        .strip_prefix('"')
        .or_else(|| token.strip_prefix('\''))
        .unwrap_or(token);
    head.strip_suffix('"')
        .or_else(|| head.strip_suffix('\''))
        .unwrap_or(head)
        .to_string()
}

/// Split a submitted prompt into its command name and argument text, matching
/// the TS prompt: the first space-delimited token of the first line names the
/// command, everything after it (later lines included) is the argument text.
pub fn split(text: &str) -> Option<(String, String)> {
    let (first_line, rest) = match text.find('\n') {
        Some(index) => (&text[..index], &text[index + 1..]),
        None => (text, ""),
    };
    let (command, arguments) = match first_line.split_once(' ') {
        Some((command, arguments)) => (command, arguments),
        None => (first_line, ""),
    };
    let name = command.strip_prefix('/')?;
    // A first token carrying a path separator is a pasted path, not a command:
    // `/Users/me/x.apk do this` is a prompt about that file, and answering it
    // with "unknown command" leaves the draft stuck because nothing submits.
    if name.is_empty() || name.contains('/') || name.contains('\\') {
        return None;
    }
    let arguments = if rest.is_empty() {
        arguments.to_string()
    } else {
        format!("{arguments}\n{rest}")
    };
    Some((name.to_string(), arguments))
}

/// What `/goal <arguments>` asks the TUI to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GoalCommand {
    /// `/goal budget <turns>`: lift a spent Goal turn budget directly.
    Budget(u64),
    /// `/goal <objective>`: start an autonomous Goal for this Session.
    Start(String),
    /// `/goal budget ...` with a missing, zero, or non-numeric turn count.
    InvalidBudget,
    /// Bare `/goal` with no objective or subcommand.
    Empty,
}

/// Parse `/goal` arguments into either a turn-budget update or a new Goal.
pub fn parse_goal(arguments: &str) -> GoalCommand {
    let trimmed = arguments.trim();
    if trimmed.is_empty() {
        return GoalCommand::Empty;
    }
    if trimmed.split_whitespace().next() == Some("budget") {
        return match goal_budget(trimmed) {
            Some(turns) => GoalCommand::Budget(turns),
            None => GoalCommand::InvalidBudget,
        };
    }
    GoalCommand::Start(trimmed.to_string())
}

/// Prompt sent to the engine when an operator starts an autonomous Goal via
/// `/goal <objective>`.
pub fn goal_prompt(objective: &str) -> String {
    format!(
        "{objective}\n\n\
         <goal-mode>\n\
         Run this as an autonomous Goal: record it with the `goal` tool (`status: \"active\"`, `autonomous: true`), \
         decompose multi-step work in `todowrite` with `depends_on`, and continue executing across batches without \
         stopping to ask for intermediate \"continue\" confirmations until every deliverable is verified with real \
         command evidence (or a genuine external blocker or human decision is reached).\n\
         </goal-mode>"
    )
}

/// The turn budget `/goal budget <turns>` asks to record.
///
/// Anything else is a usage error rather than a silent no-op: the command
/// exists to lift one bound, so a missing or zero number has to say so instead
/// of leaving the operator waiting for a stop that never moves.
pub fn goal_budget(arguments: &str) -> Option<u64> {
    match arguments.split_whitespace().collect::<Vec<_>>().as_slice() {
        ["budget", turns] => turns.parse().ok().filter(|turns| *turns > 0),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_goal_budget_parses_only_a_positive_turn_count() {
        assert_eq!(goal_budget("budget 120"), Some(120));
        assert_eq!(goal_budget("  budget   120 "), Some(120));
        assert_eq!(goal_budget("budget 0"), None);
        assert_eq!(goal_budget("budget"), None);
        assert_eq!(goal_budget("turns 120"), None);
        assert_eq!(goal_budget(""), None);
    }

    #[test]
    fn parse_goal_distinguishes_budget_updates_from_new_objectives() {
        assert_eq!(parse_goal("budget 80"), GoalCommand::Budget(80));
        assert_eq!(parse_goal("budget 0"), GoalCommand::InvalidBudget);
        assert_eq!(parse_goal("budget"), GoalCommand::InvalidBudget);
        assert_eq!(parse_goal("   "), GoalCommand::Empty);
        assert_eq!(
            parse_goal("Migrate auth to OAuth2 and verify tests"),
            GoalCommand::Start("Migrate auth to OAuth2 and verify tests".into())
        );
        let prompt = goal_prompt("Ship v2");
        assert!(prompt.starts_with("Ship v2\n"));
        assert!(prompt.contains("autonomous: true"));
    }

    #[test]
    fn a_pasted_path_is_a_prompt_not_a_command() {
        assert_eq!(
            split("/Users/me/BNApp64.apk install this on the phone"),
            None
        );
        assert_eq!(
            split("/compact keep the tail"),
            Some(("compact".into(), "keep the tail".into()))
        );
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("miao-tui-commands-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    /// The everyday commands every terminal agent offers: `/compact` is the one
    /// a stopped Session needs, `/context` says how full the window is, `/init`
    /// writes the guidance file, and `/mcp` shows the servers this Location
    /// knows about.
    #[test]
    fn the_common_slash_commands_both_products_teach_are_findable() {
        for (name, builtin) in [
            ("compact", Builtin::Compact),
            ("context", Builtin::Context),
            ("init", Builtin::Init),
            ("mcp", Builtin::Mcp),
        ] {
            assert_eq!(Builtin::from_name(name), Some(builtin), "{name}");
            assert!(Builtin::ALL.contains(&builtin), "{name} is in the palette");
        }
        assert_eq!(split("/compact"), Some(("compact".into(), String::new())));
    }

    /// The same action under the name the other two products teach. An alias
    /// has to resolve through `from_name`, which is the only lookup the
    /// composer and the palette use.
    #[test]
    fn the_other_products_names_resolve_to_the_same_builtins() {
        for (alias, builtin) in [
            ("exit", Builtin::Quit),
            ("diff", Builtin::WorkspaceChanges),
            ("resume", Builtin::Sessions),
            ("approvals", Builtin::Permissions),
            ("doctor", Builtin::Debug),
            ("cost", Builtin::Status),
            ("login", Builtin::Accounts),
            ("logout", Builtin::Accounts),
        ] {
            assert_eq!(Builtin::from_name(alias), Some(builtin), "{alias}");
        }
    }

    #[test]
    fn recall_is_a_builtin_an_operator_can_find() {
        // `/recall` restores an archived tool output; it has to be discoverable
        // in the palette and answer its own name, like every other builtin.
        assert_eq!(Builtin::from_name("recall"), Some(Builtin::Recall));
        assert!(Builtin::ALL.contains(&Builtin::Recall));
        assert_eq!(
            Builtin::Recall.label(),
            "Restore an archived tool output by handle"
        );
        assert_eq!(
            split("/recall call_abc"),
            Some(("recall".into(), "call_abc".into()))
        );
    }

    #[test]
    fn tag_is_a_builtin_an_operator_can_find() {
        assert_eq!(Builtin::from_name("tag"), Some(Builtin::Tag));
        assert!(Builtin::ALL.contains(&Builtin::Tag));
        assert_eq!(Builtin::Tag.label(), "Tag this session");
    }

    #[test]
    fn completion_details_name_builtins_and_templates_once() {
        let details = completion_details(&[Template {
            name: "review".into(),
            description: "Review the working tree".into(),
            template: "please review".into(),
        }]);
        assert!(details
            .iter()
            .any(|(name, detail)| name == "status" && detail == "Session status and usage"));
        assert!(details
            .iter()
            .any(|(name, detail)| name == "review" && detail == "Review the working tree"));
        assert_eq!(
            details.iter().filter(|(name, _)| name == "status").count(),
            1,
            "a builtin is described once"
        );
        assert!(
            details
                .iter()
                .any(|(name, detail)| name == "resume" && detail == "Browse and resume sessions"),
            "resume alias is discoverable in slash completion"
        );
        assert_eq!(
            details.iter().filter(|(name, _)| name == "resume").count(),
            1,
            "an alias is described once"
        );
        let names = completion_names(&[]);
        assert!(names.iter().any(|name| name == "resume"));
        let unique: std::collections::HashSet<&str> = names.iter().map(String::as_str).collect();
        assert_eq!(unique.len(), names.len(), "completion names are unique");
    }

    #[test]
    fn the_highest_positional_placeholder_captures_the_rest() {
        assert_eq!(
            render_template("Compare $1 with $2", "a b c"),
            "Compare a with b c"
        );
        assert_eq!(render_template("Only $1", "a b"), "Only a b");
        // The rendered prompt is trimmed, so a missing positional leaves no
        // trailing space.
        assert_eq!(render_template("Missing $2", "a"), "Missing");
    }

    #[test]
    fn quoted_arguments_lose_their_quotes() {
        assert_eq!(
            arguments_of("one \"two three\" 'four five' six"),
            vec!["one", "two three", "four five", "six"]
        );
        assert_eq!(
            render_template("$1|$2|$3", "one \"two three\" 'four five'"),
            "one|two three|four five"
        );
    }

    #[test]
    fn image_blocks_stay_single_arguments() {
        assert_eq!(
            arguments_of("[Image 1] look"),
            vec!["[Image 1]".to_string(), "look".to_string()]
        );
    }

    #[test]
    fn a_template_without_placeholders_appends_the_raw_arguments() {
        assert_eq!(
            render_template("Review this", "src/a.rs"),
            "Review this\n\nsrc/a.rs"
        );
        assert_eq!(render_template("Review this", "  "), "Review this");
        assert_eq!(
            render_template("Raw: $ARGUMENTS", "  two  words "),
            "Raw:   two  words"
        );
    }

    #[test]
    fn multiline_arguments_are_tokenized_like_whitespace() {
        assert_eq!(render_template("$1", "first\nsecond"), "first second");
        assert_eq!(
            render_template("$1", "first\nsecond\nthird"),
            "first second third"
        );
    }

    #[test]
    fn split_reads_the_first_token_of_the_first_line_only() {
        assert_eq!(
            split("/review src/a.rs\nmore text"),
            Some(("review".into(), "src/a.rs\nmore text".into()))
        );
        assert_eq!(split("/status"), Some(("status".into(), String::new())));
        assert_eq!(split("hello /status"), None);
        assert_eq!(split("/"), None);
        assert_eq!(
            split("/new  two spaces"),
            Some(("new".into(), " two spaces".into()))
        );
    }

    #[test]
    fn a_config_document_names_commands_and_the_nearest_directory_wins() {
        let dir = temp_dir("docs");
        std::fs::write(
            dir.join("miao.json"),
            r#"{
              // comments and trailing commas are JSONC
              "commands": {
                "review": {"template": "Review $1", "description": "Read a diff"},
                "empty": {"description": "no template"}
              },
            }"#,
        )
        .expect("write config");
        let commands = dir.join("commands");
        std::fs::create_dir_all(commands.join("nested")).expect("commands dir");
        std::fs::write(
            commands.join("review.md"),
            "---\ndescription: Markdown review\n---\nReview the workspace\n",
        )
        .expect("write markdown");
        std::fs::write(commands.join("nested").join("ship.md"), "Ship it").expect("nested");

        let mut found = Vec::new();
        load_directory(&dir, &mut found);
        let names = found
            .iter()
            .map(|template| template.name.as_str())
            .collect::<Vec<_>>();
        assert_eq!(names, ["review", "nested/ship"]);
        assert_eq!(found[0].template, "Review the workspace");
        assert_eq!(found[0].description, "Markdown review");
        assert_eq!(found[1].template, "Ship it");
    }

    #[test]
    fn project_commands_live_under_the_miao_directory() {
        let dir = temp_dir("project");
        let commands = dir.join(".miao").join("commands");
        std::fs::create_dir_all(&commands).expect("command dir");
        std::fs::write(commands.join("ship.md"), "Ship $1").expect("write markdown");
        let mut found = Vec::new();
        load_directory(&dir.join(".miao"), &mut found);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name, "ship");
        assert_eq!(found[0].template, "Ship $1");
    }

    #[test]
    fn the_closest_configuration_file_wins() {
        let dir = temp_dir("override");
        std::fs::write(
            dir.join("miao.json"),
            r#"{"commands": {"a": {"template": "first"}}}"#,
        )
        .expect("write json");
        std::fs::write(
            dir.join("opencode.json"),
            r#"{"commands": {"a": {"template": "second"}, "b": {"template": "new"}}}"#,
        )
        .expect("write opencode");
        let mut found = Vec::new();
        load_directory(&dir, &mut found);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].name, "a");
        assert_eq!(found[0].template, "second");
        assert_eq!(found[1].name, "b");
    }

    #[test]
    fn builtin_names_round_trip() {
        for builtin in Builtin::ALL {
            assert_eq!(Builtin::from_name(builtin.name()), Some(builtin));
        }
        assert_eq!(Builtin::from_name("nope"), None);
    }
}
