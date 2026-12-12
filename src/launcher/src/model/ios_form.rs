//! Which form Build > iOS makes (launcher contract v2, "iOS game folders"): the game folder the
//! mobile launcher plays, or the app (`.ipa`) as before. Asked once and remembered.

use crate::constants::ios as c;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Form {
    /// nothing chosen: Build > iOS asks
    #[default]
    Unset,
    /// `<name>.nxrsgame`, for nxrs mobile (`--ios-layout folder`)
    Folder,
    /// `<name>.ipa`
    App,
}

impl Form {
    pub fn from_token(token: &str) -> Form {
        match token.trim() {
            c::FORM_FOLDER => Form::Folder,
            c::FORM_APP => Form::App,
            _ => Form::Unset,
        }
    }

    /// How the choice is saved; None while nothing is chosen.
    pub fn token(self) -> Option<&'static str> {
        match self {
            Form::Unset => None,
            Form::Folder => Some(c::FORM_FOLDER),
            Form::App => Some(c::FORM_APP),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_form_is_saved_by_its_word_and_anything_else_asks() {
        for form in [Form::Folder, Form::App] {
            assert_eq!(Form::from_token(form.token().unwrap_or_default()), form);
        }
        assert_eq!(Form::Unset.token(), None);
        assert_eq!(Form::from_token(""), Form::Unset);
        assert_eq!(Form::from_token("ipa"), Form::Unset);
        assert_eq!(Form::from_token(" folder "), Form::Folder);
    }
}
