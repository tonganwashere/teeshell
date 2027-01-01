use super::lexer::RedirectKind;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Program {
    pub statements: Vec<Statement>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Statement {
    Chain(Chain),
    If(IfStmt),
    For(ForStmt),
    While(WhileStmt),
    Function(FunctionDef),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IfStmt {
    pub branches: Vec<IfBranch>,
    pub else_body: Option<Program>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IfBranch {
    pub condition: Chain,
    pub body: Program,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForStmt {
    pub var: String,
    pub items: Vec<Word>,
    pub body: Program,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WhileStmt {
    pub condition: Chain,
    pub body: Program,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FunctionDef {
    pub name: String,
    pub body: Program,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chain {
    pub first: Pipeline,
    pub rest: Vec<ChainStep>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChainStep {
    pub op: ChainOp,
    pub pipeline: Pipeline,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChainOp {
    And,
    Or,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pipeline {
    pub commands: Vec<Command>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    pub words: Vec<Word>,
    pub redirects: Vec<Redirect>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Redirect {
    pub kind: RedirectKind,
    pub target: Option<Word>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Word {
    pub parts: Vec<WordPart>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WordPart {
    Literal(String),
    Tilde,
    Var(String),
    VarIndex(String, i64),
    CommandSubst(Program),
    DoubleQuoted(Vec<WordPart>),
}
