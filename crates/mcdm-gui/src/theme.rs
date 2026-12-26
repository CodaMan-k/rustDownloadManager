use iced::widget::{button, container, progress_bar};
use iced::{Border, Color, Shadow, Theme};
use mcdm_core::models::DownloadState;

#[derive(Debug, Clone, Copy)]
pub struct Palette {
    pub bg: Color,
    pub surface: Color,
    pub surface_alt: Color,
    pub sidebar: Color,
    pub border: Color,
    pub text: Color,
    pub muted: Color,
    pub accent: Color,
    pub accent_2: Color,
    pub ok: Color,
    pub warn: Color,
    pub err: Color,
    pub selected: Color,
}

pub fn palette(dark: bool) -> Palette {
    if dark {
        Palette {
            bg: Color::from_rgb8(0x0f, 0x14, 0x1e),
            surface: Color::from_rgb8(0x16, 0x1d, 0x2b),
            surface_alt: Color::from_rgb8(0x1b, 0x24, 0x35),
            sidebar: Color::from_rgb8(0x11, 0x18, 0x27),
            border: Color::from_rgb8(0x27, 0x32, 0x47),
            text: Color::from_rgb8(0xe5, 0xec, 0xf6),
            muted: Color::from_rgb8(0x8e, 0xa0, 0xba),
            accent: Color::from_rgb8(0x3b, 0x82, 0xf6),
            accent_2: Color::from_rgb8(0x22, 0xd3, 0xee),
            ok: Color::from_rgb8(0x22, 0xc5, 0x5e),
            warn: Color::from_rgb8(0xf5, 0x9e, 0x0b),
            err: Color::from_rgb8(0xef, 0x44, 0x44),
            selected: Color::from_rgb8(0x1e, 0x3a, 0x5f),
        }
    } else {
        Palette {
            bg: Color::from_rgb8(0xf4, 0xf6, 0xfa),
            surface: Color::WHITE,
            surface_alt: Color::from_rgb8(0xf8, 0xfa, 0xfc),
            sidebar: Color::from_rgb8(0xed, 0xf1, 0xf7),
            border: Color::from_rgb8(0xdd, 0xe3, 0xec),
            text: Color::from_rgb8(0x17, 0x20, 0x33),
            muted: Color::from_rgb8(0x64, 0x74, 0x8b),
            accent: Color::from_rgb8(0x25, 0x63, 0xeb),
            accent_2: Color::from_rgb8(0x06, 0xb6, 0xd4),
            ok: Color::from_rgb8(0x16, 0xa3, 0x4a),
            warn: Color::from_rgb8(0xd9, 0x77, 0x06),
            err: Color::from_rgb8(0xdc, 0x26, 0x26),
            selected: Color::from_rgb8(0xe0, 0xec, 0xff),
        }
    }
}

pub fn iced_theme(dark: bool) -> Theme {
    let p = palette(dark);
    Theme::custom(
        if dark { "MCDM Dark" } else { "MCDM Light" }.to_string(),
        iced::theme::Palette {
            background: p.bg,
            text: p.text,
            primary: p.accent,
            success: p.ok,
            warning: p.warn,
            danger: p.err,
        },
    )
}

pub fn state_color(state: DownloadState, p: Palette) -> Color {
    match state {
        DownloadState::Completed => p.ok,
        DownloadState::Downloading | DownloadState::Probing => p.accent,
        DownloadState::Paused => p.warn,
        DownloadState::Failed => p.err,
        DownloadState::Queued | DownloadState::Cancelled => p.muted,
    }
}

pub fn card_style(p: Palette) -> container::Style {
    container::Style {
        background: Some(p.surface.into()),
        border: Border {
            color: p.border,
            width: 1.0,
            radius: 8.0.into(),
        },
        text_color: Some(p.text),
        shadow: Shadow::default(),
        ..Default::default()
    }
}

pub fn sidebar_style(p: Palette) -> container::Style {
    container::Style {
        background: Some(p.sidebar.into()),
        border: Border {
            color: p.border,
            width: 0.0,
            radius: 0.0.into(),
        },
        text_color: Some(p.text),
        ..Default::default()
    }
}

pub fn surface_bar_style(p: Palette) -> container::Style {
    container::Style {
        background: Some(p.surface.into()),
        border: Border {
            color: p.border,
            width: 1.0,
            radius: 0.0.into(),
        },
        text_color: Some(p.text),
        ..Default::default()
    }
}

pub fn badge_style(color: Color) -> container::Style {
    container::Style {
        background: Some(Color { a: 0.16, ..color }.into()),
        border: Border {
            color: Color { a: 0.35, ..color },
            width: 1.0,
            radius: 99.0.into(),
        },
        text_color: Some(color),
        ..Default::default()
    }
}

pub fn nav_btn_style(active: bool, p: Palette) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let bg = if active {
            p.selected
        } else if matches!(status, button::Status::Hovered) {
            Color { a: 0.12, ..p.accent }
        } else {
            Color::TRANSPARENT
        };
        button::Style {
            background: Some(bg.into()),
            text_color: if active { p.accent } else { p.text },
            border: Border {
                radius: 7.0.into(),
                ..Default::default()
            },
            ..Default::default()
        }
    }
}

pub fn primary_btn_style(p: Palette) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let bg = match status {
            button::Status::Hovered => p.accent_2,
            button::Status::Disabled => Color { a: 0.45, ..p.accent },
            _ => p.accent,
        };
        button::Style {
            background: Some(bg.into()),
            text_color: Color::WHITE,
            border: Border {
                radius: 7.0.into(),
                ..Default::default()
            },
            ..Default::default()
        }
    }
}

pub fn ghost_btn_style(p: Palette) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let bg = if matches!(status, button::Status::Hovered) {
            p.selected
        } else {
            p.surface_alt
        };
        button::Style {
            background: Some(bg.into()),
            text_color: p.text,
            border: Border {
                color: p.border,
                width: 1.0,
                radius: 7.0.into(),
            },
            ..Default::default()
        }
    }
}

pub fn danger_btn_style(p: Palette) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let bg = if matches!(status, button::Status::Hovered) {
            Color { a: 0.22, ..p.err }
        } else {
            Color { a: 0.10, ..p.err }
        };
        button::Style {
            background: Some(bg.into()),
            text_color: p.err,
            border: Border {
                color: Color { a: 0.35, ..p.err },
                width: 1.0,
                radius: 7.0.into(),
            },
            ..Default::default()
        }
    }
}

pub fn prog_bar_style(state: DownloadState, p: Palette) -> impl Fn(&Theme) -> progress_bar::Style {
    move |_theme| progress_bar::Style {
        background: Color { a: 0.20, ..p.muted }.into(),
        bar: state_color(state, p).into(),
        border: Border {
            radius: 4.0.into(),
            ..Default::default()
        },
    }
}

pub fn row_container_style(selected: bool, p: Palette) -> container::Style {
    container::Style {
        background: Some(if selected { p.selected } else { p.surface }.into()),
        border: Border {
            color: if selected { p.accent } else { p.border },
            width: 1.0,
            radius: 8.0.into(),
        },
        text_color: Some(p.text),
        ..Default::default()
    }
}
