//! macOS-native Light and Dark theme color tokens for `avicull_gui`.

use gpui::{rgb, rgba, Hsla};

/// Semantic color palette for the `avicull_gui` desktop shell.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ThemePalette {
    /// Whether this palette represents a dark appearance.
    pub is_dark: bool,
    /// Primary window/grid background surface.
    pub surface_base: Hsla,
    /// Sidebars and toolbar surface.
    pub surface_sidebar: Hsla,
    /// Grid card and inspector panel surface.
    pub surface_card: Hsla,
    /// Hovered card or row surface.
    pub surface_card_hover: Hsla,
    /// Elevated overlay, popover, modal, or loupe chrome surface.
    pub surface_elevated: Hsla,
    /// Selected row or card surface tint.
    pub surface_selected: Hsla,
    /// Hairline divider and subtle border.
    pub border: Hsla,
    /// Emphasized border for active controls or cards.
    pub border_strong: Hsla,
    /// Focus ring border.
    pub border_focus: Hsla,
    /// Primary high-contrast body text.
    pub text_primary: Hsla,
    /// Secondary descriptive text.
    pub text_secondary: Hsla,
    /// Muted metadata or placeholder text.
    pub text_muted: Hsla,
    /// Primary interactive accent color.
    pub accent: Hsla,
    /// Hovered interactive accent color.
    pub accent_hover: Hsla,
    /// Subtle translucent accent fill.
    pub accent_subtle: Hsla,
    /// Confirmed species status foreground.
    pub confirmed: Hsla,
    /// Confirmed species status background tint.
    pub confirmed_bg: Hsla,
    /// Needs-review status foreground.
    pub review: Hsla,
    /// Needs-review status background tint.
    pub review_bg: Hsla,
    /// Error / missing / evicted status foreground.
    pub error: Hsla,
    /// Error / missing / evicted status background tint.
    pub error_bg: Hsla,
    /// Human-reviewed / user-override badge foreground.
    pub human_badge: Hsla,
    /// Human-reviewed / user-override badge background tint.
    pub human_badge_bg: Hsla,
}

impl ThemePalette {
    /// Returns the matching macOS-native palette for the requested appearance.
    #[must_use]
    pub fn for_appearance(is_dark: bool) -> Self {
        if is_dark {
            Self::dark()
        } else {
            Self::light()
        }
    }

    /// macOS-native Light appearance palette.
    #[must_use]
    pub fn light() -> Self {
        Self {
            is_dark: false,
            surface_base: rgb(0xF5_F5_F7).into(),
            surface_sidebar: rgb(0xEC_EC_F0).into(),
            surface_card: rgb(0xFF_FF_FF).into(),
            surface_card_hover: rgb(0xF0_F0_F4).into(),
            surface_elevated: rgb(0xFF_FF_FF).into(),
            surface_selected: rgba(0x00_7A_FF_22).into(),
            border: rgb(0xD8_D8_DE).into(),
            border_strong: rgb(0xBC_BC_C4).into(),
            border_focus: rgb(0x00_7A_FF).into(),
            text_primary: rgb(0x1D_1D_1F).into(),
            text_secondary: rgb(0x52_52_5A).into(),
            text_muted: rgb(0x7A_7A_84).into(),
            accent: rgb(0x00_7A_FF).into(),
            accent_hover: rgb(0x00_62_CC).into(),
            accent_subtle: rgba(0x00_7A_FF_1A).into(),
            confirmed: rgb(0x1A_7F_37).into(),
            confirmed_bg: rgba(0x28_A7_45_1F).into(),
            review: rgb(0x9A_67_00).into(),
            review_bg: rgba(0xD9_9B_00_24).into(),
            error: rgb(0xC9_2A_2A).into(),
            error_bg: rgba(0xE0_31_31_1F).into(),
            human_badge: rgb(0x5E_35_B1).into(),
            human_badge_bg: rgba(0x6F_42_C1_20).into(),
        }
    }

    /// macOS-native Dark appearance palette.
    #[must_use]
    pub fn dark() -> Self {
        Self {
            is_dark: true,
            surface_base: rgb(0x1C_1C_1E).into(),
            surface_sidebar: rgb(0x24_24_26).into(),
            surface_card: rgb(0x2C_2C_2E).into(),
            surface_card_hover: rgb(0x36_36_39).into(),
            surface_elevated: rgb(0x32_32_36).into(),
            surface_selected: rgba(0x0A_84_FF_33).into(),
            border: rgb(0x3A_3A_3E).into(),
            border_strong: rgb(0x54_54_5A).into(),
            border_focus: rgb(0x0A_84_FF).into(),
            text_primary: rgb(0xF5_F5_F7).into(),
            text_secondary: rgb(0xB4_B4_BC).into(),
            text_muted: rgb(0x8E_8E_93).into(),
            accent: rgb(0x0A_84_FF).into(),
            accent_hover: rgb(0x40_9C_FF).into(),
            accent_subtle: rgba(0x0A_84_FF_29).into(),
            confirmed: rgb(0x30_D1_58).into(),
            confirmed_bg: rgba(0x30_D1_58_26).into(),
            review: rgb(0xFF_D6_0A).into(),
            review_bg: rgba(0xFF_D6_0A_24).into(),
            error: rgb(0xFF_45_3A).into(),
            error_bg: rgba(0xFF_45_3A_26).into(),
            human_badge: rgb(0xBF_5A_F2).into(),
            human_badge_bg: rgba(0xBF_5A_F2_29).into(),
        }
    }
}
