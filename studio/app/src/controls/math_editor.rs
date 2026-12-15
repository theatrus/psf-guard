//! The pixel math editor's text: what is typed, where the cursor is, what
//! each stretch of it is for coloring, and what the name being typed could
//! be completed to. The inspector draws it (`inspector.rs`).

use super::MathField;
use seiza_compose::pixel_math::{spans, SpanKind, BENEATH, FUNCTION_HELP, LUMINANCE, THIS_CHANNEL};

/// A pixel math expression while a person types it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct MathEdit {
    /// What is being written: a mask's expression or a channel of a step.
    pub field: MathField,
    text: Vec<char>,
    /// Where the next character goes: a place between characters, from 0.
    cursor: usize,
    /// The other end of the selection: the selected text is between this
    /// place and the cursor. `None` when nothing is selected.
    anchor: Option<usize>,
    /// The text and cursor before each change, oldest first, for Undo.
    undone_to: Vec<(Vec<char>, usize)>,
    /// The text and cursor each Undo replaced, for Redo.
    redone_to: Vec<(Vec<char>, usize)>,
    /// Whether the last change was a typed character. Characters typed
    /// one after another are one change to undo.
    typing_run: bool,
    /// What is wrong with the text last applied.
    pub problem: Option<String>,
    /// The completion Tab takes, among those offered.
    pub chosen: usize,
}

/// What a stretch of the text is drawn as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Shown {
    Space,
    Number,
    /// An input of the picture.
    Input,
    /// The picture beneath a step: `r`, `g`, `b` or `t`.
    Beneath,
    /// A value named earlier in the text.
    Named,
    Function,
    Mark,
    /// A name or a character the expression cannot use.
    Wrong,
    /// The cursor.
    Cursor,
}

/// A name the text before the cursor could be completed to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Completion {
    /// What is written in place of the name being typed.
    pub insert: String,
    /// The line shown for it.
    pub shown: String,
    /// What it is, after the line.
    pub note: String,
}

/// A move of the cursor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Move {
    /// By this many characters.
    Step(isize),
    /// To the start of the text, or with `true` to its end.
    Jump(bool),
    /// A line up, or with `true` a line down.
    Line(bool),
    /// To before the character at this place.
    Place(usize),
}

/// The most changes kept for Undo.
const UNDO_STEPS: usize = 200;

/// The most completions offered at once.
const OFFERED: usize = 6;

impl MathEdit {
    /// An edit of `text`, with the cursor at its end.
    pub fn new(field: MathField, text: &str) -> Self {
        let text: Vec<char> = text.chars().collect();
        Self {
            field,
            cursor: text.len(),
            text,
            anchor: None,
            undone_to: Vec::new(),
            redone_to: Vec::new(),
            typing_run: false,
            problem: None,
            chosen: 0,
        }
    }

    /// The selected text's first place and the place after its last, or
    /// `None` when nothing is selected.
    pub fn selection(&self) -> Option<(usize, usize)> {
        let anchor = self.anchor.filter(|anchor| *anchor != self.cursor)?;
        Some((anchor.min(self.cursor), anchor.max(self.cursor)))
    }

    /// The selected text.
    pub fn selected(&self) -> Option<String> {
        let (start, end) = self.selection()?;
        Some(self.text[start..end].iter().collect())
    }

    /// Moves the cursor. With `extend` the selection grows or shrinks to
    /// the cursor's new place; without it the selection ends, and a step
    /// left or right from a selection goes to that end of it.
    pub fn go(&mut self, to: Move, extend: bool) {
        self.typing_run = false;
        if extend {
            self.anchor.get_or_insert(self.cursor);
        } else {
            let selection = self.selection();
            self.anchor = None;
            if let (Some((start, end)), Move::Step(by)) = (selection, to) {
                self.cursor = if by < 0 { start } else { end };
                self.chosen = 0;
                return;
            }
        }
        match to {
            Move::Step(by) => self.step(by),
            Move::Jump(to_end) => self.jump(to_end),
            Move::Line(down) => self.line(down),
            Move::Place(at) => self.place(at),
        }
    }

    /// Selects all of the text.
    pub fn select_all(&mut self) {
        self.typing_run = false;
        self.anchor = Some(0);
        self.cursor = self.text.len();
        self.chosen = 0;
    }

    /// Selects the word at `at`: the name, number or run of other
    /// characters there.
    pub fn select_word(&mut self, at: usize) {
        let at = at.min(self.text.len().saturating_sub(1));
        let Some(here) = self.text.get(at) else {
            return;
        };
        let class = |character: &char| {
            if character.is_alphanumeric() || matches!(character, '_' | '.' | '@' | '$') {
                0
            } else if character.is_whitespace() {
                1
            } else {
                2
            }
        };
        let kind = class(here);
        let mut start = at;
        while start > 0 && class(&self.text[start - 1]) == kind && self.text[start - 1] != '\n' {
            start -= 1;
        }
        let mut end = at + 1;
        while end < self.text.len() && class(&self.text[end]) == kind && self.text[end] != '\n' {
            end += 1;
        }
        self.typing_run = false;
        self.anchor = Some(start);
        self.cursor = end;
        self.chosen = 0;
    }

    /// Selects the line with the character at `at`.
    pub fn select_line(&mut self, at: usize) {
        self.place(at);
        let at = self.cursor;
        let start = self.text[..at]
            .iter()
            .rposition(|character| *character == '\n')
            .map_or(0, |found| found + 1);
        let end = self.text[at..]
            .iter()
            .position(|character| *character == '\n')
            .map_or(self.text.len(), |found| at + found);
        self.typing_run = false;
        self.anchor = Some(start);
        self.cursor = end;
    }

    /// Keeps the text as it is for Undo, before a change. Characters
    /// typed one after another are kept as one change.
    fn record(&mut self, typing: bool) {
        if !(typing && self.typing_run) {
            self.undone_to.push((self.text.clone(), self.cursor));
            if self.undone_to.len() > UNDO_STEPS {
                self.undone_to.remove(0);
            }
        }
        self.redone_to.clear();
        self.typing_run = typing;
    }

    /// Puts the text back as it was before the last change. Returns
    /// whether there was a change to undo.
    pub fn undo(&mut self) -> bool {
        let Some((text, cursor)) = self.undone_to.pop() else {
            return false;
        };
        let now = (std::mem::replace(&mut self.text, text), self.cursor);
        self.redone_to.push(now);
        self.cursor = cursor;
        self.after_history();
        true
    }

    /// Makes the change the last Undo took back again.
    pub fn redo(&mut self) -> bool {
        let Some((text, cursor)) = self.redone_to.pop() else {
            return false;
        };
        let now = (std::mem::replace(&mut self.text, text), self.cursor);
        self.undone_to.push(now);
        self.cursor = cursor;
        self.after_history();
        true
    }

    fn after_history(&mut self) {
        self.anchor = None;
        self.typing_run = false;
        self.chosen = 0;
    }

    /// Removes the selected text and leaves the cursor in its place.
    /// Returns whether text was selected.
    fn remove_selected(&mut self) -> bool {
        let selection = self.selection();
        self.anchor = None;
        let Some((start, end)) = selection else {
            return false;
        };
        self.text.drain(start..end);
        self.cursor = start;
        true
    }

    /// Removes the selected text, for Cut. Returns what was removed.
    pub fn cut(&mut self) -> Option<String> {
        let selected = self.selected()?;
        self.record(false);
        self.remove_selected();
        self.chosen = 0;
        Some(selected)
    }

    pub fn text(&self) -> String {
        self.text.iter().collect()
    }

    /// Writes `typed` at the cursor, in place of the selected text when
    /// there is some. A line end of any kind becomes one line break, and a
    /// tab a space.
    pub fn insert(&mut self, typed: &str) {
        let mut characters = typed.chars();
        let one_letter = matches!(
            (characters.next(), characters.next()),
            (Some(first), None) if !first.is_whitespace()
        );
        self.record(one_letter && self.selection().is_none());
        self.remove_selected();
        self.write(typed);
    }

    /// Writes `typed` at the cursor.
    fn write(&mut self, typed: &str) {
        for character in typed.replace("\r\n", "\n").chars() {
            let character = match character {
                '\r' => '\n',
                '\t' => ' ',
                other => other,
            };
            if character == '\n' || !character.is_control() {
                self.text.insert(self.cursor, character);
                self.cursor += 1;
            }
        }
        self.chosen = 0;
    }

    /// Moves the cursor a line up or down, to the same place along the
    /// line or to the line's end when the line is shorter. On the first
    /// line it goes to the start of the text, and on the last to its end.
    pub fn line(&mut self, down: bool) {
        let start_of = |at: usize| {
            self.text[..at]
                .iter()
                .rposition(|character| *character == '\n')
                .map_or(0, |found| found + 1)
        };
        let end_of = |at: usize| {
            self.text[at..]
                .iter()
                .position(|character| *character == '\n')
                .map_or(self.text.len(), |found| at + found)
        };
        let start = start_of(self.cursor);
        let along = self.cursor - start;
        self.cursor = if down {
            let end = end_of(self.cursor);
            if end == self.text.len() {
                end
            } else {
                (end + 1 + along).min(end_of(end + 1))
            }
        } else if start == 0 {
            0
        } else {
            let before = start_of(start - 1);
            (before + along).min(start - 1)
        };
        self.chosen = 0;
    }

    /// Removes the selected text. With nothing selected, removes the
    /// character before the cursor, or the whole word and the spaces
    /// before it with `word`.
    pub fn backspace(&mut self, word: bool) {
        self.chosen = 0;
        if self.selection().is_some() {
            self.record(false);
            self.remove_selected();
            return;
        }
        if self.cursor == 0 {
            return;
        }
        self.record(false);
        let mut from = self.cursor;
        if word {
            while from > 0 && self.text[from - 1].is_whitespace() {
                from -= 1;
            }
            while from > 0 && !self.text[from - 1].is_whitespace() {
                from -= 1;
            }
        } else {
            from = from.saturating_sub(1);
        }
        self.text.drain(from..self.cursor);
        self.cursor = from;
        self.chosen = 0;
    }

    /// Removes the selected text, or with nothing selected the character
    /// after the cursor.
    pub fn delete(&mut self) {
        self.chosen = 0;
        if self.selection().is_some() {
            self.record(false);
            self.remove_selected();
        } else if self.cursor < self.text.len() {
            self.record(false);
            self.text.remove(self.cursor);
        }
    }

    /// Moves the cursor by `by` characters, held within the text.
    pub fn step(&mut self, by: isize) {
        self.cursor = self.cursor.saturating_add_signed(by).min(self.text.len());
        self.chosen = 0;
    }

    /// Puts the cursor before the character at `at`, counted from 0, or at
    /// the end of the text when `at` is past it.
    pub fn place(&mut self, at: usize) {
        self.cursor = at.min(self.text.len());
        self.chosen = 0;
    }

    /// Moves the cursor to the start of the text, or to its end.
    pub fn jump(&mut self, to_end: bool) {
        self.cursor = if to_end { self.text.len() } else { 0 };
        self.chosen = 0;
    }

    /// Whether names of the picture beneath a step mean anything here.
    fn has_beneath(&self) -> bool {
        matches!(self.field, MathField::Step(..))
    }

    /// The values the text gives names to: each name before a single `=`.
    fn named(&self) -> Vec<String> {
        let found = spans(&self.text());
        found
            .windows(2)
            .filter(|pair| {
                pair[0].kind == SpanKind::Name
                    && pair[1].kind == SpanKind::Mark
                    && self.text[pair[1].start..pair[1].end] == ['=']
            })
            .map(|pair| self.word(pair[0].start, pair[0].end))
            .collect()
    }

    /// The text from `start` to `end` as a name: in lower case, with
    /// PixelMath's `$` before `T` left off.
    fn word(&self, start: usize, end: usize) -> String {
        self.text[start..end]
            .iter()
            .filter(|character| **character != '$')
            .collect::<String>()
            .to_lowercase()
    }

    /// The text as stretches to draw, in order, with the cursor among
    /// them. `inputs` are the picture's inputs by role name.
    pub fn shown(&self, inputs: &[String]) -> Vec<(String, Shown)> {
        let named = self.named();
        let mut pieces: Vec<(usize, usize, Shown)> = Vec::new();
        let mut at = 0;
        for span in spans(&self.text()) {
            if span.start > at {
                pieces.push((at, span.start, Shown::Space));
            }
            let kind = match span.kind {
                SpanKind::Number => Shown::Number,
                SpanKind::Function => Shown::Function,
                SpanKind::Mark => Shown::Mark,
                SpanKind::UnknownFunction | SpanKind::Unknown => Shown::Wrong,
                SpanKind::Name => {
                    let name = self.word(span.start, span.end);
                    if named.contains(&name) {
                        Shown::Named
                    } else if self.has_beneath()
                        && (BENEATH.contains(&name.as_str())
                            || name == THIS_CHANNEL
                            || name == LUMINANCE)
                    {
                        Shown::Beneath
                    } else if inputs.contains(&name) {
                        Shown::Input
                    } else {
                        Shown::Wrong
                    }
                }
            };
            pieces.push((span.start, span.end, kind));
            at = span.end;
        }
        if at < self.text.len() {
            pieces.push((at, self.text.len(), Shown::Space));
        }
        let mut shown = Vec::new();
        let mut placed = false;
        let text = |from: usize, to: usize| -> String { self.text[from..to].iter().collect() };
        for (start, end, kind) in pieces {
            if !placed && self.cursor <= start {
                shown.push((String::new(), Shown::Cursor));
                placed = true;
            }
            if !placed && self.cursor < end {
                shown.push((text(start, self.cursor), kind));
                shown.push((String::new(), Shown::Cursor));
                shown.push((text(self.cursor, end), kind));
                placed = true;
            } else {
                shown.push((text(start, end), kind));
            }
        }
        if !placed {
            shown.push((String::new(), Shown::Cursor));
        }
        shown
    }

    /// The text as [`Self::shown`] gives it, a list of stretches for each
    /// line.
    pub fn lines(&self, inputs: &[String]) -> Vec<Vec<(String, Shown)>> {
        let mut lines = vec![Vec::new()];
        for (text, kind) in self.shown(inputs) {
            let mut parts = text.split('\n');
            if let Some(first) = parts.next()
                && (!first.is_empty() || kind == Shown::Cursor)
            {
                lines
                    .last_mut()
                    .expect("a line")
                    .push((first.to_string(), kind));
            }
            for part in parts {
                lines.push(Vec::new());
                if !part.is_empty() {
                    lines
                        .last_mut()
                        .expect("a line")
                        .push((part.to_string(), kind));
                }
            }
        }
        lines
    }

    /// The name being typed: where it starts, and its letters before the
    /// cursor in lower case. `None` when the cursor is not at the end of a
    /// name.
    fn typing(&self) -> Option<(usize, String)> {
        let part =
            |character: &char| character.is_alphanumeric() || matches!(character, '_' | '.' | '@');
        // Not in the middle of a name, and not while text is selected: the
        // up and down arrows then move the selection's end.
        if self.selection().is_some() || self.text.get(self.cursor).is_some_and(part) {
            return None;
        }
        let mut start = self.cursor;
        while start > 0 && part(&self.text[start - 1]) {
            start -= 1;
        }
        let name: String = self.text[start..self.cursor].iter().collect();
        // A number is not a name.
        (!name.is_empty()
            && !name.starts_with(|first: char| first.is_ascii_digit() || first == '.'))
        .then(|| (start, name.to_lowercase()))
    }

    /// What the name being typed could be: functions, the picture beneath
    /// and the picture's inputs that start with it, a few at most. `labels`
    /// gives an input's name as a person reads it.
    pub fn completions(
        &self,
        inputs: &[String],
        label: &dyn Fn(&str) -> String,
    ) -> Vec<Completion> {
        let Some((_, typed)) = self.typing() else {
            return Vec::new();
        };
        let mut offered: Vec<Completion> = Vec::new();
        if self.has_beneath() {
            let beneath = [
                ("t", "the current channel of the picture beneath this layer"),
                ("r", "red of the picture beneath this layer"),
                ("g", "green of the picture beneath this layer"),
                ("b", "blue of the picture beneath this layer"),
                ("l", "luminance of the picture beneath this layer"),
            ];
            offered.extend(
                beneath
                    .iter()
                    .filter(|(name, _)| name.starts_with(&typed))
                    .map(|(name, note)| Completion {
                        insert: name.to_string(),
                        shown: name.to_string(),
                        note: note.to_string(),
                    }),
            );
        }
        offered.extend(
            inputs
                .iter()
                .filter(|input| input.starts_with(&typed))
                .map(|input| {
                    // Written as a person reads it where that is the role
                    // name in other capitals, as `OIII` is of `oiii`.
                    let read = label(input);
                    let insert = if read.to_lowercase() == *input {
                        read.clone()
                    } else {
                        input.clone()
                    };
                    Completion {
                        shown: insert.clone(),
                        insert,
                        note: format!("the {read} input, after its stretch"),
                    }
                }),
        );
        offered.extend(
            FUNCTION_HELP
                .iter()
                .filter(|help| help.name.starts_with(&typed))
                .map(|help| Completion {
                    insert: format!("{}(", help.name),
                    shown: help.form.to_string(),
                    note: help.gives.to_string(),
                }),
        );
        // A name already written out in full needs no offer of itself
        // alone.
        if offered.len() == 1 && offered[0].insert.to_lowercase() == typed {
            return Vec::new();
        }
        offered.truncate(OFFERED);
        offered
    }

    /// Writes `completion` in place of the name being typed.
    pub fn accept(&mut self, completion: &Completion) {
        let Some((start, _)) = self.typing() else {
            return;
        };
        self.record(false);
        self.anchor = None;
        self.text.drain(start..self.cursor);
        self.cursor = start;
        // A function's bracket is not written twice.
        let follows_bracket = self.text.get(self.cursor) == Some(&'(');
        let insert = match completion.insert.strip_suffix('(') {
            Some(name) if follows_bracket => name,
            _ => completion.insert.as_str(),
        };
        self.write(insert);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step() -> MathField {
        MathField::Step(uuid::Uuid::nil(), "rgb")
    }

    fn inputs() -> Vec<String> {
        ["ha", "oiii", "red", "ha@stars"]
            .iter()
            .map(|name| name.to_string())
            .collect()
    }

    fn label(input: &str) -> String {
        match input {
            "ha" => "Ha".to_string(),
            "oiii" => "OIII".to_string(),
            "red" => "R".to_string(),
            other => other.to_string(),
        }
    }

    #[test]
    fn text_is_changed_at_the_cursor() {
        let mut edit = MathEdit::new(step(), "t * 2");
        edit.step(-4);
        edit.insert(" +\t1");
        assert_eq!(edit.text(), "t + 1 * 2");
        edit.backspace(false);
        edit.delete();
        assert_eq!(edit.text(), "t + * 2");
        edit.jump(false);
        edit.step(-3);
        edit.insert("~");
        assert_eq!(edit.text(), "~t + * 2");
        edit.jump(true);
        edit.step(9);
        edit.backspace(true);
        assert_eq!(edit.text(), "~t + * ");
        edit.backspace(true);
        assert_eq!(edit.text(), "~t + ");
    }

    #[test]
    fn the_cursor_is_placed_at_a_character() {
        let mut edit = MathEdit::new(step(), "t * 2");
        edit.place(2);
        edit.insert("+ 1 ");
        assert_eq!(edit.text(), "t + 1 * 2");
        edit.place(99);
        edit.insert("!");
        assert_eq!(edit.text(), "t + 1 * 2!");
    }

    #[test]
    fn typing_replaces_the_selected_text() {
        let mut edit = MathEdit::new(step(), "Ha * OIII");
        edit.go(Move::Place(5), false);
        edit.go(Move::Jump(true), true);
        assert_eq!(edit.selected().as_deref(), Some("OIII"));
        edit.insert("r");
        assert_eq!(edit.text(), "Ha * r");
        assert_eq!(edit.selection(), None);
        // Shift with a move changes the selection, and a move without it
        // ends the selection at that side.
        edit.go(Move::Step(-1), true);
        edit.go(Move::Step(-2), true);
        assert_eq!(edit.selected().as_deref(), Some("* r"));
        edit.go(Move::Step(-1), false);
        assert_eq!((edit.cursor, edit.selection()), (3, None));
        edit.select_word(0);
        assert_eq!(edit.selected().as_deref(), Some("Ha"));
        assert!(edit.completions(&inputs(), &label).is_empty());
        assert_eq!(edit.cut().as_deref(), Some("Ha"));
        assert_eq!(edit.text(), " * r");
        edit.select_all();
        edit.backspace(false);
        assert_eq!(edit.text(), "");
        let mut lines = MathEdit::new(step(), "a = r\nmax(a, g)");
        lines.select_line(8);
        assert_eq!(lines.selected().as_deref(), Some("max(a, g)"));
        lines.select_word(9);
        assert_eq!(lines.selected().as_deref(), Some("("));
    }

    #[test]
    fn a_change_is_undone_and_made_again() {
        let mut edit = MathEdit::new(step(), "t");
        // Letters typed in a row are one change.
        for letter in [" ", "*", " ", "m", "a", "x"] {
            edit.insert(letter);
        }
        assert_eq!(edit.text(), "t * max");
        assert!(edit.undo());
        assert_eq!(edit.text(), "t * ");
        assert!(edit.redo());
        assert_eq!(edit.text(), "t * max");
        edit.select_all();
        edit.delete();
        assert_eq!(edit.text(), "");
        assert!(edit.undo());
        assert_eq!((edit.text().as_str(), edit.cursor), ("t * max", 7));
        // A change after an undo leaves nothing to make again.
        edit.backspace(true);
        assert!(!edit.redo());
        while edit.undo() {}
        assert_eq!(edit.text(), "t");
    }

    #[test]
    fn an_expression_has_several_lines() {
        let mut edit = MathEdit::new(step(), "p = Ha * OIII");
        edit.insert("\r\nq = p\rp ^ ~q");
        assert_eq!(edit.text(), "p = Ha * OIII\nq = p\np ^ ~q");
        // Up and down keep the place along the line, or the line's end.
        edit.line(false);
        assert_eq!(edit.cursor, "p = Ha * OIII\nq = p".chars().count());
        edit.line(false);
        assert_eq!(edit.cursor, 5);
        edit.line(false);
        assert_eq!(edit.cursor, 0);
        edit.line(true);
        edit.line(true);
        assert_eq!(edit.cursor, "p = Ha * OIII\nq = p\n".chars().count());
        edit.line(true);
        assert_eq!(edit.cursor, edit.text().chars().count());
        // Each line is its own row of stretches, the cursor in the last.
        let lines = edit.lines(&inputs());
        assert_eq!(lines.len(), 3);
        let text = |line: &Vec<(String, Shown)>| -> String {
            line.iter().map(|(text, _)| text.as_str()).collect()
        };
        assert_eq!(text(&lines[0]), "p = Ha * OIII");
        assert_eq!(text(&lines[1]), "q = p");
        assert_eq!(lines[2].last().unwrap().1, Shown::Cursor);
        // An empty line is kept.
        let empty = MathEdit::new(step(), "a\n\nb");
        assert_eq!(empty.lines(&inputs()).len(), 3);
    }

    #[test]
    fn each_stretch_is_shown_as_what_it_is_with_the_cursor_in_place() {
        let mut edit = MathEdit::new(step(), "m = max(Ha, 2); m * nii + $T # blur(r)");
        edit.jump(false);
        edit.step(9);
        let shown = edit.shown(&inputs());
        let kinds: Vec<(&str, Shown)> = shown
            .iter()
            .filter(|(_, kind)| *kind != Shown::Space)
            .map(|(text, kind)| (text.as_str(), *kind))
            .collect();
        use Shown::*;
        assert_eq!(
            kinds,
            [
                ("m", Named),
                ("=", Mark),
                ("max", Function),
                ("(", Mark),
                ("H", Input),
                ("", Cursor),
                ("a", Input),
                (",", Mark),
                ("2", Number),
                (")", Mark),
                (";", Mark),
                ("m", Named),
                ("*", Mark),
                ("nii", Wrong),
                ("+", Mark),
                ("$T", Beneath),
                ("#", Wrong),
                ("blur", Wrong),
                ("(", Mark),
                ("r", Beneath),
                (")", Mark),
            ]
        );
        // A mask has no picture beneath, so `r` there is no name it knows.
        let mask = MathEdit::new(MathField::Mask(uuid::Uuid::nil()), "r * Ha");
        assert_eq!(mask.shown(&inputs())[0], ("r".to_string(), Wrong));
        // The cursor at the end.
        assert_eq!(mask.shown(&inputs()).last().unwrap().1, Cursor);
    }

    #[test]
    fn the_name_being_typed_is_completed() {
        let mut edit = MathEdit::new(step(), "m");
        let offered = edit.completions(&inputs(), &label);
        let shown: Vec<&str> = offered.iter().map(|offer| offer.shown.as_str()).collect();
        assert_eq!(
            shown,
            [
                "min(a, b, ...)",
                "max(a, b, ...)",
                "mean(a, b, ...)",
                "mtf(midtones, x)"
            ]
        );
        edit.accept(&offered[3]);
        assert_eq!(edit.text(), "mtf(");
        edit.insert("0.3, h");
        let offered = edit.completions(&inputs(), &label);
        let inserts: Vec<&str> = offered.iter().map(|offer| offer.insert.as_str()).collect();
        // The input as a person reads it, and by its role name where the
        // label is not that name; then the function that starts the same.
        assert_eq!(inserts, ["Ha", "ha@stars", "hue("]);
        edit.accept(&offered[0]);
        assert_eq!(edit.text(), "mtf(0.3, Ha");
        // `r` is the picture beneath and the start of red, written `red`.
        let red = MathEdit::new(step(), "r");
        let inserts: Vec<String> = red
            .completions(&inputs(), &label)
            .into_iter()
            .map(|offer| offer.insert)
            .collect();
        assert_eq!(inserts, ["r", "red", "range(", "rescale("]);
        // Nothing is offered for a number, in the middle of a name, or for
        // a name written in full with nothing else to offer.
        assert!(MathEdit::new(step(), "2")
            .completions(&inputs(), &label)
            .is_empty());
        assert!(MathEdit::new(step(), "oiii")
            .completions(&inputs(), &label)
            .is_empty());
        let mut middle = MathEdit::new(step(), "ha");
        middle.step(-1);
        assert!(middle.completions(&inputs(), &label).is_empty());
        // A function before a bracket already there takes no second one.
        let mut before = MathEdit::new(step(), "mi(r, g)");
        before.jump(false);
        before.step(2);
        let offered = before.completions(&inputs(), &label);
        before.accept(&offered[0]);
        assert_eq!(before.text(), "min(r, g)");
    }
}
