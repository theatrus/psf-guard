//! What an input's name says about it.
//!
//! An input is a channel stack, named by its role (`red`, `ha`), or an
//! input a tool made from a stack, named by the stack and how it was made:
//! `ha@stars` is the stars a star removal took out of H-alpha, and
//! `ha@line` is H-alpha with its continuum subtracted. A group of inputs is
//! named the same way, from its group of stacks: `rgb@stars`.
//!
//! A star removal can keep more of what it takes out as inputs of their
//! own, beside the stars: `ha@halos` is the bright stars' halos,
//! `ha@spikes` their diffraction spikes and `ha@galaxies` the galaxies.
//! [`InputName::is_taken_out`] is true of the stars and of each of these.
//!
//! `ha@sum` is the sum of a picture's narrowband lines, its luminance from
//! the lines ([`crate::line_sum`]). It is named for H-alpha, the line whose
//! level it is brought to and whose set of stacks it belongs to, though
//! every line of that set is in it.
//!
//! A picture can have several stacks of one channel, such as an H-alpha
//! stack of 60 s frames and one of 300 s frames. The first is named by its
//! role alone, `ha`, and each further one by its role and its number among
//! them: `ha.2`, `ha.3`. The stacks with one number are a set: `red.2`,
//! `green.2` and `blue.2` are the group `rgb.2`, as `red`, `green` and
//! `blue` are `rgb`. What a tool makes from a numbered stack is named the
//! same way: `ha.2@stars`.
//!
//! Code asks these questions through [`InputName`] and never reads a
//! name's suffix itself, so an input made a new way is added here once.

/// How an input was made from a channel stack.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Made {
    /// The stars a star removal took out of the stack.
    Stars,
    /// The stack's emission line with the continuum under it subtracted.
    Line,
    /// The narrowband lines of the stack's set added together, brought to
    /// the stack's level: the stack is H-alpha.
    Sum,
    /// The halos of the bright stars a star removal took out of the stack,
    /// kept apart from the stars.
    Halos,
    /// The diffraction spikes of the stars a star removal took out of the
    /// stack, kept apart from the stars.
    Spikes,
    /// The galaxies a star removal took out of the stack.
    Galaxies,
}

impl Made {
    pub const ALL: [Made; 6] = [
        Made::Stars,
        Made::Line,
        Made::Sum,
        Made::Halos,
        Made::Spikes,
        Made::Galaxies,
    ];

    /// What a star removal can keep apart from the stars it takes out, in
    /// the order a picture lists them.
    pub const PARTS: [Made; 3] = [Made::Halos, Made::Spikes, Made::Galaxies];

    /// What follows the stack's name in the input's name.
    pub fn suffix(self) -> &'static str {
        match self {
            Made::Stars => "@stars",
            Made::Line => "@line",
            Made::Sum => "@sum",
            Made::Halos => "@halos",
            Made::Spikes => "@spikes",
            Made::Galaxies => "@galaxies",
        }
    }

    /// The input's kind as one lower-case word: `stars`, `halos`. A file
    /// of the input is named with it, and a label ends with it.
    pub fn word(self) -> &'static str {
        &self.suffix()[1..]
    }

    /// The same word with a capital, to start a label: `Halos`.
    pub fn title(self) -> &'static str {
        match self {
            Made::Stars => "Stars",
            Made::Line => "Line",
            Made::Sum => "Sum",
            Made::Halos => "Halos",
            Made::Spikes => "Spikes",
            Made::Galaxies => "Galaxies",
        }
    }

    /// Whether a star removal took this out of the stack: the stars, or
    /// one of [`Self::PARTS`].
    pub fn is_taken_out(self) -> bool {
        self == Made::Stars || Self::PARTS.contains(&self)
    }
}

/// The questions a name of an input, or of a group of inputs, answers.
pub trait InputName {
    /// How the input was made from a stack, with the stack's name (or, for
    /// a group, the group of stacks'). `None` for a stack.
    fn made(&self) -> Option<(&str, Made)>;

    /// Whether these are the stars a star removal took out of a stack.
    fn is_stars(&self) -> bool {
        matches!(self.made(), Some((_, Made::Stars)))
    }

    /// Whether this is a stack's line with its continuum subtracted.
    fn is_line(&self) -> bool {
        matches!(self.made(), Some((_, Made::Line)))
    }

    /// Whether this is the sum of a set's narrowband lines.
    fn is_sum(&self) -> bool {
        matches!(self.made(), Some((_, Made::Sum)))
    }

    /// The stack these stars were taken out of. `None` for anything else.
    fn stars_of(&self) -> Option<&str> {
        self.made()
            .filter(|(_, made)| *made == Made::Stars)
            .map(|(stack, _)| stack)
    }

    /// Whether a star removal took this out of a stack: its stars, or
    /// their halos, their spikes or the galaxies kept apart from them.
    fn is_taken_out(&self) -> bool {
        self.taken_out_of().is_some()
    }

    /// The stack a star removal took this out of, for the stars and for
    /// each part kept apart from them. `None` for anything else.
    fn taken_out_of(&self) -> Option<&str> {
        self.made()
            .filter(|(_, made)| made.is_taken_out())
            .map(|(stack, _)| stack)
    }

    /// Whether this is a part a star removal kept apart from the stars:
    /// halos, spikes or galaxies.
    fn is_star_part(&self) -> bool {
        matches!(self.made(), Some((_, made)) if Made::PARTS.contains(&made))
    }

    /// The stack this line was made from. `None` for anything else.
    fn line_of(&self) -> Option<&str> {
        self.made()
            .filter(|(_, made)| *made == Made::Line)
            .map(|(stack, _)| stack)
    }

    /// The stack the input was made from. `None` for a stack.
    fn made_from(&self) -> Option<&str> {
        self.made().map(|(stack, _)| stack)
    }

    /// Whether the name is a channel stack's: nothing follows the stack's
    /// name in it.
    fn is_stack(&self) -> bool;

    /// The stack the name belongs to: the stack itself, the stack an input
    /// was made from, or the stack whose state a store's plane holds.
    fn stack(&self) -> &str;

    /// The stack the input is or was made from, and the suffix that says
    /// how it was made, empty for a stack.
    fn stack_and_suffix(&self) -> (&str, &'static str);

    /// The stack's role and its number among the stacks of that role:
    /// `("ha", 1)` for `ha` and for `ha@stars`, `("ha", 2)` for `ha.2` and
    /// for `ha.2@line`. For a group of stacks, the group's name and the
    /// number of its set: `("rgb", 2)` for `rgb.2@stars`. A number that
    /// does not read as one from 2 up is part of the name.
    fn role_and_number(&self) -> (&str, u32) {
        let stack = self.stack();
        match stack.rsplit_once('.') {
            Some((role, number)) if !role.is_empty() => match number.parse::<u32>() {
                // No name is written with a 1, or with a number that does
                // not round-trip, such as `ha.02`.
                Ok(parsed) if parsed >= 2 && parsed.to_string() == number => (role, parsed),
                _ => (stack, 1),
            },
            _ => (stack, 1),
        }
    }

    /// The stack's role, without its number: `ha` for `ha.2@stars`.
    fn role(&self) -> &str {
        self.role_and_number().0
    }

    /// Whether the name is an input's: a stack, or an input made from one.
    /// A store names its other planes after an input too, such as an
    /// input's state after a step; those are no inputs.
    fn is_input(&self) -> bool;
}

impl InputName for str {
    fn made(&self) -> Option<(&str, Made)> {
        Made::ALL
            .into_iter()
            .find_map(|made| Some((self.strip_suffix(made.suffix())?, made)))
    }

    fn is_stack(&self) -> bool {
        !self.contains('@')
    }

    fn stack(&self) -> &str {
        self.split('@').next().unwrap_or(self)
    }

    fn stack_and_suffix(&self) -> (&str, &'static str) {
        match self.made() {
            Some((stack, made)) => (stack, made.suffix()),
            None => (self, ""),
        }
    }

    fn is_input(&self) -> bool {
        match self.made() {
            Some((stack, _)) => stack.is_stack(),
            None => self.is_stack(),
        }
    }
}

/// The name of stack `number` of the channel `role`, counted from 1: the
/// role alone for the first, and the role with the number for the others.
/// A group's set is named the same way from the group's name.
pub fn numbered(role: &str, number: u32) -> String {
    if number <= 1 {
        role.to_string()
    } else {
        format!("{role}.{number}")
    }
}

/// The name of the input `made` from the stack `stack`.
pub fn made_input(stack: &str, made: Made) -> String {
    format!("{stack}{}", made.suffix())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_says_what_its_input_is() {
        assert_eq!("ha".made(), None);
        assert!("ha".is_input() && !"ha".is_stars() && !"ha".is_line());
        assert_eq!("ha@stars".stars_of(), Some("ha"));
        assert_eq!("ha@stars".line_of(), None);
        assert_eq!("oiii@line".made_from(), Some("oiii"));
        assert_eq!("rgb@stars".stack_and_suffix(), ("rgb", "@stars"));
        assert_eq!("red".stack_and_suffix(), ("red", ""));
        assert_eq!(made_input("ha", Made::Line), "ha@line");
        assert_eq!(made_input("ha.2", Made::Sum), "ha.2@sum");
        assert!("ha@sum".is_sum() && "ha@sum".is_input() && !"ha@sum".is_line());
        assert_eq!("ha.2@sum".role_and_number(), ("ha", 2));
        assert_eq!("ha@sum".made_from(), Some("ha"));
        // A plane of an input's state, or of its stars' state, is no input.
        assert!("ha@stars".is_input() && "ha@line".is_input());
        assert!(!"ha@stretched".is_input());
        assert!(!"ha@3f2a".is_input() && !"ha@3f2a@stars".is_input());
        assert!("ha".is_stack() && !"ha@stars".is_stack());
        assert_eq!("ha@stars@3f2a".stack(), "ha");
        // A further stack of a channel carries its number.
        assert_eq!("ha".role_and_number(), ("ha", 1));
        assert_eq!("ha.2".role_and_number(), ("ha", 2));
        assert_eq!("ha.2@stars".role_and_number(), ("ha", 2));
        assert_eq!("rgb.3@stars".role_and_number(), ("rgb", 3));
        assert_eq!("ha.2@line".stack(), "ha.2");
        assert_eq!("ha.2@line".role(), "ha");
        assert_eq!("ha.2@line".line_of(), Some("ha.2"));
        assert!("ha.2".is_stack() && "ha.2@stars".is_input());
        // Only a number from 2 up, written plainly, is one.
        assert_eq!("ha.1".role_and_number(), ("ha.1", 1));
        assert_eq!("ha.02".role_and_number(), ("ha.02", 1));
        assert_eq!("ha.x".role_and_number(), ("ha.x", 1));
        assert_eq!(numbered("ha", 1), "ha");
        assert_eq!(numbered("ha", 2), "ha.2");
        assert_eq!(numbered("rgb", 2), "rgb.2");
        // What a star removal keeps apart from the stars is an input too.
        assert_eq!("ha@halos".made(), Some(("ha", Made::Halos)));
        assert!("ha@halos".is_input() && "rgb.2@galaxies".is_input());
        assert!("ha@spikes".is_taken_out() && "ha@stars".is_taken_out());
        assert!("ha@spikes".is_star_part() && !"ha@stars".is_star_part());
        assert!(!"ha@spikes".is_stars() && !"ha@line".is_taken_out());
        assert_eq!("ha.2@galaxies".taken_out_of(), Some("ha.2"));
        assert_eq!("ha@halos".stars_of(), None);
        assert_eq!(made_input("ha", Made::Spikes), "ha@spikes");
        assert_eq!(
            (Made::Halos.word(), Made::Halos.title()),
            ("halos", "Halos")
        );
        // Through a String or a reference to one.
        let owned = String::from("red@stars");
        let borrowed: &String = &owned;
        assert!(owned.is_stars() && borrowed.is_stars());
    }
}
