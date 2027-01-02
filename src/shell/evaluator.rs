use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use crate::execution::pipeline::{PipelineError, PipelineStage, capture_pipeline, run_pipeline};
use crate::execution::redirection::ResolvedRedirect;
use crate::execution::{ExecError, IoMode};
use crate::parser::ast::{
    Chain, ChainOp, Command, ForStmt, IfStmt, Pipeline, Program, Redirect, Statement, WhileStmt,
    Word, WordPart,
};
use crate::parser::{format_error, is_valid_command_name, parse};
use crate::platform;
use crate::shell::ShellSnapshot;
use crate::shell::builtins::{is_builtin, parse_status_arg, run_builtin};
use crate::shell::expand::{ExpandError, expand_word_with};
use crate::shell::variables::{Value, VarError, VarScope, Vars};

const MAX_CALL_DEPTH: usize = 64;
pub(crate) const MAX_SCRIPT_BYTES: u64 = 1024 * 1024;

pub(crate) fn read_script_file(path: &Path, label: &str) -> Result<String, String> {
    let meta = fs::metadata(path).map_err(|err| format!("{label}: {err}"))?;

    if meta.is_dir() {
        return Err(format!("{label}: is a directory"));
    }

    if meta.len() > MAX_SCRIPT_BYTES {
        return Err(format!("{label}: file too large"));
    }

    fs::read_to_string(path).map_err(|err| format!("{label}: {err}"))
}

#[derive(Debug, PartialEq, Eq)]
pub struct EvalOutcome {
    pub status: i32,
    pub should_exit: Option<i32>,
    pub stderr: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Flow {
    Normal,
    Break,
    Continue,
    Return,
}

struct EvalContext {
    outcome: EvalOutcome,
    stdout: Option<String>,
    flow: Flow,
    loop_depth: usize,
    fn_depth: usize,
    source_depth: usize,
}

impl EvalContext {
    fn is_unwinding(&self) -> bool {
        self.outcome.should_exit.is_some() || self.flow != Flow::Normal
    }
}

struct CaptureResult {
    stdout: String,
    stderr: String,
}

#[derive(Clone)]
struct AliasDef {
    raw: String,
    command: Command,
}

pub struct Shell {
    vars: Vars,
    cwd: PathBuf,
    io_mode: IoMode,
    functions: HashMap<String, Program>,
    aliases: HashMap<String, AliasDef>,
}

impl Default for Shell {
    fn default() -> Shell {
        Shell::new()
    }
}

impl Shell {
    pub fn new() -> Shell {
        let mut vars = Vars::from_env();
        let cwd = platform::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let _ = vars.export("PWD", Some(Value::Text(cwd.to_string_lossy().into_owned())));

        Shell {
            vars,
            cwd,
            io_mode: IoMode::Inherit,
            functions: HashMap::new(),
            aliases: HashMap::new(),
        }
    }

    pub fn with_state(vars: Vars, cwd: PathBuf, io_mode: IoMode) -> Shell {
        Shell {
            vars,
            cwd,
            io_mode,
            functions: HashMap::new(),
            aliases: HashMap::new(),
        }
    }

    pub fn vars(&self) -> &Vars {
        &self.vars
    }

    pub fn cwd(&self) -> &Path {
        &self.cwd
    }

    pub fn set_status(&mut self, code: i32) {
        self.vars.set_status(code);
    }

    pub fn set_argv(&mut self, args: &[String]) {
        let _ = self
            .vars
            .set_scoped("argv", Value::List(args.to_vec()), VarScope::Global, false);
    }

    pub fn snapshot(&self) -> ShellSnapshot {
        let mut function_names: Vec<String> = self.functions.keys().cloned().collect();
        function_names.sort();

        let mut aliases: Vec<(String, String)> = self
            .aliases
            .iter()
            .map(|(name, def)| (name.clone(), def.raw.clone()))
            .collect();
        aliases.sort_by(|a, b| a.0.cmp(&b.0));

        ShellSnapshot {
            cwd: self.cwd.clone(),
            path: self.vars.path_value(),
            home: self.vars.home_dir(),
            var_names: self.vars.names(),
            function_names,
            aliases,
        }
    }

    pub fn eval_program(&mut self, program: &Program) -> EvalOutcome {
        let mut ctx = EvalContext {
            outcome: EvalOutcome {
                status: self.vars.status(),
                should_exit: None,
                stderr: String::new(),
            },
            stdout: None,
            flow: Flow::Normal,
            loop_depth: 0,
            fn_depth: 0,
            source_depth: 0,
        };

        self.run_program(program, &mut ctx);
        ctx.outcome
    }

    fn capture_program(&self, program: &Program) -> CaptureResult {
        let mut sub = Shell {
            vars: self.vars.clone(),
            cwd: self.cwd.clone(),
            io_mode: self.io_mode,
            functions: self.functions.clone(),
            aliases: self.aliases.clone(),
        };
        let mut ctx = EvalContext {
            outcome: EvalOutcome {
                status: sub.vars.status(),
                should_exit: None,
                stderr: String::new(),
            },
            stdout: Some(String::new()),
            flow: Flow::Normal,
            loop_depth: 0,
            fn_depth: 0,
            source_depth: 0,
        };

        sub.run_program(program, &mut ctx);

        CaptureResult {
            stdout: ctx.stdout.unwrap_or_default(),
            stderr: ctx.outcome.stderr,
        }
    }

    fn run_program(&mut self, program: &Program, ctx: &mut EvalContext) {
        for stmt in &program.statements {
            match stmt {
                Statement::Chain(chain) => self.eval_chain(chain, ctx),
                Statement::If(stmt) => self.eval_if(stmt, ctx),
                Statement::For(stmt) => self.eval_for(stmt, ctx),
                Statement::While(stmt) => self.eval_while(stmt, ctx),
                Statement::Function(def) => {
                    if is_builtin(&def.name) {
                        let msg = format!("teesh: cannot redefine builtin '{}'\n", def.name);
                        self.record_error(&mut ctx.outcome, 1, &msg);
                    } else {
                        self.functions.insert(def.name.clone(), def.body.clone());
                        self.record_status(&mut ctx.outcome, 0);
                    }
                }
            }

            if ctx.is_unwinding() {
                break;
            }
        }
    }

    fn eval_if(&mut self, stmt: &IfStmt, ctx: &mut EvalContext) {
        for branch in &stmt.branches {
            self.eval_chain(&branch.condition, ctx);

            if ctx.is_unwinding() {
                return;
            }

            if ctx.outcome.status == 0 {
                self.run_program(&branch.body, ctx);
                return;
            }
        }

        self.record_status(&mut ctx.outcome, 0);

        if let Some(else_body) = &stmt.else_body {
            self.run_program(else_body, ctx);
        }
    }

    fn eval_for(&mut self, stmt: &ForStmt, ctx: &mut EvalContext) {
        let mut items = Vec::new();

        for word in &stmt.items {
            match self.expand_word_in(word, &mut ctx.outcome.stderr) {
                Ok(expanded) => items.extend(expanded),
                Err(msg) => {
                    self.record_error(&mut ctx.outcome, 1, &msg);
                    return;
                }
            }
        }

        self.record_status(&mut ctx.outcome, 0);

        if items.is_empty() {
            return;
        }

        ctx.loop_depth += 1;

        for item in items {
            if let Err(err) = self.vars.set(&stmt.var, Value::Text(item)) {
                let msg = match err {
                    VarError::ReadOnly => format!("teesh: '{}' is read-only\n", stmt.var),
                    VarError::InvalidName => {
                        format!("teesh: invalid variable name: '{}'\n", stmt.var)
                    }
                };
                self.record_error(&mut ctx.outcome, 1, &msg);
                break;
            }

            self.run_program(&stmt.body, ctx);

            if ctx.outcome.should_exit.is_some() {
                break;
            }

            match ctx.flow {
                Flow::Break => {
                    ctx.flow = Flow::Normal;
                    break;
                }
                Flow::Continue => ctx.flow = Flow::Normal,
                Flow::Return => break,
                Flow::Normal => {}
            }
        }

        ctx.loop_depth -= 1;
    }

    fn eval_while(&mut self, stmt: &WhileStmt, ctx: &mut EvalContext) {
        let mut last_body_status = 0;
        ctx.loop_depth += 1;

        loop {
            self.eval_chain(&stmt.condition, ctx);

            if ctx.outcome.should_exit.is_some() {
                break;
            }

            match ctx.flow {
                Flow::Break => {
                    ctx.flow = Flow::Normal;
                    break;
                }
                Flow::Continue => {
                    ctx.flow = Flow::Normal;
                    continue;
                }
                Flow::Return => break,
                Flow::Normal => {}
            }

            if ctx.outcome.status != 0 {
                self.record_status(&mut ctx.outcome, last_body_status);
                break;
            }

            self.run_program(&stmt.body, ctx);
            last_body_status = ctx.outcome.status;

            if ctx.outcome.should_exit.is_some() {
                break;
            }

            match ctx.flow {
                Flow::Break => {
                    ctx.flow = Flow::Normal;
                    break;
                }
                Flow::Continue => ctx.flow = Flow::Normal,
                Flow::Return => break,
                Flow::Normal => {}
            }
        }

        ctx.loop_depth -= 1;
    }

    fn eval_chain(&mut self, chain: &Chain, ctx: &mut EvalContext) {
        self.eval_pipeline(&chain.first, ctx);

        for step in &chain.rest {
            if ctx.is_unwinding() {
                break;
            }

            let should_run = match step.op {
                ChainOp::And => ctx.outcome.status == 0,
                ChainOp::Or => ctx.outcome.status != 0,
            };

            if should_run {
                self.eval_pipeline(&step.pipeline, ctx);
            }
        }
    }

    fn eval_pipeline(&mut self, pipeline: &Pipeline, ctx: &mut EvalContext) {
        if pipeline.commands.len() == 1 {
            self.eval_single_command(&pipeline.commands[0], ctx);
            return;
        }

        let mut stages = Vec::new();
        let mut invert = false;

        for (idx, cmd) in pipeline.commands.iter().enumerate() {
            let (raw_words, raw_redirects) = match self.expand_command(cmd, &mut ctx.outcome.stderr)
            {
                Ok(pair) => pair,
                Err(msg) => {
                    self.record_error(&mut ctx.outcome, 1, &msg);
                    return;
                }
            };

            let (neg, words, redirects) = match self.resolve_aliases(
                raw_words,
                raw_redirects,
                idx == 0,
                &mut ctx.outcome.stderr,
            ) {
                Ok(resolved) => resolved,
                Err(msg) => {
                    self.record_error(&mut ctx.outcome, 1, &msg);
                    return;
                }
            };

            if idx == 0 {
                invert = neg;
            }

            let Some((program, args)) = words.split_first() else {
                let msg = if idx == 0 && invert {
                    "not: missing command\n"
                } else {
                    "teesh: empty command in pipeline\n"
                };
                self.record_error(&mut ctx.outcome, 1, msg);
                return;
            };

            stages.push(PipelineStage {
                program: program.clone(),
                args: args.to_vec(),
                redirects,
            });
        }

        self.run_stages(&stages, ctx);

        if invert && !ctx.is_unwinding() {
            let flipped = if ctx.outcome.status == 0 { 1 } else { 0 };
            self.record_status(&mut ctx.outcome, flipped);
        }
    }

    fn eval_single_command(&mut self, cmd: &Command, ctx: &mut EvalContext) {
        let (raw_words, raw_redirects) = match self.expand_command(cmd, &mut ctx.outcome.stderr) {
            Ok(pair) => pair,
            Err(msg) => {
                self.record_error(&mut ctx.outcome, 1, &msg);
                return;
            }
        };

        let (invert, words, redirects) =
            match self.resolve_aliases(raw_words, raw_redirects, true, &mut ctx.outcome.stderr) {
                Ok(resolved) => resolved,
                Err(msg) => {
                    self.record_error(&mut ctx.outcome, 1, &msg);
                    return;
                }
            };

        let Some((program, args)) = words.split_first() else {
            if invert {
                self.record_error(&mut ctx.outcome, 1, "not: missing command\n");
            } else {
                self.record_status(&mut ctx.outcome, 0);
            }

            return;
        };

        if is_builtin(program) {
            if !redirects.is_empty() {
                let msg =
                    format!("teesh: redirection on builtin '{program}' is not supported yet\n");
                self.record_error(&mut ctx.outcome, 1, &msg);
                return;
            }

            match program.as_str() {
                "break" => self.eval_loop_control("break", args, Flow::Break, ctx),
                "continue" => self.eval_loop_control("continue", args, Flow::Continue, ctx),
                "return" => self.eval_return(args, ctx),
                "source" => self.eval_source(args, ctx),
                "alias" => self.eval_alias(args, ctx),
                "unalias" => self.eval_unalias(args, ctx),
                _ => {
                    if let Some(res) = run_builtin(program, args, &mut self.vars, &mut self.cwd) {
                        ctx.outcome.stderr.push_str(&res.stderr);
                        ctx.outcome.should_exit = res.should_exit;
                        self.record_status(&mut ctx.outcome, res.status);
                    }
                }
            }
        } else if let Some(body) = self.functions.get(program).cloned() {
            if !redirects.is_empty() {
                let msg =
                    format!("teesh: redirection on function '{program}' is not supported yet\n");
                self.record_error(&mut ctx.outcome, 1, &msg);
                return;
            }

            self.eval_function(&body, args, ctx);
        } else {
            let stage = PipelineStage {
                program: program.clone(),
                args: args.to_vec(),
                redirects,
            };
            self.run_stages(&[stage], ctx);
        }

        if invert && !ctx.is_unwinding() {
            let flipped = if ctx.outcome.status == 0 { 1 } else { 0 };
            self.record_status(&mut ctx.outcome, flipped);
        }
    }

    fn eval_loop_control(
        &mut self,
        name: &str,
        args: &[String],
        flow: Flow,
        ctx: &mut EvalContext,
    ) {
        if !args.is_empty() {
            let msg = format!("{name}: too many arguments\n");
            self.record_error(&mut ctx.outcome, 1, &msg);
            return;
        }

        if ctx.loop_depth == 0 {
            let msg = format!("{name}: not inside a loop\n");
            self.record_error(&mut ctx.outcome, 1, &msg);
            return;
        }

        ctx.flow = flow;
        self.record_status(&mut ctx.outcome, 0);
    }

    fn eval_return(&mut self, args: &[String], ctx: &mut EvalContext) {
        if ctx.fn_depth == 0 && ctx.source_depth == 0 {
            self.record_error(&mut ctx.outcome, 1, "return: not inside a function\n");
            return;
        }

        let code = match parse_status_arg("return", args, self.vars.status()) {
            Ok(n) => n,
            Err(msg) => {
                self.record_error(&mut ctx.outcome, 1, &msg);
                return;
            }
        };

        ctx.flow = Flow::Return;
        self.record_status(&mut ctx.outcome, code);
    }

    fn eval_source(&mut self, args: &[String], ctx: &mut EvalContext) {
        let raw = match args {
            [] => {
                self.record_error(&mut ctx.outcome, 1, "source: missing file path\n");
                return;
            }
            [path] => path,
            _ => {
                self.record_error(&mut ctx.outcome, 1, "source: too many arguments\n");
                return;
            }
        };

        if raw.is_empty() {
            self.record_error(&mut ctx.outcome, 1, "source: empty file path\n");
            return;
        }

        if ctx.source_depth >= MAX_CALL_DEPTH {
            self.record_error(
                &mut ctx.outcome,
                1,
                "source: maximum source depth exceeded\n",
            );
            return;
        }

        let path = self.cwd.join(raw);
        let content = match read_script_file(&path, raw) {
            Ok(text) => text,
            Err(msg) => {
                let msg = format!("source: {msg}\n");
                self.record_error(&mut ctx.outcome, 1, &msg);
                return;
            }
        };

        let program = match parse(&content) {
            Ok(program) => program,
            Err(err) => {
                let msg = format!("source: {raw}: {}\n", format_error(&content, &err));
                self.record_error(&mut ctx.outcome, 2, &msg);
                return;
            }
        };

        if program.statements.is_empty() {
            self.record_status(&mut ctx.outcome, 0);
            return;
        }

        let saved_loop_depth = ctx.loop_depth;
        ctx.loop_depth = 0;
        ctx.source_depth += 1;

        self.run_program(&program, ctx);

        if ctx.flow == Flow::Return {
            ctx.flow = Flow::Normal;
        }

        ctx.source_depth -= 1;
        ctx.loop_depth = saved_loop_depth;
    }

    fn eval_alias(&mut self, args: &[String], ctx: &mut EvalContext) {
        match args {
            [] => {
                let mut entries: Vec<(&str, &str)> = self
                    .aliases
                    .iter()
                    .map(|(k, v)| (k.as_str(), v.raw.as_str()))
                    .collect();
                entries.sort_by_key(|(k, _)| *k);

                let mut out = String::new();

                for (name, raw) in entries {
                    out.push_str(&format!("alias {name}={}\n", shell_quote(raw)));
                }

                self.write_stdout(ctx, &out);
                self.record_status(&mut ctx.outcome, 0);
            }
            [arg] => {
                if let Some((name, value)) = arg.split_once('=') {
                    self.define_alias_text(name, value, ctx);
                } else if arg.starts_with('-') {
                    let msg = format!("alias: unknown option: {arg}\n");
                    self.record_error(&mut ctx.outcome, 1, &msg);
                } else if let Some(alias) = self.aliases.get(arg) {
                    let line = format!("alias {arg}={}\n", shell_quote(&alias.raw));
                    self.write_stdout(ctx, &line);
                    self.record_status(&mut ctx.outcome, 0);
                } else {
                    let msg = format!("alias: not found: {arg}\n");
                    self.record_error(&mut ctx.outcome, 1, &msg);
                }
            }
            [name, value] => self.define_alias_text(name, value, ctx),
            [name, rest @ ..] => {
                if let Err(msg) = validate_alias_name(name) {
                    self.record_error(&mut ctx.outcome, 1, &msg);
                    return;
                }

                let command = Command {
                    words: rest
                        .iter()
                        .map(|word| Word {
                            parts: vec![WordPart::Literal(word.clone())],
                        })
                        .collect(),
                    redirects: Vec::new(),
                };
                let raw = rest
                    .iter()
                    .map(|word| {
                        if word.is_empty() || word.chars().any(char::is_whitespace) {
                            shell_quote(word)
                        } else {
                            word.clone()
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(" ");

                self.aliases.insert(name.clone(), AliasDef { raw, command });
                self.record_status(&mut ctx.outcome, 0);
            }
        }
    }

    fn define_alias_text(&mut self, name: &str, value: &str, ctx: &mut EvalContext) {
        if let Err(msg) = validate_alias_name(name) {
            self.record_error(&mut ctx.outcome, 1, &msg);
            return;
        }

        let command = match parse_alias_command(value) {
            Ok(cmd) => cmd,
            Err(reason) => {
                let msg = format!("alias: {reason}\n");
                self.record_error(&mut ctx.outcome, 1, &msg);
                return;
            }
        };

        self.aliases.insert(
            String::from(name),
            AliasDef {
                raw: String::from(value),
                command,
            },
        );
        self.record_status(&mut ctx.outcome, 0);
    }

    fn eval_unalias(&mut self, args: &[String], ctx: &mut EvalContext) {
        if args.is_empty() {
            self.record_error(&mut ctx.outcome, 1, "unalias: missing alias name\n");
            return;
        }

        let mut status = 0;

        for name in args {
            if self.aliases.remove(name).is_none() {
                ctx.outcome
                    .stderr
                    .push_str(&format!("unalias: not found: {name}\n"));
                status = 1;
            }
        }

        self.record_status(&mut ctx.outcome, status);
    }

    fn resolve_aliases(
        &self,
        mut words: Vec<String>,
        mut redirects: Vec<ResolvedRedirect>,
        allow_not: bool,
        stderr: &mut String,
    ) -> Result<(bool, Vec<String>, Vec<ResolvedRedirect>), String> {
        let mut invert = false;
        let mut seen = HashSet::new();

        loop {
            if allow_not {
                let (neg, count) = count_leading_not(&words);

                if count > 0 {
                    invert ^= neg;
                    words.drain(..count);
                }
            }

            let Some(name) = words.first() else {
                break;
            };

            if seen.contains(name.as_str()) {
                break;
            }

            let Some(alias) = self.aliases.get(name.as_str()) else {
                break;
            };

            seen.insert(name.clone());
            let (mut expanded_words, mut expanded_redirects) =
                self.expand_command(&alias.command, stderr)?;
            expanded_words.extend(words.drain(1..));
            expanded_redirects.extend(redirects);
            words = expanded_words;
            redirects = expanded_redirects;
        }

        Ok((invert, words, redirects))
    }

    fn write_stdout(&self, ctx: &mut EvalContext, text: &str) {
        if let Some(buf) = &mut ctx.stdout {
            buf.push_str(text);
        } else if self.io_mode == IoMode::Inherit {
            print!("{text}");
        }
    }

    fn eval_function(&mut self, body: &Program, args: &[String], ctx: &mut EvalContext) {
        if ctx.fn_depth >= MAX_CALL_DEPTH {
            self.record_error(
                &mut ctx.outcome,
                1,
                "teesh: maximum function call depth exceeded\n",
            );
            return;
        }

        if body.statements.is_empty() {
            self.record_status(&mut ctx.outcome, 0);
            return;
        }

        let saved_loop_depth = ctx.loop_depth;
        ctx.loop_depth = 0;
        ctx.fn_depth += 1;
        self.vars.push_scope();

        let _ = self
            .vars
            .set_scoped("argv", Value::List(args.to_vec()), VarScope::Local, false);

        self.run_program(body, ctx);

        if ctx.flow == Flow::Return {
            ctx.flow = Flow::Normal;
        }

        self.vars.pop_scope();
        ctx.fn_depth -= 1;
        ctx.loop_depth = saved_loop_depth;
    }

    fn run_stages(&mut self, stages: &[PipelineStage], ctx: &mut EvalContext) {
        let env = self.vars.exported_env();

        if let Some(buf) = &mut ctx.stdout {
            match capture_pipeline(stages, &self.cwd, &env, self.io_mode) {
                Ok((status, out)) => {
                    buf.push_str(&out);
                    self.record_status(&mut ctx.outcome, status);
                }
                Err(err) => self.record_pipeline_error(&mut ctx.outcome, err),
            }
        } else {
            match run_pipeline(stages, &self.cwd, &env, self.io_mode) {
                Ok(status) => self.record_status(&mut ctx.outcome, status),
                Err(err) => self.record_pipeline_error(&mut ctx.outcome, err),
            }
        }
    }

    fn expand_command(
        &self,
        cmd: &Command,
        stderr: &mut String,
    ) -> Result<(Vec<String>, Vec<ResolvedRedirect>), String> {
        let mut words = Vec::new();

        for word in &cmd.words {
            let expanded = self.expand_word_in(word, stderr)?;
            words.extend(expanded);
        }

        let redirects = self.expand_redirects(&cmd.redirects, stderr)?;
        Ok((words, redirects))
    }

    fn expand_redirects(
        &self,
        redirects: &[Redirect],
        stderr: &mut String,
    ) -> Result<Vec<ResolvedRedirect>, String> {
        let mut out = Vec::new();

        for redir in redirects {
            let target = match &redir.target {
                None => None,
                Some(word) => {
                    let mut items = self.expand_word_in(word, stderr)?;

                    if items.len() != 1 {
                        return Err(String::from(
                            "teesh: redirect target must expand to one path\n",
                        ));
                    }

                    Some(items.remove(0))
                }
            };

            out.push(ResolvedRedirect {
                kind: redir.kind,
                target,
            });
        }

        Ok(out)
    }

    fn expand_word_in(&self, word: &Word, stderr: &mut String) -> Result<Vec<String>, String> {
        expand_word_with(word, &self.vars, &mut |program| {
            let captured = self.capture_program(program);
            stderr.push_str(&captured.stderr);
            Ok(captured.stdout)
        })
        .map_err(expand_error_msg)
    }

    fn record_status(&mut self, outcome: &mut EvalOutcome, status: i32) {
        outcome.status = status;
        self.vars.set_status(status);
    }

    fn record_error(&mut self, outcome: &mut EvalOutcome, status: i32, msg: &str) {
        outcome.stderr.push_str(msg);
        self.record_status(outcome, status);
    }

    fn record_pipeline_error(&mut self, outcome: &mut EvalOutcome, err: PipelineError) {
        match err {
            PipelineError::Redirect(err) => {
                let msg = if err.path.is_empty() {
                    format!("teesh: {}\n", err.message)
                } else {
                    format!("teesh: {}: {}\n", err.path, err.message)
                };

                self.record_error(outcome, 1, &msg);
            }
            PipelineError::Exec(ExecError::NotFound(name)) => {
                let msg = format!("teesh: {name}: command not found\n");
                self.record_error(outcome, 127, &msg);
            }
            PipelineError::Exec(ExecError::Spawn(reason)) => {
                let msg = format!("teesh: {reason}\n");
                self.record_error(outcome, 126, &msg);
            }
        }
    }
}

fn count_leading_not(words: &[String]) -> (bool, usize) {
    let mut invert = false;
    let mut count = 0;

    for word in words {
        if word != "not" {
            break;
        }

        invert = !invert;
        count += 1;
    }

    (invert, count)
}

fn validate_alias_name(name: &str) -> Result<(), String> {
    if !is_valid_command_name(name) {
        return Err(format!("alias: invalid alias name: '{name}'\n"));
    }

    if is_builtin(name) {
        return Err(format!("alias: cannot redefine builtin '{name}'\n"));
    }

    Ok(())
}

fn parse_alias_command(value: &str) -> Result<Command, String> {
    let program = parse(value).map_err(|err| format_error(value, &err))?;
    let mut stmts = program.statements.into_iter();

    let Some(stmt) = stmts.next() else {
        return Err(String::from("empty command"));
    };

    if stmts.next().is_some() {
        return Err(String::from(
            "value must be a single command (use a function for complex logic)",
        ));
    }

    let Statement::Chain(chain) = stmt else {
        return Err(String::from(
            "value must be a single command (use a function for complex logic)",
        ));
    };

    if !chain.rest.is_empty() || chain.first.commands.len() != 1 {
        return Err(String::from(
            "value must be a single command (use a function for complex logic)",
        ));
    }

    chain
        .first
        .commands
        .into_iter()
        .next()
        .ok_or_else(|| String::from("empty command"))
}

fn shell_quote(value: &str) -> String {
    let mut out = String::from("'");

    for ch in value.chars() {
        if ch == '\'' {
            out.push_str("'\\''");
        } else {
            out.push(ch);
        }
    }

    out.push('\'');
    out
}

fn expand_error_msg(err: ExpandError) -> String {
    match err {
        ExpandError::CommandSubst(msg) => format!("teesh: {msg}\n"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::parse;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> TempDir {
            let path =
                std::env::temp_dir().join(format!("teesh_eval_{}_{name}", std::process::id()));
            fs::create_dir_all(&path).expect("create temp dir");
            TempDir(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn run(shell: &mut Shell, input: &str) -> EvalOutcome {
        let program = parse(input).expect("test input should parse");
        shell.eval_program(&program)
    }

    fn test_shell(cwd: PathBuf) -> Shell {
        Shell::with_state(Vars::from_env(), cwd, IoMode::Null)
    }

    #[test]
    fn evaluates_builtins_variables_and_exit() {
        let mut shell = Shell::with_state(Vars::new(), std::env::temp_dir(), IoMode::Null);

        let res = run(&mut shell, "set name Tongan; set pair a b; unset pair");
        assert_eq!(res.status, 0);
        assert_eq!(res.should_exit, None);
        assert_eq!(
            shell.vars().get("name"),
            Some(Value::Text(String::from("Tongan")))
        );
        assert_eq!(shell.vars().get("pair"), None);

        let exit = run(&mut shell, "exit 5; set after nope");
        assert_eq!(exit.status, 5);
        assert_eq!(exit.should_exit, Some(5));
        assert_eq!(shell.vars().get("after"), None);

        let empty = run(&mut shell, "  # comment only");
        assert_eq!(empty.status, 5);
        assert_eq!(empty.should_exit, None);
    }

    #[test]
    fn evaluates_and_or_chains_and_status() {
        let mut shell = test_shell(std::env::temp_dir());

        let res = run(
            &mut shell,
            "set ok 1 && set second $status || set fallback 1",
        );
        assert_eq!(res.status, 0);
        assert_eq!(
            shell.vars().get("second"),
            Some(Value::Text(String::from("0")))
        );
        assert_eq!(shell.vars().get("fallback"), None);

        let res = run(
            &mut shell,
            "definitely_missing_xyz && set nope 1 || set recovered $status",
        );
        assert_eq!(res.status, 0);
        assert_eq!(shell.vars().get("nope"), None);
        assert_eq!(
            shell.vars().get("recovered"),
            Some(Value::Text(String::from("127")))
        );
    }

    #[test]
    fn evaluates_external_commands_redirections_and_pipelines() {
        let dir = TempDir::new("exec");
        let mut shell = test_shell(dir.0.clone());

        let res = run(&mut shell, "cargo --version > out.txt");
        assert_eq!(res.status, 0);
        let text = fs::read_to_string(dir.0.join("out.txt")).expect("read out.txt");
        assert!(text.starts_with("cargo "));

        #[cfg(unix)]
        let pipe_cmd = "cargo --version | cat > piped.txt";
        #[cfg(windows)]
        let pipe_cmd = "cargo --version | findstr cargo > piped.txt";

        let res = run(&mut shell, pipe_cmd);
        assert_eq!(res.status, 0);
        let piped = fs::read_to_string(dir.0.join("piped.txt")).expect("read piped.txt");
        assert!(piped.contains("cargo "));

        let empty = run(&mut shell, "$missing_var");
        assert_eq!(empty.status, 0);
        assert!(empty.stderr.is_empty());
    }

    #[test]
    fn evaluates_command_substitution_and_isolates_state() {
        let dir = TempDir::new("subst");
        let sub = dir.0.join("sub");
        fs::create_dir_all(&sub).expect("create sub");

        let mut shell = test_shell(dir.0.clone());

        let res = run(
            &mut shell,
            r#"set ver $(cargo --version); set msg "v=$(cargo --version)""#,
        );
        assert_eq!(res.status, 0);

        match shell.vars().get("ver") {
            Some(Value::Text(text)) => {
                assert!(text.starts_with("cargo "));
                assert!(!text.ends_with('\n'));
                assert_eq!(
                    shell.vars().get("msg"),
                    Some(Value::Text(format!("v={text}")))
                );
            }
            other => panic!("expected Text version, got {other:?}"),
        }

        let res = run(&mut shell, "set pair $(cargo --version; cargo --version)");
        assert_eq!(res.status, 0);

        match shell.vars().get("pair") {
            Some(Value::List(items)) => assert_eq!(items.len(), 2),
            other => panic!("expected 2-item List, got {other:?}"),
        }

        let res = run(
            &mut shell,
            "set isolated $(cd sub; set leaked 1; exit 2; cargo --version)",
        );
        assert_eq!(res.status, 0);
        assert_eq!(res.should_exit, None);
        assert_eq!(shell.cwd(), dir.0.as_path());
        assert_eq!(shell.vars().get("leaked"), None);
        assert_eq!(shell.vars().get("isolated"), Some(Value::List(Vec::new())));

        let res = run(
            &mut shell,
            "set fallback $(definitely_missing_xyz || cargo --version)",
        );
        assert_eq!(res.status, 0);
        assert!(res.stderr.contains("command not found"));
        assert!(matches!(shell.vars().get("fallback"), Some(Value::Text(_))));
    }

    #[test]
    fn reports_missing_command_and_invalid_redirects() {
        let mut shell = test_shell(std::env::temp_dir());

        let missing = run(&mut shell, "definitely_missing_xyz");
        assert_eq!(missing.status, 127);
        assert!(missing.stderr.contains("command not found"));

        let bad_redir = run(&mut shell, "cargo --version > $missing");
        assert_eq!(bad_redir.status, 1);
        assert!(bad_redir.stderr.contains("redirect"));

        let builtin_redir = run(&mut shell, "set a 1 > out.txt");
        assert_eq!(builtin_redir.status, 1);
        assert!(builtin_redir.stderr.contains("builtin"));
        assert_eq!(shell.vars().get("a"), None);
    }

    #[test]
    fn evaluates_if_else_if_else_and_not() {
        let mut shell = Shell::with_state(Vars::new(), std::env::temp_dir(), IoMode::Null);

        let res = run(
            &mut shell,
            "set x 2\nif test $x -eq 1\n  set out one\nelse if test $x -eq 2\n  set out two\nelse\n  set out other\nend",
        );
        assert_eq!(res.status, 0);
        assert_eq!(
            shell.vars().get("out"),
            Some(Value::Text(String::from("two")))
        );

        let no_match = run(&mut shell, "if false\n  set hit 1\nend");
        assert_eq!(no_match.status, 0);
        assert_eq!(shell.vars().get("hit"), None);

        let negated = run(
            &mut shell,
            "if not test -f definitely_missing_xyz\n  set missing_ok yes\nend",
        );
        assert_eq!(negated.status, 0);
        assert_eq!(
            shell.vars().get("missing_ok"),
            Some(Value::Text(String::from("yes")))
        );

        assert_eq!(run(&mut shell, "not true").status, 1);
        assert_eq!(run(&mut shell, "not not true").status, 0);
        assert_eq!(run(&mut shell, "not").status, 1);
    }

    #[test]
    fn evaluates_for_while_break_and_continue() {
        let mut shell = Shell::with_state(Vars::new(), std::env::temp_dir(), IoMode::Null);

        let res = run(
            &mut shell,
            "set seen\nfor item in a skip b stop c\n  if test $item = skip\n    continue\n  end\n  if test $item = stop\n    break\n  end\n  set seen $seen $item\nend",
        );
        assert_eq!(res.status, 0);
        assert_eq!(
            shell.vars().get("seen"),
            Some(Value::List(vec![String::from("a"), String::from("b")]))
        );

        let nested = run(
            &mut shell,
            "set pairs\nfor a in 1 2\n  for b in x y\n    set pairs $pairs $a$b\n    break\n  end\nend",
        );
        assert_eq!(nested.status, 0);
        assert_eq!(
            shell.vars().get("pairs"),
            Some(Value::List(vec![String::from("1x"), String::from("2x")]))
        );

        let while_res = run(
            &mut shell,
            "set step go\nset count\nwhile test $step = go\n  set count $count tick\n  set step done\nend",
        );
        assert_eq!(while_res.status, 0);
        assert_eq!(
            shell.vars().get("count"),
            Some(Value::Text(String::from("tick")))
        );

        assert_eq!(run(&mut shell, "false\nfor x in a b\nend").status, 0);
        assert_eq!(run(&mut shell, "while false; set nope 1; end").status, 0);
        assert_eq!(shell.vars().get("nope"), None);

        let bad_break = run(&mut shell, "break");
        assert_eq!(bad_break.status, 1);
        assert!(bad_break.stderr.contains("not inside a loop"));

        let bad_cont = run(&mut shell, "continue");
        assert_eq!(bad_cont.status, 1);
        assert!(bad_cont.stderr.contains("not inside a loop"));
    }

    #[test]
    fn evaluates_functions_argv_scoping_and_return() {
        let mut shell = Shell::with_state(Vars::new(), std::env::temp_dir(), IoMode::Null);

        let res = run(
            &mut shell,
            "set x global\nfunction demo\n  set x local\n  set -g seen $argv[1] $argv[-1] $x\nend\ndemo first mid last",
        );
        assert_eq!(res.status, 0);
        assert_eq!(
            shell.vars().get("x"),
            Some(Value::Text(String::from("global")))
        );
        assert_eq!(shell.vars().get("argv"), None);
        assert_eq!(
            shell.vars().get("seen"),
            Some(Value::List(vec![
                String::from("first"),
                String::from("last"),
                String::from("local"),
            ]))
        );

        let early = run(
            &mut shell,
            "function find_it\n  for item in $argv\n    if test $item = hit\n      return 7\n    end\n  end\n  set -g reached yes\n  return 0\nend\nfind_it a hit b",
        );
        assert_eq!(early.status, 7);
        assert_eq!(shell.vars().get("reached"), None);

        assert_eq!(run(&mut shell, "not find_it a hit b").status, 0);

        let fallback = run(
            &mut shell,
            "function keep_status\n  false\n  return\nend\nkeep_status",
        );
        assert_eq!(fallback.status, 1);

        let empty = run(&mut shell, "function noop\nend\nfalse\nnoop");
        assert_eq!(empty.status, 0);

        let nested = run(
            &mut shell,
            "function inner\n  set -g inner_arg $argv[1]\nend\nfunction outer\n  inner $argv[2]\n  set -g outer_arg $argv[1]\nend\nouter one two",
        );
        assert_eq!(nested.status, 0);
        assert_eq!(
            shell.vars().get("inner_arg"),
            Some(Value::Text(String::from("two")))
        );
        assert_eq!(
            shell.vars().get("outer_arg"),
            Some(Value::Text(String::from("one")))
        );

        let isolated_break = run(
            &mut shell,
            "function bad_break\n  break\nend\nfor i in a b\n  bad_break\nend",
        );
        assert_eq!(isolated_break.status, 1);
        assert!(isolated_break.stderr.contains("not inside a loop"));

        let bad_return = run(&mut shell, "return 0");
        assert_eq!(bad_return.status, 1);
        assert!(bad_return.stderr.contains("not inside a function"));

        let bad_redef = run(&mut shell, "function set\n  true\nend");
        assert_eq!(bad_redef.status, 1);
        assert!(bad_redef.stderr.contains("cannot redefine builtin"));

        let recurse = run(&mut shell, "function boom\n  boom\nend\nboom");
        assert_eq!(recurse.status, 1);
        assert!(recurse.stderr.contains("maximum function call depth"));

        let mut env_shell = test_shell(std::env::temp_dir());
        let captured = run(
            &mut env_shell,
            "function ver\n  cargo --version\nend\nset out $(ver)",
        );
        assert_eq!(captured.status, 0);

        match env_shell.vars().get("out") {
            Some(Value::Text(text)) => assert!(text.starts_with("cargo ")),
            other => panic!("expected captured function output, got {other:?}"),
        }
    }

    #[test]
    fn evaluates_source_in_current_scope_with_early_return() {
        let dir = TempDir::new("source");
        let helper = dir.0.join("helper.teesh");
        fs::write(
            &helper,
            "set loaded yes\nfunction bump\n  set -g bumped $argv[1]\nend\nreturn 3\nset skipped nope\n",
        )
        .expect("write helper");

        let broken = dir.0.join("broken.teesh");
        fs::write(&broken, "set before 1\nif true\n").expect("write broken");

        let loop_file = dir.0.join("loop.teesh");
        fs::write(&loop_file, "source loop.teesh\n").expect("write loop");

        let mut shell = Shell::with_state(Vars::new(), dir.0.clone(), IoMode::Null);

        let res = run(&mut shell, "source helper.teesh\nbump ok");
        assert_eq!(res.status, 0);
        assert_eq!(
            shell.vars().get("loaded"),
            Some(Value::Text(String::from("yes")))
        );
        assert_eq!(
            shell.vars().get("bumped"),
            Some(Value::Text(String::from("ok")))
        );
        assert_eq!(shell.vars().get("skipped"), None);

        let ret_status = run(&mut shell, "source helper.teesh");
        assert_eq!(ret_status.status, 3);

        let syntax = run(&mut shell, "source broken.teesh");
        assert_eq!(syntax.status, 2);
        assert!(syntax.stderr.contains("syntax error"));
        assert_eq!(shell.vars().get("before"), None);

        let missing = run(&mut shell, "source missing.teesh");
        assert_eq!(missing.status, 1);
        assert!(missing.stderr.contains("missing.teesh"));

        let is_dir = run(&mut shell, "source .");
        assert_eq!(is_dir.status, 1);
        assert!(is_dir.stderr.contains("directory"));

        let cycle = run(&mut shell, "source loop.teesh");
        assert_eq!(cycle.status, 1);
        assert!(cycle.stderr.contains("maximum source depth"));
    }

    #[test]
    fn evaluates_aliases_and_unalias() {
        let dir = TempDir::new("alias");
        let mut shell = test_shell(dir.0.clone());

        let res = run(
            &mut shell,
            "alias cv='cargo --version'\nset out $(cv)\ncv > out.txt",
        );
        assert_eq!(res.status, 0);

        match shell.vars().get("out") {
            Some(Value::Text(text)) => assert!(text.starts_with("cargo ")),
            other => panic!("expected aliased output, got {other:?}"),
        }

        let file_out = fs::read_to_string(dir.0.join("out.txt")).expect("read out.txt");
        assert!(file_out.starts_with("cargo "));

        let dynamic = run(
            &mut shell,
            "set target beta\nalias mark 'set seen $target'\nmark\nset target gamma\nmark",
        );
        assert_eq!(dynamic.status, 0);
        assert_eq!(
            shell.vars().get("seen"),
            Some(Value::Text(String::from("gamma")))
        );

        let multi = run(
            &mut shell,
            "alias absent 'not test -e'\nabsent definitely_missing_xyz",
        );
        assert_eq!(multi.status, 0);

        let listed = run(&mut shell, "set shown $(alias cv)");
        assert_eq!(listed.status, 0);
        assert_eq!(
            shell.vars().get("shown"),
            Some(Value::Text(String::from("alias cv='cargo --version'")))
        );

        let self_ref = run(
            &mut shell,
            "alias cargo 'cargo --version'\nset self_out $(cargo)",
        );
        assert_eq!(self_ref.status, 0);

        match shell.vars().get("self_out") {
            Some(Value::Text(text)) => assert!(text.starts_with("cargo ")),
            other => panic!("expected self-referencing alias output, got {other:?}"),
        }

        let removed = run(&mut shell, "unalias cv\nalias cv");
        assert_eq!(removed.status, 1);
        assert!(removed.stderr.contains("not found"));

        let bad_multi = run(&mut shell, "alias bad 'true && false'");
        assert_eq!(bad_multi.status, 1);
        assert!(bad_multi.stderr.contains("single command"));

        let bad_builtin = run(&mut shell, "alias set 'true'");
        assert_eq!(bad_builtin.status, 1);
        assert!(bad_builtin.stderr.contains("cannot redefine builtin"));
    }
}
