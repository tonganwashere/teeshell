pub mod highlight;

use std::borrow::Cow;
use std::io;

use nu_ansi_term::{Color as AnsiColor, Style};
use reedline::{
    Color, Completer, CompletionResult, DefaultHinter, EditCommand, Emacs, Granularity, History,
    IdeMenu, KeyCode, KeyModifiers, Keybindings, MenuBuilder, Prompt, PromptEditMode,
    PromptHistorySearch, PromptHistorySearchStatus, Reedline, ReedlineEvent, ReedlineMenu, Signal,
    Span, Suggestion, ValidationResult, Validator, default_emacs_keybindings,
};

use crate::completion::CandidateKind;
use crate::completion::engine::CompletionEngine;
use crate::completion::rank::RankedCandidate;
use crate::editor::highlight::TeeHighlighter;
use crate::parser;
use crate::shell::{SharedSnapshot, ShellSnapshot};

const CONTINUATION_PROMPT: &str = "... ";
const COMPLETION_MENU_NAME: &str = "completion_menu";

#[derive(Debug, PartialEq, Eq)]
pub enum ReadOutcome {
    Line(String),
    Canceled,
    Eof,
}

pub struct TeePrompt {
    text: String,
}

impl TeePrompt {
    pub fn new(text: impl Into<String>) -> TeePrompt {
        TeePrompt { text: text.into() }
    }
}

impl Prompt for TeePrompt {
    fn render_prompt_left(&self) -> Cow<'_, str> {
        Cow::Borrowed(&self.text)
    }

    fn render_prompt_right(&self) -> Cow<'_, str> {
        Cow::Borrowed("")
    }

    fn render_prompt_indicator(&self, _prompt_mode: PromptEditMode) -> Cow<'_, str> {
        Cow::Borrowed("")
    }

    fn render_prompt_multiline_indicator(&self) -> Cow<'_, str> {
        Cow::Borrowed(CONTINUATION_PROMPT)
    }

    fn render_prompt_history_search_indicator(
        &self,
        history_search: PromptHistorySearch,
    ) -> Cow<'_, str> {
        let prefix = match history_search.status {
            PromptHistorySearchStatus::Passing => "",
            PromptHistorySearchStatus::Failing => "failing ",
        };

        Cow::Owned(format!(
            "({prefix}reverse-search: {}) ",
            history_search.term
        ))
    }

    fn get_prompt_color(&self) -> Color {
        Color::Default
    }

    fn get_prompt_multiline_color(&self) -> Color {
        Color::Default
    }

    fn get_indicator_color(&self) -> Color {
        Color::Default
    }

    fn get_prompt_right_color(&self) -> Color {
        Color::Default
    }
}

pub struct TeeValidator;

impl Validator for TeeValidator {
    fn validate(&self, line: &str) -> ValidationResult {
        if parser::is_incomplete(line) {
            ValidationResult::Incomplete
        } else {
            ValidationResult::Complete
        }
    }
}

pub fn build_keybindings() -> Keybindings {
    let mut kb = default_emacs_keybindings();

    kb.add_binding(
        KeyModifiers::CONTROL,
        KeyCode::Char('y'),
        edit(EditCommand::Redo),
    );
    kb.add_binding(
        KeyModifiers::CONTROL | KeyModifiers::SHIFT,
        KeyCode::Char('z'),
        edit(EditCommand::Redo),
    );
    kb.add_binding(
        KeyModifiers::CONTROL | KeyModifiers::SHIFT,
        KeyCode::Char('c'),
        edit(EditCommand::CopySelection),
    );
    kb.add_binding(
        KeyModifiers::CONTROL | KeyModifiers::SHIFT,
        KeyCode::Char('x'),
        edit(EditCommand::CutSelection {
            granularity: Granularity::CharWise,
        }),
    );
    kb.add_binding(
        KeyModifiers::CONTROL | KeyModifiers::SHIFT,
        KeyCode::Char('v'),
        edit(EditCommand::PasteCutBufferBefore),
    );
    kb.add_binding(
        KeyModifiers::CONTROL,
        KeyCode::Char('v'),
        edit(EditCommand::PasteCutBufferBefore),
    );
    kb.add_binding(
        KeyModifiers::SHIFT | KeyModifiers::ALT,
        KeyCode::Left,
        edit(EditCommand::MoveWordLeft { select: true }),
    );
    kb.add_binding(
        KeyModifiers::SHIFT | KeyModifiers::ALT,
        KeyCode::Right,
        edit(EditCommand::MoveWordRight { select: true }),
    );
    kb.add_binding(
        KeyModifiers::NONE,
        KeyCode::End,
        edit(EditCommand::MoveToLineEnd { select: false }),
    );
    kb.add_binding(
        KeyModifiers::CONTROL,
        KeyCode::Char('e'),
        edit(EditCommand::MoveToLineEnd { select: false }),
    );
    kb.add_binding(
        KeyModifiers::NONE,
        KeyCode::Tab,
        ReedlineEvent::UntilFound(vec![
            ReedlineEvent::Menu(String::from(COMPLETION_MENU_NAME)),
            ReedlineEvent::MenuNext,
        ]),
    );
    kb.add_binding(
        KeyModifiers::NONE,
        KeyCode::BackTab,
        ReedlineEvent::MenuPrevious,
    );
    kb.add_binding(
        KeyModifiers::SHIFT,
        KeyCode::BackTab,
        ReedlineEvent::MenuPrevious,
    );
    kb.add_binding(
        KeyModifiers::CONTROL,
        KeyCode::Char('c'),
        ReedlineEvent::UntilFound(vec![ReedlineEvent::MenuCancel, ReedlineEvent::CtrlC]),
    );

    kb
}

pub fn build_hinter() -> DefaultHinter {
    DefaultHinter::default()
        .with_style(Style::new().fg(AnsiColor::DarkGray))
        .with_min_chars(1)
}

fn build_completion_menu() -> ReedlineMenu {
    let menu = IdeMenu::default()
        .with_name(COMPLETION_MENU_NAME)
        .with_marker("")
        .with_default_border()
        .with_max_completion_height(10)
        .with_padding(1)
        .with_correct_cursor_pos(true)
        .with_text_style(Style::new())
        .with_selected_text_style(AnsiColor::Cyan.bold().reverse())
        .with_description_text_style(AnsiColor::DarkGray.normal())
        .with_match_text_style(Style::new().bold().underline())
        .with_selected_match_text_style(AnsiColor::Cyan.bold().reverse().underline());

    ReedlineMenu::EngineCompleter(Box::new(menu))
}

struct TeeCompleter {
    state: SharedSnapshot,
    engine: CompletionEngine,
}

impl TeeCompleter {
    fn new(state: SharedSnapshot) -> TeeCompleter {
        TeeCompleter {
            state,
            engine: CompletionEngine::new(),
        }
    }
}

impl Completer for TeeCompleter {
    fn complete(&mut self, line: &str, pos: usize) -> CompletionResult {
        let output = self
            .state
            .with(|snap| self.engine.complete(line, pos, snap));

        let Some(output) = output else {
            return CompletionResult::fresh(Vec::<Suggestion>::new());
        };

        let span = Span::new(output.span.start, output.span.end);
        let suggestions: Vec<Suggestion> = output
            .items
            .into_iter()
            .map(|ranked| to_suggestion(ranked, span))
            .collect();

        CompletionResult::fresh(suggestions)
    }
}

fn to_suggestion(ranked: RankedCandidate, span: Span) -> Suggestion {
    let cand = ranked.candidate;
    let display_override = (cand.display != cand.value).then_some(cand.display);
    let match_indices = (!ranked.match_indices.is_empty()).then_some(ranked.match_indices);

    Suggestion {
        value: cand.value,
        display_override,
        description: cand.description,
        style: candidate_style(cand.kind),
        extra: None,
        span,
        append_whitespace: cand.append_space,
        match_indices,
    }
}

fn candidate_style(kind: CandidateKind) -> Option<Style> {
    match kind {
        CandidateKind::Builtin => Some(AnsiColor::Green.bold()),
        CandidateKind::Function | CandidateKind::Alias => Some(AnsiColor::Green.normal()),
        CandidateKind::Directory => Some(AnsiColor::Blue.bold()),
        CandidateKind::Variable => Some(AnsiColor::Magenta.normal()),
        CandidateKind::Flag => Some(AnsiColor::Cyan.normal()),
        CandidateKind::Command | CandidateKind::Subcommand | CandidateKind::File => None,
    }
}

fn edit(cmd: EditCommand) -> ReedlineEvent {
    ReedlineEvent::Edit(vec![cmd])
}

pub struct Editor {
    engine: Reedline,
    state: SharedSnapshot,
}

impl Editor {
    pub fn new(history: Box<dyn History>) -> Editor {
        let state = SharedSnapshot::default();
        let edit_mode = Box::new(Emacs::new(build_keybindings()));
        let engine = Reedline::create()
            .with_history(history)
            .with_highlighter(Box::new(TeeHighlighter::new(state.clone())))
            .with_hinter(Box::new(build_hinter()))
            .with_completer(Box::new(TeeCompleter::new(state.clone())))
            .with_menu(build_completion_menu())
            .with_quick_completions(true)
            .with_partial_completions(true)
            .with_validator(Box::new(TeeValidator))
            .with_edit_mode(edit_mode)
            .use_bracketed_paste(cfg!(not(target_os = "windows")));

        Editor { engine, state }
    }

    pub fn update_state(&self, snapshot: ShellSnapshot) {
        self.state.update(snapshot);
    }

    pub fn read_line(&mut self, prompt_text: &str) -> io::Result<ReadOutcome> {
        let prompt = TeePrompt::new(prompt_text);

        match self.engine.read_line(&prompt)? {
            Signal::Success(line) => Ok(ReadOutcome::Line(line)),
            Signal::CtrlC(_) => Ok(ReadOutcome::Canceled),
            Signal::CtrlD => Ok(ReadOutcome::Eof),
            _ => Ok(ReadOutcome::Canceled),
        }
    }

    pub fn sync_history(&mut self) -> io::Result<()> {
        self.engine.sync_history()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_prompt_continuation_and_search_indicators() {
        let prompt = TeePrompt::new("teesh> ");

        assert_eq!(prompt.render_prompt_left(), "teesh> ");
        assert_eq!(prompt.render_prompt_right(), "");
        assert_eq!(prompt.render_prompt_indicator(PromptEditMode::Emacs), "");
        assert_eq!(prompt.render_prompt_multiline_indicator(), "... ");

        let passing =
            PromptHistorySearch::new(PromptHistorySearchStatus::Passing, String::from("git"));
        assert_eq!(
            prompt.render_prompt_history_search_indicator(passing),
            "(reverse-search: git) "
        );

        let failing =
            PromptHistorySearch::new(PromptHistorySearchStatus::Failing, String::from("zzz"));
        assert_eq!(
            prompt.render_prompt_history_search_indicator(failing),
            "(failing reverse-search: zzz) "
        );
    }

    #[test]
    fn validates_complete_and_incomplete_shell_inputs() {
        let validator = TeeValidator;

        for complete in ["", "echo hi", "echo 'ok' | wc -l", "echo >"] {
            assert!(
                matches!(validator.validate(complete), ValidationResult::Complete),
                "expected complete for {complete:?}"
            );
        }

        for incomplete in [
            "echo 'unclosed",
            "echo \"unclosed",
            "echo hi |",
            "echo hi &&",
            "echo $(pwd",
            "echo hi \\",
        ] {
            assert!(
                matches!(validator.validate(incomplete), ValidationResult::Incomplete),
                "expected incomplete for {incomplete:?}"
            );
        }
    }

    #[test]
    fn applies_vscode_and_shell_keybinding_overrides() {
        let kb = build_keybindings();

        assert_eq!(
            kb.find_binding(KeyModifiers::CONTROL, KeyCode::Char('z')),
            Some(edit(EditCommand::Undo))
        );
        assert_eq!(
            kb.find_binding(KeyModifiers::CONTROL, KeyCode::Char('y')),
            Some(edit(EditCommand::Redo))
        );
        assert_eq!(
            kb.find_binding(
                KeyModifiers::CONTROL | KeyModifiers::SHIFT,
                KeyCode::Char('z')
            ),
            Some(edit(EditCommand::Redo))
        );
        assert_eq!(
            kb.find_binding(KeyModifiers::CONTROL, KeyCode::Char('c')),
            Some(ReedlineEvent::UntilFound(vec![
                ReedlineEvent::MenuCancel,
                ReedlineEvent::CtrlC,
            ]))
        );
        assert_eq!(
            kb.find_binding(KeyModifiers::NONE, KeyCode::Tab),
            Some(ReedlineEvent::UntilFound(vec![
                ReedlineEvent::Menu(String::from(COMPLETION_MENU_NAME)),
                ReedlineEvent::MenuNext,
            ]))
        );
        assert_eq!(
            kb.find_binding(KeyModifiers::SHIFT, KeyCode::BackTab),
            Some(ReedlineEvent::MenuPrevious)
        );
        assert_eq!(
            kb.find_binding(
                KeyModifiers::CONTROL | KeyModifiers::SHIFT,
                KeyCode::Char('c')
            ),
            Some(edit(EditCommand::CopySelection))
        );
        assert_eq!(
            kb.find_binding(
                KeyModifiers::CONTROL | KeyModifiers::SHIFT,
                KeyCode::Char('x')
            ),
            Some(edit(EditCommand::CutSelection {
                granularity: Granularity::CharWise,
            }))
        );
        assert_eq!(
            kb.find_binding(
                KeyModifiers::CONTROL | KeyModifiers::SHIFT,
                KeyCode::Char('v')
            ),
            Some(edit(EditCommand::PasteCutBufferBefore))
        );
        assert_eq!(
            kb.find_binding(KeyModifiers::CONTROL, KeyCode::Char('v')),
            Some(edit(EditCommand::PasteCutBufferBefore))
        );
        assert_eq!(
            kb.find_binding(KeyModifiers::SHIFT, KeyCode::Left),
            Some(edit(EditCommand::MoveLeft { select: true }))
        );
        assert_eq!(
            kb.find_binding(KeyModifiers::SHIFT | KeyModifiers::ALT, KeyCode::Right),
            Some(edit(EditCommand::MoveWordRight { select: true }))
        );
        assert_eq!(
            kb.find_binding(KeyModifiers::NONE, KeyCode::End),
            Some(edit(EditCommand::MoveToLineEnd { select: false }))
        );
        assert_eq!(
            kb.find_binding(KeyModifiers::NONE, KeyCode::Right),
            Some(ReedlineEvent::UntilFound(vec![
                ReedlineEvent::HistoryHintComplete,
                ReedlineEvent::MenuRight,
                ReedlineEvent::Right,
            ]))
        );
        assert_eq!(
            kb.find_binding(KeyModifiers::CONTROL, KeyCode::Right),
            Some(ReedlineEvent::UntilFound(vec![
                ReedlineEvent::HistoryHintWordComplete,
                edit(EditCommand::MoveWordRight { select: false }),
            ]))
        );
    }

    #[test]
    fn hints_latest_matching_history_entry_in_muted_gray() {
        use reedline::{Hinter, HistoryItem};

        use crate::history::{FilteredHistory, PrivacyFilter};

        let mut history =
            FilteredHistory::in_memory(16, PrivacyFilter::default()).expect("in_memory");
        history
            .save(HistoryItem::from_command_line("echo café latte"))
            .expect("save 1");
        history
            .save(HistoryItem::from_command_line("echo café mocha"))
            .expect("save 2");

        let mut hinter = build_hinter();
        assert_eq!(hinter.handle("", 0, &history, false, ""), "");
        assert_eq!(
            hinter.handle("echo café", 10, &history, false, ""),
            " mocha"
        );
        assert_eq!(hinter.complete_hint(), " mocha");
        assert_eq!(hinter.next_hint_token(), " mocha");

        let colored = hinter.handle("echo café", 10, &history, true, "");
        assert_eq!(
            colored,
            Style::new()
                .fg(AnsiColor::DarkGray)
                .paint(" mocha")
                .to_string()
        );
    }

    #[test]
    fn maps_engine_candidates_to_reedline_suggestions() {
        let state = SharedSnapshot::new(ShellSnapshot {
            var_names: vec![String::from("HOME")],
            ..ShellSnapshot::default()
        });
        let mut completer = TeeCompleter::new(state);

        let result = completer.complete("echo ${HO", 9);
        let items = result.suggestions();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].value, "HOME}");
        assert_eq!(items[0].display_override.as_deref(), Some("HOME"));
        assert_eq!(items[0].span, Span::new(7, 9));
        assert!(!items[0].append_whitespace);
        assert_eq!(items[0].match_indices, Some(vec![0, 1]));
        assert_eq!(items[0].style, Some(AnsiColor::Magenta.normal()));
    }
}
