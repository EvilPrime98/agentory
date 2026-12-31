//! Design tokens, in a dark and a light variant.
//!
//! Every token is a function that reads the global [`mode`], so call sites stay unchanged. Call
//! [`apply`] when the preference or the OS appearance changes; it re-renders every window.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use gpui::{BoxShadow, Pixels, Rgba, WindowAppearance, point, px, rgb, rgba};
use serde::{Deserialize, Serialize};

/// The concrete palette in use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Dark = 0,
    Light = 1,
}

/// What the user picked in Settings.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ThemePref {
    #[default]
    System,
    Light,
    Dark,
}

impl ThemePref {
    pub const ALL: [Self; 3] = [Self::System, Self::Light, Self::Dark];

    pub fn label_key(self) -> &'static str {
        match self {
            Self::System => "settings.theme.system",
            Self::Light => "settings.theme.light",
            Self::Dark => "settings.theme.dark",
        }
    }

    /// The palette this preference resolves to, given the OS appearance.
    pub fn resolve(self, os: WindowAppearance) -> Mode {
        match self {
            Self::Light => Mode::Light,
            Self::Dark => Mode::Dark,
            Self::System => match os {
                WindowAppearance::Dark | WindowAppearance::VibrantDark => Mode::Dark,
                WindowAppearance::Light | WindowAppearance::VibrantLight => Mode::Light,
            },
        }
    }
}

static MODE: AtomicU8 = AtomicU8::new(Mode::Dark as u8);

pub fn mode() -> Mode {
    if MODE.load(Ordering::Relaxed) == Mode::Light as u8 {
        Mode::Light
    } else {
        Mode::Dark
    }
}

/// Set the palette instantly, without re-rendering.
pub fn set_mode(mode: Mode) {
    MODE.store(mode as u8, Ordering::Relaxed);
    // Settled: no cross-fade in progress.
    FADE_START_MS.store(NO_FADE, Ordering::Relaxed);
}

/// How long a theme change cross-fades.
const FADE: Duration = Duration::from_millis(280);
/// Frame interval while fading (~60 fps).
const FRAME: Duration = Duration::from_millis(16);
const NO_FADE: u64 = u64::MAX;

/// When the current fade started (ms since [`epoch`]; [`NO_FADE`] when idle).
static FADE_START_MS: AtomicU64 = AtomicU64::new(NO_FADE);

fn epoch() -> Instant {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    *EPOCH.get_or_init(Instant::now)
}

fn now_ms() -> u64 {
    epoch().elapsed().as_millis() as u64
}

/// Eased progress of the running fade, `None` once it has settled.
fn fade_progress() -> Option<f32> {
    let start = FADE_START_MS.load(Ordering::Relaxed);
    if start == NO_FADE {
        return None;
    }
    let t = now_ms().saturating_sub(start) as f32 / FADE.as_millis() as f32;
    if t >= 1.0 {
        return None;
    }
    // ease-in-out cubic
    Some(if t < 0.5 {
        4.0 * t * t * t
    } else {
        1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
    })
}

fn lerp(a: Rgba, b: Rgba, t: f32) -> Rgba {
    let m = |x: f32, y: f32| x + (y - x) * t;
    let mut out = a;
    out.red = m(a.red, b.red);
    out.green = m(a.green, b.green);
    out.blue = m(a.blue, b.blue);
    out.alpha = m(a.alpha, b.alpha);
    out
}

/// Resolve `pref` against the OS appearance and cross-fade every window to that palette.
pub fn apply(pref: ThemePref, cx: &mut gpui::App) {
    let target = pref.resolve(cx.window_appearance());
    if mode() == target {
        cx.refresh_windows();
        return;
    }
    // A change mid-fade restarts from the target the previous fade was heading to.
    MODE.store(target as u8, Ordering::Relaxed);
    FADE_START_MS.store(now_ms(), Ordering::Relaxed);
    cx.refresh_windows();
    cx.spawn(async move |cx| {
        while fade_progress().is_some() {
            cx.background_executor().timer(FRAME).await;
            cx.update(|cx| cx.refresh_windows());
        }
        // Final frame at the settled palette.
        cx.update(|cx| cx.refresh_windows());
    })
    .detach();
}

pub fn accent() -> Rgba {
    pick(rgb(0xf4845f), rgb(0xdc5b30))
}

/// Pick the dark or light value for the current [`mode`].
fn pick(dark: Rgba, light: Rgba) -> Rgba {
    let (target, other) = match mode() {
        Mode::Dark => (dark, light),
        Mode::Light => (light, dark),
    };
    match fade_progress() {
        // Blend from the previous palette (the only other one) to the current one.
        Some(t) => lerp(other, target, t),
        None => target,
    }
}

/// Translucent accent: selected rows and text selection.
pub fn accent_soft() -> Rgba {
    pick(rgba(0xf4845f47), rgba(0xdc5b3033))
}
/// Soft tint behind the active sidebar row, lighter than [`accent_soft`].
pub fn accent_wash() -> Rgba {
    pick(rgba(0xf4845f24), rgba(0xdc5b301c))
}
/// Colour of a project's avatar badge: the id hashed (FNV-1a) into a fixed palette.
pub fn avatar(id: &str) -> Rgba {
    const DARK: [u32; 8] = [
        0xe0836a, 0x6fb1e8, 0x7bcf9a, 0xc79bea, 0xe8c15a, 0xe27fa6, 0x5ec9c4, 0x9aa7f0,
    ];
    const LIGHT: [u32; 8] = [
        0xb4482b, 0x1f6fb0, 0x23764a, 0x7a3fb0, 0x8a6200, 0xb02a5f, 0x13736f, 0x4350b8,
    ];
    let hash = id.bytes().fold(0x811c9dc5_u32, |h, b| {
        (h ^ u32::from(b)).wrapping_mul(0x0100_0193)
    });
    let ix = hash as usize % DARK.len();
    pick(rgb(DARK[ix]), rgb(LIGHT[ix]))
}
pub fn accent_hover() -> Rgba {
    pick(rgb(0xff9b79), rgb(0xe86d43))
}
/// Text colour on top of a solid accent fill.
pub fn on_accent() -> Rgba {
    rgb(0x1f120c)
}
pub fn bg_app() -> Rgba {
    pick(rgb(0x101d25), rgb(0xf1f6f6))
}
/// Sidebar surface: a step darker than the page beside it, so the two read as separate.
pub fn bg_sidebar() -> Rgba {
    pick(rgb(0x0a151b), rgb(0xdfeaec))
}
/// Darkest edge of the drop shadow the sidebar casts onto the page.
pub fn sidebar_shadow() -> Rgba {
    pick(rgba(0x0000008c), rgba(0x0f3a4726))
}
/// Hairline on the sidebar's right edge, fainter than [`border_subtle`] now that it casts a shadow.
pub fn sidebar_border() -> Rgba {
    pick(rgba(0xa8d4e60d), rgba(0x0f3a4717))
}
pub fn bg_chrome() -> Rgba {
    pick(rgb(0x162831), rgb(0xe8f0f1))
}
pub fn bg_panel() -> Rgba {
    pick(rgb(0x192d37), rgb(0xffffff))
}
pub fn bg_terminal() -> Rgba {
    pick(rgb(0x081218), rgb(0xfbfdfd))
}
pub fn bg_modal() -> Rgba {
    pick(rgb(0x1d3440), rgb(0xffffff))
}
pub fn bg_menu() -> Rgba {
    pick(rgb(0x213945), rgb(0xffffff))
}
/// Dim layer behind modals.
pub fn scrim() -> Rgba {
    pick(rgba(0x04090cb3), rgba(0x0f2a3466))
}
/// Dark tile behind the logo mark.
pub fn bg_logo() -> Rgba {
    pick(rgb(0x081218), rgb(0x12262e))
}
/// Hairline around cards and between rows.
pub fn border_subtle() -> Rgba {
    pick(rgba(0xa8d4e61f), rgba(0x0f3a4726))
}
/// Hovered border of a control.
pub fn border_strong() -> Rgba {
    pick(rgba(0xb4dcec59), rgba(0x0f3a4773))
}
/// Outline that identifies a control (field, dropdown, unchecked checkbox): held to the 3:1 of
/// WCAG 1.4.11, which [`border_subtle`], a decorative hairline, does not need.
pub fn border_control() -> Rgba {
    pick(rgb(0x6f858f), rgb(0x6d828b))
}
pub fn error() -> Rgba {
    pick(rgb(0xff808c), rgb(0xb3213a))
}
pub fn warning() -> Rgba {
    pick(rgb(0xf7c257), rgb(0x7a5200))
}
pub fn success() -> Rgba {
    pick(rgb(0x4fd69a), rgb(0x0f6e45))
}
pub fn text() -> Rgba {
    pick(rgb(0xeff5f6), rgb(0x10222a))
}
/// Between [`text`] and [`text_muted`]: secondary labels and button text.
pub fn text_secondary() -> Rgba {
    pick(rgb(0xcbd8dc), rgb(0x2c434d))
}
pub fn text_muted() -> Rgba {
    pick(rgb(0x9fb1b8), rgb(0x49626c))
}
/// Placeholders and loader captions.
pub fn text_faint() -> Rgba {
    pick(rgb(0x82959d), rgb(0x516972))
}
/// Dot of a session that has exited.
pub fn status_exited() -> Rgba {
    pick(rgb(0x53686f), rgb(0x6d828b))
}
/// Hover wash used on header/window buttons.
pub fn hover() -> Rgba {
    pick(rgba(0xb4dcec1a), rgba(0x0f3a4714))
}
/// Lighter hover wash for ghost buttons.
pub fn hover_soft() -> Rgba {
    pick(rgba(0xb4dcec12), rgba(0x0f3a470d))
}
/// Pressed wash for ghost buttons.
pub fn pressed() -> Rgba {
    pick(rgba(0xb4dcec26), rgba(0x0f3a4724))
}
/// Hovered fill of a secondary button.
pub fn btn_hover() -> Rgba {
    pick(rgb(0x223b48), rgb(0xedf4f5))
}
/// Pressed fill of a secondary button.
pub fn btn_active() -> Rgba {
    pick(rgb(0x14252e), rgb(0xdce8ea))
}

pub fn float_shadow() -> Rgba {
    pick(rgba(0x00000080), rgba(0x0f3a4733))
}

pub fn tint(color: Rgba, alpha: f32) -> Rgba {
    Rgba {
        alpha: color.alpha * alpha,
        ..color
    }
}

pub fn shadow(strength: f32, y: f32, blur: f32) -> BoxShadow {
    BoxShadow {
        color: gpui::rgb_to_hsla(tint(float_shadow(), strength)),
        offset: point(px(0.0), px(y)),
        blur_radius: px(blur),
        spread_radius: px(0.0),
        inset: false,
    }
}

/// Contact shadow under buttons and segments, too small to carry an ambient one.
pub fn shadow_control() -> Vec<BoxShadow> {
    vec![shadow(0.7, 1.0, 3.0)]
}

/// Elevation 1: cards resting on the page.
pub fn shadow_raised() -> Vec<BoxShadow> {
    vec![shadow(0.45, 1.0, 2.0), shadow(0.5, 4.0, 12.0)]
}

/// Elevation 2: menus, popovers and tooltips.
pub fn shadow_float() -> Vec<BoxShadow> {
    vec![shadow(0.5, 1.0, 3.0), shadow(0.9, 10.0, 28.0)]
}

/// Elevation 3: dialogs over the scrim.
pub fn shadow_modal() -> Vec<BoxShadow> {
    vec![shadow(0.6, 2.0, 6.0), shadow(1.0, 24.0, 64.0)]
}

/// Text sizes. Use one of these instead of a literal, except for display type (splash, page
/// hero) and sizes the user picks (terminal).
pub const TEXT_XS: Pixels = px(11.0);
pub const TEXT_SM: Pixels = px(12.0);
pub const TEXT_MD: Pixels = px(13.0);
pub const TEXT_LG: Pixels = px(15.0);
pub const TEXT_XL: Pixels = px(20.0);

pub fn header_height() -> Pixels {
    px(48.0)
}
pub fn sidebar_width() -> Pixels {
    px(260.0)
}

/// Font for the whole app, UI and terminal. Embedded under `assets/fonts` so it does not depend
/// on the system (Cascadia Mono only ships with Windows 11).
pub const FONT: &str = "Cascadia Mono";

/// Register the font files embedded under `assets/fonts`. A missing or unreadable file only costs
/// that face and is logged, not fatal.
pub fn register_fonts(cx: &mut gpui::App) {
    use crate::assets::Assets;
    use gpui::AssetSource as _;
    let Ok(paths) = Assets.list("fonts/") else {
        return;
    };
    let fonts: Vec<_> = paths
        .iter()
        .filter(|p| p.ends_with(".ttf") || p.ends_with(".otf"))
        .filter_map(|p| match Assets.load(p) {
            Ok(Some(data)) => Some(data),
            _ => {
                tracing::warn!("embedded font {p} is missing");
                None
            }
        })
        .collect();
    if fonts.is_empty() {
        return;
    }
    if let Err(e) = cx.text_system().add_fonts(fonts) {
        tracing::warn!("could not register the embedded fonts: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_follows_the_os() {
        assert_eq!(
            ThemePref::System.resolve(WindowAppearance::Dark),
            Mode::Dark
        );
        assert_eq!(
            ThemePref::System.resolve(WindowAppearance::Light),
            Mode::Light
        );
        assert_eq!(
            ThemePref::Light.resolve(WindowAppearance::Dark),
            Mode::Light
        );
        assert_eq!(ThemePref::Dark.resolve(WindowAppearance::Light), Mode::Dark);
    }

    fn luminance(c: Rgba) -> f32 {
        let f = |v: f32| {
            if v <= 0.03928 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * f(c.red) + 0.7152 * f(c.green) + 0.0722 * f(c.blue)
    }

    fn contrast(a: Rgba, b: Rgba) -> f32 {
        let (x, y) = (luminance(a), luminance(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    #[test]
    fn text_meets_wcag_aa_in_both_modes() {
        // One test mutates the global mode, so both modes are checked in sequence.
        for m in [Mode::Dark, Mode::Light] {
            set_mode(m);
            for bg in [
                bg_app(),
                bg_chrome(),
                bg_panel(),
                bg_sidebar(),
                bg_terminal(),
                bg_modal(),
                bg_menu(),
            ] {
                for (name, fg) in [
                    ("text", text()),
                    ("text_secondary", text_secondary()),
                    ("text_muted", text_muted()),
                    ("error", error()),
                    ("warning", warning()),
                    ("success", success()),
                ] {
                    let r = contrast(fg, bg);
                    assert!(r >= 4.5, "{name} on {bg:?} in {m:?}: {r:.2}");
                }
                let r = contrast(border_control(), bg);
                assert!(r >= 3.0, "border_control on {bg:?} in {m:?}: {r:.2}");
                // The accent marks icons and short labels, held to the 3:1 of UI graphics.
                let r = contrast(accent(), bg);
                assert!(r >= 3.0, "accent on {bg:?} in {m:?}: {r:.2}");
            }
            // Placeholders and captions, on the surfaces that hold fields and loaders.
            for bg in [
                bg_app(),
                bg_chrome(),
                bg_panel(),
                bg_sidebar(),
                bg_terminal(),
            ] {
                let r = contrast(text_faint(), bg);
                assert!(r >= 4.5, "text_faint on {bg:?} in {m:?}: {r:.2}");
            }
            // A dot is the only mark of an exited session besides its dimmer name.
            let r = contrast(status_exited(), bg_sidebar());
            assert!(r >= 3.0, "status_exited in {m:?}: {r:.2}");
            for fill in [accent(), accent_hover()] {
                let r = contrast(on_accent(), fill);
                assert!(r >= 4.5, "on_accent on {fill:?} in {m:?}: {r:.2}");
            }
        }
        set_mode(Mode::Dark);
    }
}
