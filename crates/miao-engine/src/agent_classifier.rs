//! Shell-word extraction for the engine's command readers.
//!
//! `branch_discipline` reads the words a shell command is about to execute out
//! of the parse tree instead of splitting the string, so a quoted or
//! concatenated argument reads the same way the shell will read it. The safety
//! verdicts that used to live beside this extraction are gone: permission
//! `auto` mode settles every ask the default would have raised (see
//! `permission::Policy::auto_settles`), so there is nothing left to classify.

use tree_sitter::Node;

const KEPT_TOKENS: [&str; 6] = [
    "command_name",
    "command_name_expr",
    "word",
    "string",
    "raw_string",
    "concatenation",
];

/// Every command in a shell line, tokenized as the host `shell/extract.ts`
/// derives from `command` and `command_elements` nodes. Callers that read the
/// action out of the words rather than judging their safety — branch
/// discipline, for one — share this extraction instead of parsing twice.
pub(crate) fn words(command: &str) -> Option<Vec<Vec<String>>> {
    let tree = parse(command)?;
    let root = tree.root_node();
    if root.has_error() {
        return None;
    }
    let extracted: Vec<Vec<String>> = commands(root, command)
        .into_iter()
        .filter(|tokens| !tokens.is_empty())
        .map(|tokens| tokens.into_iter().map(str::to_owned).collect())
        .collect();
    if extracted.is_empty() {
        None
    } else {
        Some(extracted)
    }
}

fn parse(command: &str) -> Option<tree_sitter::Tree> {
    // The engine runs every command through `bash -c` on every platform,
    // Windows included (`process::Input::argv`), so bash syntax is exactly what
    // Windows executes too and the same parse is the right analysis there. The
    // length bound only turns a pathological parse into a refusal instead of a
    // stall.
    if command.is_empty() || command.len() > 65536 {
        return None;
    }
    let mut parser = tree_sitter::Parser::new();
    parser
        .set_language(&tree_sitter_bash::LANGUAGE.into())
        .ok()?;
    parser.parse(command, None)
}

/// Every command in the tree, in document order, as the token texts the host
/// `shell/extract.ts` derives from `command` and `command_elements` nodes.
fn commands<'a>(root: Node<'a>, command: &'a str) -> Vec<Vec<&'a str>> {
    let mut nodes = vec![root];
    let mut extracted = Vec::new();
    while let Some(node) = nodes.pop() {
        if node.kind() == "command" {
            extracted.push(tokens(node, command));
        }
        let mut cursor = node.walk();
        let children: Vec<_> = node.children(&mut cursor).collect();
        nodes.extend(children.into_iter().rev());
    }
    extracted
}

fn tokens<'a>(node: Node<'a>, command: &'a str) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        if child.kind() == "command_elements" {
            let mut inner = child.walk();
            for item in child.children(&mut inner) {
                if item.kind() == "command_argument_sep" || item.kind() == "redirection" {
                    continue;
                }
                out.push(text(item, command));
            }
            continue;
        }
        if KEPT_TOKENS.contains(&child.kind()) {
            out.push(text(child, command));
        }
    }
    out
}

fn text<'a>(node: Node, command: &'a str) -> &'a str {
    node.utf8_text(command.as_bytes()).unwrap_or("")
}
