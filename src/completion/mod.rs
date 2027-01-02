pub mod commands;
pub mod context;
pub mod engine;
pub mod paths;
pub mod rank;
pub mod specs;
pub mod vars;

use crate::shell::ShellSnapshot;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextSpan {
    pub start: usize,
    pub end: usize,
}

impl TextSpan {
    pub fn new(start: usize, end: usize) -> TextSpan {
        TextSpan { start, end }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuoteState {
    None,
    Single,
    Double,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompletionKind {
    Command,
    Variable {
        braced: bool,
        has_closing_brace: bool,
    },
    RedirectPath,
    Argument {
        command: String,
        args_before: Vec<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompletionContext {
    pub span: TextSpan,
    pub prefix: String,
    pub quote: QuoteState,
    pub kind: CompletionKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CandidateKind {
    Builtin,
    Function,
    Alias,
    Command,
    Directory,
    File,
    Variable,
    Subcommand,
    Flag,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub value: String,
    pub display: String,
    pub description: Option<String>,
    pub kind: CandidateKind,
    pub append_space: bool,
    pub priority: u8,
}

pub struct CompletionEnv<'a> {
    pub snapshot: &'a ShellSnapshot,
    pub path_commands: &'a [String],
}

pub trait CompletionProvider: Send + Sync {
    fn provide(&self, ctx: &CompletionContext, env: &CompletionEnv<'_>) -> Vec<Candidate>;
}
