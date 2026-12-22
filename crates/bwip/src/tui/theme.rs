//! Palettes de DESIGN.md. « auto » garde les couleurs du terminal (ANSI), les autres sont en
//! truecolor et peignent le fond.

use ratatui::style::Color;

use crate::store::Palette;

#[derive(Debug, Clone, Copy)]
pub struct Theme {
    pub bg: Color,
    pub ink: Color,
    pub muted: Color,
    pub line: Color,
    pub down: Color,
    pub up: Color,
    pub lat: Color,
    pub bad: Color,
    pub ok: Color,
}

const fn rgb(hex: u32) -> Color {
    Color::Rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

pub fn theme(p: Palette) -> Theme {
    match p {
        Palette::Auto => Theme {
            bg: Color::Reset,
            ink: Color::Reset,
            muted: Color::DarkGray,
            line: Color::DarkGray,
            down: Color::Green,
            up: Color::Magenta,
            lat: Color::Yellow,
            bad: Color::Red,
            ok: Color::Green,
        },
        Palette::Craie => Theme {
            bg: rgb(0xf4f7fb),
            ink: rgb(0x182135),
            muted: rgb(0x596475),
            line: rgb(0xbcc5d1),
            down: rgb(0x007a3a),
            up: rgb(0xad36a7),
            lat: rgb(0xc26f00),
            bad: rgb(0xcc2823),
            ok: rgb(0x007a3a),
        },
        Palette::Nuit => Theme {
            bg: rgb(0x0b0f18),
            ink: rgb(0xdde6ee),
            muted: rgb(0x94a0ae),
            line: rgb(0x353d4d),
            down: rgb(0x59d38c),
            up: rgb(0xee80d8),
            lat: rgb(0xf9b64f),
            bad: rgb(0xfd7562),
            ok: rgb(0x59d38c),
        },
        Palette::Ambre => Theme {
            bg: rgb(0x120c07),
            ink: rgb(0xffc05a),
            muted: rgb(0xb68852),
            line: rgb(0x583b1d),
            down: rgb(0xffc05a),
            up: rgb(0xdb9152),
            lat: rgb(0xfce39f),
            bad: rgb(0xfc7756),
            ok: rgb(0xffc05a),
        },
    }
}
