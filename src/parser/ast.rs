use super::lexer::RedirectKind;

#[derive(Debug, PartialEq, Eq)]
pub struct Program {
    pub chains: Vec<Chain>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Chain {
    pub first: Pipeline,
    pub rest: Vec<ChainStep>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct ChainStep {
    pub op: ChainOp,
    pub pipeline: Pipeline,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ChainOp {
    And,
    Or,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Pipeline {
    pub commands: Vec<Command>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Command {
    pub words: Vec<Word>,
    pub redirects: Vec<Redirect>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Redirect {
    pub kind: RedirectKind,
    pub target: Option<Word>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Word {
    pub parts: Vec<WordPart>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum WordPart {
    Literal(String),
    Var(String),
    CommandSubst(Program),
    DoubleQuoted(Vec<WordPart>),
}
