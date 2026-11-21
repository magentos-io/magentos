//! Every style the console uses, in one place.

use ratatui::style::{Color, Modifier, Style};

/// Styles by role, so a screen never picks a color itself.
#[derive(Clone, Copy, Debug)]
pub struct Theme {
    pub text: Style,
    pub dim: Style,
    pub accent: Style,
    pub ok: Style,
    pub warn: Style,
    pub danger: Style,
    /// The selected row.
    pub selected: Style,
    /// The header and footer bars.
    pub bar: Style,
    /// The product badge in the header.
    pub badge: Style,
    /// Border of the focused pane.
    pub focus: Style,
    /// The `◆` beside operations that count as interventions.
    pub mark: Style,
}

impl Theme {
    /// Colors from the design canvas, or none when `NO_COLOR` is set.
    pub fn from_env() -> Self {
        if std::env::var_os("NO_COLOR").is_some_and(|value| !value.is_empty()) {
            Self::plain()
        } else {
            Self::default()
        }
    }

    /// Modifiers only, for terminals and people that want no color.
    pub fn plain() -> Self {
        let none = Style::new();
        Self {
            text: none,
            dim: none.add_modifier(Modifier::DIM),
            accent: none.add_modifier(Modifier::BOLD),
            ok: none,
            warn: none.add_modifier(Modifier::BOLD),
            danger: none.add_modifier(Modifier::BOLD | Modifier::UNDERLINED),
            selected: none.add_modifier(Modifier::REVERSED),
            bar: none.add_modifier(Modifier::REVERSED),
            badge: none.add_modifier(Modifier::BOLD | Modifier::REVERSED),
            focus: none.add_modifier(Modifier::BOLD),
            mark: none.add_modifier(Modifier::BOLD),
        }
    }

    /// The style for a task or change state.
    pub fn status(&self, status: &str) -> Style {
        match status {
            "claimed" | "running" | "validating" => self.accent,
            "change_proposed" | "proposed" | "validated" => self.warn,
            "completed" | "integrated" => self.ok,
            "failed" | "rejected" => self.danger,
            "blocked" | "stale" => self.warn,
            _ => self.text,
        }
    }
}

impl Default for Theme {
    fn default() -> Self {
        const TEXT: Color = Color::Rgb(0xD6, 0xDA, 0xE1);
        const DIM: Color = Color::Rgb(0x8B, 0x93, 0xA1);
        const BLUE: Color = Color::Rgb(0x7F, 0xA6, 0xF5);
        const GREEN: Color = Color::Rgb(0x9E, 0xCE, 0x6A);
        const AMBER: Color = Color::Rgb(0xE5, 0xB5, 0x67);
        const RED: Color = Color::Rgb(0xF7, 0x76, 0x8E);
        const ORANGE: Color = Color::Rgb(0xF2, 0x9B, 0x62);
        const SELECTED: Color = Color::Rgb(0x1E, 0x26, 0x33);
        const BAR: Color = Color::Rgb(0x16, 0x1B, 0x22);
        const INK: Color = Color::Rgb(0x0E, 0x11, 0x16);
        Self {
            text: Style::new().fg(TEXT),
            dim: Style::new().fg(DIM),
            accent: Style::new().fg(BLUE),
            ok: Style::new().fg(GREEN),
            warn: Style::new().fg(AMBER),
            danger: Style::new().fg(RED),
            selected: Style::new().bg(SELECTED).fg(Color::White),
            bar: Style::new().bg(BAR).fg(TEXT),
            badge: Style::new().bg(BLUE).fg(INK).add_modifier(Modifier::BOLD),
            focus: Style::new().fg(BLUE),
            mark: Style::new().fg(ORANGE),
        }
    }
}
