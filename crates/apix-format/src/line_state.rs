/// Lexer state at the start of a line, so multi-line constructs highlight correctly
/// without lexing from the top of the document.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum LineState {
    #[default]
    Normal,
    JsonString,
    Comment,
    Cdata,
    Tag {
        quote: Option<u8>,
        raw: Option<RawElement>,
    },
    Raw(RawElement),
}

/// Elements whose content is not markup and must not be lexed as tags.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RawElement {
    Script,
    Style,
}

impl RawElement {
    pub(crate) fn from_tag_name(name: &[u8]) -> Option<Self> {
        if name.eq_ignore_ascii_case(b"script") {
            Some(Self::Script)
        } else if name.eq_ignore_ascii_case(b"style") {
            Some(Self::Style)
        } else {
            None
        }
    }

    pub(crate) fn tag_name(self) -> &'static [u8] {
        match self {
            Self::Script => b"script",
            Self::Style => b"style",
        }
    }
}
