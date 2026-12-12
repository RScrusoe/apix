//! The only place that names colors, font sizes, spacing and radii. Everything else asks the
//! `Theme` for a semantic token.

use apix_core::Method;
use apix_format::Token;
use rune::{Color, Family, TextStyle};
use rune_kit::{Kit, PaletteFocus, PaletteSeed};

pub mod space {
    pub const XS: f32 = 4.0;
    pub const SM: f32 = 8.0;
    pub const MD: f32 = 12.0;
    pub const LG: f32 = 16.0;
    pub const XL: f32 = 24.0;
    /// Height of the integrated titlebar: the top bar of the left-most pane.
    pub const TITLEBAR: f32 = 60.0;
}

pub mod radius {
    pub const SM: f32 = 4.0;
    pub const MD: f32 = 6.0;
    pub const LG: f32 = 10.0;
    pub const PILL: f32 = 999.0;
}

pub mod font {
    use super::*;

    pub const UI: TextStyle = TextStyle::new(13.0, 400.0).lh(18.0);
    pub const UI_MEDIUM: TextStyle = TextStyle::new(13.0, 500.0).lh(18.0);
    pub const SMALL: TextStyle = TextStyle::new(12.0, 400.0).lh(16.0);
    pub const SMALL_MEDIUM: TextStyle = TextStyle::new(12.0, 500.0).lh(16.0);
    pub const TITLE: TextStyle = TextStyle::new(15.0, 600.0).lh(20.0).tracking(-0.1);
    pub const PILL: TextStyle = TextStyle::new(12.0, 600.0).lh(16.0).tracking(0.3);
    pub const MONO: TextStyle = TextStyle::new(12.5, 400.0)
        .lh(18.0)
        .family(Family::SystemMono);
    pub const MONO_URL: TextStyle = TextStyle::new(13.5, 400.0)
        .lh(20.0)
        .family(Family::SystemMono);
    pub const NUMERIC: TextStyle = TextStyle::new(12.0, 500.0).lh(16.0).features("'tnum' 1");
    pub const TAG: TextStyle = TextStyle::new(9.5, 700.0).lh(12.0).tracking(0.4);
    pub const KEYCAP: TextStyle = TextStyle::new(11.5, 500.0).lh(16.0).features("'tnum' 1");

    /// Advance of one monospace glyph in points, for sizing horizontal scroll extents.
    pub const MONO_ADVANCE: f32 = MONO.size * 0.6;
}

#[derive(Clone, Copy)]
pub struct MethodColors {
    pub get: Color,
    pub post: Color,
    pub put: Color,
    pub patch: Color,
    pub delete: Color,
    pub other: Color,
}

#[derive(Clone, Copy)]
pub struct StatusColors {
    pub success: Color,
    pub redirect: Color,
    pub client_error: Color,
    pub server_error: Color,
    pub other: Color,
}

#[derive(Clone, Copy)]
pub struct SyntaxColors {
    pub plain: Color,
    pub key: Color,
    pub string: Color,
    pub number: Color,
    pub literal: Color,
    pub punct: Color,
    pub tag: Color,
    pub attr: Color,
    pub comment: Color,
    pub error: Color,
}

#[derive(Clone, Copy)]
pub struct TimingColors {
    pub dns: Color,
    pub connect: Color,
    pub tls: Color,
    pub ttfb: Color,
    pub download: Color,
}

// Tokens the first milestone does not paint yet stay defined so the palette is complete.
#[allow(dead_code)]
#[derive(Clone, Copy)]
pub struct Theme {
    pub dark: bool,
    pub bg: Color,
    pub surface: Color,
    pub surface_raised: Color,
    pub border: Color,
    pub text: Color,
    pub text_muted: Color,
    pub text_faint: Color,
    pub accent: Color,
    pub on_accent: Color,
    pub focus_ring: Color,
    pub success: Color,
    pub warn: Color,
    pub error: Color,
    pub info: Color,
    pub selection: Color,
    pub hover: Color,
    pub scrim: Color,
    pub method: MethodColors,
    pub status: StatusColors,
    pub syntax: SyntaxColors,
    pub timing: TimingColors,
}

fn hex(literal: &str) -> Color {
    rune::color::hex(literal).unwrap_or_else(|| panic!("bad color literal {literal}"))
}

impl Theme {
    pub fn dark() -> Self {
        let success = hex("#46c98b");
        let warn = hex("#f2a93b");
        let error = hex("#f2555a");
        let info = hex("#5aa9ff");
        let accent = hex("#7c83ff");
        let text = hex("#ececf0");
        let text_muted = hex("#9a9aa6");
        let text_faint = hex("#62626d");
        Self {
            dark: true,
            bg: hex("#0b0b0d"),
            surface: hex("#111114"),
            surface_raised: hex("#18181c"),
            border: hex("#24242a"),
            text,
            text_muted,
            text_faint,
            accent,
            on_accent: hex("#0b0b0d"),
            focus_ring: hex("#8b92ff"),
            success,
            warn,
            error,
            info,
            selection: accent.alpha(0.28),
            hover: hex("#ffffff").alpha(0.05),
            scrim: hex("#000000").alpha(0.55),
            method: MethodColors {
                get: success,
                post: warn,
                put: info,
                patch: hex("#b48bff"),
                delete: error,
                other: text_muted,
            },
            status: StatusColors {
                success,
                redirect: info,
                client_error: warn,
                server_error: error,
                other: text_muted,
            },
            syntax: SyntaxColors {
                plain: text,
                key: hex("#8fb4ff"),
                string: hex("#98d8a3"),
                number: hex("#f0b36b"),
                literal: hex("#d79bff"),
                punct: hex("#7b7b88"),
                tag: hex("#ff8fa0"),
                attr: hex("#f0b36b"),
                comment: text_faint,
                error,
            },
            timing: TimingColors {
                dns: hex("#7aa2ff"),
                connect: hex("#b48bff"),
                tls: hex("#ff8fc2"),
                ttfb: warn,
                download: success,
            },
        }
    }

    #[allow(dead_code)]
    /// Placeholder until a light mode is designed; keeps every token defined and legible.
    pub fn light() -> Self {
        let success = hex("#1f9d62");
        let warn = hex("#c77a0a");
        let error = hex("#d8353b");
        let info = hex("#2573d9");
        let accent = hex("#4f56e8");
        let text = hex("#17171c");
        let text_muted = hex("#5d5d69");
        let text_faint = hex("#9a9aa6");
        Self {
            dark: false,
            bg: hex("#fafafb"),
            surface: hex("#ffffff"),
            surface_raised: hex("#f2f2f5"),
            border: hex("#e2e2e8"),
            text,
            text_muted,
            text_faint,
            accent,
            on_accent: hex("#ffffff"),
            focus_ring: hex("#5a61f0"),
            success,
            warn,
            error,
            info,
            selection: accent.alpha(0.18),
            hover: hex("#000000").alpha(0.05),
            scrim: hex("#000000").alpha(0.25),
            method: MethodColors {
                get: success,
                post: warn,
                put: info,
                patch: hex("#8a56e0"),
                delete: error,
                other: text_muted,
            },
            status: StatusColors {
                success,
                redirect: info,
                client_error: warn,
                server_error: error,
                other: text_muted,
            },
            syntax: SyntaxColors {
                plain: text,
                key: hex("#2f5fd0"),
                string: hex("#1a7f45"),
                number: hex("#b3560b"),
                literal: hex("#8a3fc4"),
                punct: hex("#8a8a96"),
                tag: hex("#c42b4a"),
                attr: hex("#b3560b"),
                comment: text_faint,
                error,
            },
            timing: TimingColors {
                dns: hex("#4a78e0"),
                connect: hex("#8a56e0"),
                tls: hex("#d6458f"),
                ttfb: warn,
                download: success,
            },
        }
    }

    pub fn method_color(&self, method: &Method) -> Color {
        match method {
            Method::Get => self.method.get,
            Method::Post => self.method.post,
            Method::Put => self.method.put,
            Method::Patch => self.method.patch,
            Method::Delete => self.method.delete,
            Method::Head | Method::Options | Method::Other(_) => self.method.other,
        }
    }

    pub fn status_color(&self, status: u16) -> Color {
        match status {
            200..=299 => self.status.success,
            300..=399 => self.status.redirect,
            400..=499 => self.status.client_error,
            500..=599 => self.status.server_error,
            _ => self.status.other,
        }
    }

    pub fn token_color(&self, token: Token) -> Color {
        let syntax = &self.syntax;
        match token {
            Token::Plain => syntax.plain,
            Token::Key => syntax.key,
            Token::String => syntax.string,
            Token::Number => syntax.number,
            Token::Literal => syntax.literal,
            Token::Punct => syntax.punct,
            Token::Tag => syntax.tag,
            Token::Attr => syntax.attr,
            Token::Comment => syntax.comment,
            Token::Error => syntax.error,
        }
    }

    /// The component kit the few kit widgets (spinner) are drawn with, seeded from this theme.
    pub fn to_kit(self) -> Kit {
        let seed = PaletteSeed {
            bg: self.bg,
            fg: self.text,
            accent: self.accent,
        };
        let mut kit = Kit::from_palette_focus(seed, PaletteFocus::Custom(self.focus_ring));
        kit.c.layer_01 = self.surface;
        kit.c.layer_02 = self.surface_raised;
        kit.c.text_base = self.text;
        kit.c.text_muted = self.text_muted;
        kit.c.text_faint = self.text_faint;
        kit.c.border_base = self.border;
        kit.c.border_focus = self.focus_ring;
        kit.c.hover = self.hover;
        kit
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use super::*;

    fn rust_files(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
        for entry in fs::read_dir(dir).expect("read src dir") {
            let path = entry.expect("dir entry").path();
            if path.is_dir() {
                rust_files(&path, out);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                out.push(path);
            }
        }
    }

    fn hex_literals(source: &str) -> Vec<String> {
        let mut found = Vec::new();
        let chars: Vec<char> = source.chars().collect();
        for (at, _) in chars.iter().enumerate().filter(|(_, c)| **c == '#') {
            let digits: String = chars[at + 1..]
                .iter()
                .take_while(|c| c.is_ascii_hexdigit())
                .collect();
            let next = chars.get(at + 1 + digits.len());
            let ends_cleanly = next.is_none_or(|c| !c.is_alphanumeric() && *c != '_');
            if matches!(digits.len(), 3 | 4 | 6 | 8) && ends_cleanly {
                found.push(format!("#{digits}"));
            }
        }
        found
    }

    #[test]
    fn hex_color_literals_live_only_in_theme_rs() {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        rust_files(&src, &mut files);
        let offenders: Vec<String> = files
            .iter()
            .filter(|path| path.file_name().is_some_and(|name| name != "theme.rs"))
            .flat_map(|path| {
                let source = fs::read_to_string(path).expect("read source");
                hex_literals(&source)
                    .into_iter()
                    .map(move |hit| format!("{}: {hit}", path.display()))
            })
            .collect();
        assert!(
            offenders.is_empty(),
            "hex literals outside theme.rs: {offenders:?}"
        );
    }

    #[test]
    fn the_literal_scanner_flags_colors_and_ignores_attributes() {
        assert_eq!(hex_literals("fill(\"#1a2b3c\")"), vec!["#1a2b3c"]);
        assert!(hex_literals("#[derive(Clone)] #![deny(warnings)]").is_empty());
        assert!(hex_literals("see issue #123456789").is_empty());
    }

    #[test]
    fn status_colors_follow_the_class() {
        let theme = Theme::dark();
        assert_eq!(theme.status_color(204), theme.status.success);
        assert_eq!(theme.status_color(301), theme.status.redirect);
        assert_eq!(theme.status_color(404), theme.status.client_error);
        assert_eq!(theme.status_color(503), theme.status.server_error);
        assert_eq!(theme.status_color(0), theme.status.other);
    }

    #[test]
    fn methods_map_to_their_accent_and_unknown_ones_are_muted() {
        let theme = Theme::dark();
        assert_eq!(theme.method_color(&Method::Delete), theme.method.delete);
        assert_eq!(
            theme.method_color(&Method::Other("PURGE".into())),
            theme.method.other
        );
        assert_eq!(theme.method_color(&Method::Head), theme.method.other);
    }

    #[test]
    fn every_syntax_token_has_a_color_in_both_themes() {
        let tokens = [
            Token::Plain,
            Token::Key,
            Token::String,
            Token::Number,
            Token::Literal,
            Token::Punct,
            Token::Tag,
            Token::Attr,
            Token::Comment,
            Token::Error,
        ];
        for theme in [Theme::dark(), Theme::light()] {
            for token in tokens {
                let _ = theme.token_color(token);
            }
        }
    }

    #[test]
    fn the_kit_takes_its_surfaces_from_the_theme() {
        let theme = Theme::dark();
        let kit = theme.to_kit();
        assert!(kit.dark);
        assert_eq!(kit.c.layer_01, theme.surface);
    }
}
