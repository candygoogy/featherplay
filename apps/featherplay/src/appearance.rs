//! Main-window settings. Zoom and motion are per view, including offscreen
//! views. Only the live window should ask the desktop to change its frame.

#[cfg(not(feature = "probe"))]
mod live;
#[cfg(not(feature = "probe"))]
pub(crate) use live::{Appearance, configure, poll, release_overlays, restore_overlays, screens};
#[cfg(all(windows, not(feature = "probe")))]
pub(crate) use live::{forget_material, material_answered, renderer_changed};

use featherplay_controller::controller::{AccountAction, Action, Change};
use featherplay_store::{ReduceMotion, Settings};
use rune::{Color, Cx, Key, KeyEvent, Tx};

use crate::State;

/// How large the listener wants everything, in every window of the app.
pub(crate) fn zoom(s: &State) -> f32 {
    f32::from(s.settings.zoom) / f32::from(Settings::ZOOM)
}

/// The page over the window's material: rows with words need more than that behind them.
pub(crate) fn mica_page(dark: bool) -> Color {
    if dark {
        Color::srgb(0x121214).alpha(0.46)
    } else {
        Color::WHITE.alpha(0.65)
    }
}

/// Call before reading the layout size. Rune applies the same zoom to text,
/// hit testing and pointer coordinates, without changing the saved bounds.
pub(crate) fn view(s: &State, cx: &mut Cx<State>) -> Color {
    let zoom = zoom(s);
    cx.zoom(zoom);
    s.art.scale.set(cx.env().scale);
    s.wheel.zoom.set(Some(zoom));
    match s.settings.reduce_motion {
        ReduceMotion::System => {}
        ReduceMotion::On => cx.reduced_motion(true),
        ReduceMotion::Off => cx.reduced_motion(false),
    }
    cx.caption_color(s.theme.text);
    #[cfg(not(feature = "probe"))]
    if live::show_material(s, cx) {
        return Color::TRANSPARENT;
    }
    #[cfg(feature = "probe")]
    if bare(s) {
        return Color::TRANSPARENT;
    }
    s.theme.bg
}

/// Whether the next view leaves the ground to the window's material.
pub(crate) fn bare(s: &State) -> bool {
    #[cfg(not(feature = "probe"))]
    return s.appearance.shows_material(&s.settings);
    #[cfg(feature = "probe")]
    return s.settings.backdrop != featherplay_store::Backdrop::Solid
        && !s.theme.system
        && allows_material(&s.settings);
}

fn allows_material(settings: &Settings) -> bool {
    settings.renderer != featherplay_store::Renderer::Software
        && settings.colour_theme == featherplay_store::ColourTheme::Default
}

pub(crate) fn force_colors(theme: &mut crate::ui::Theme, colors: rune::SystemContrast) {
    theme.high_contrast = true;
    theme.system = true;
    theme.dark = colors.window.luminance() < colors.text.luminance();
    theme.bg = colors.window;
    theme.panel = colors.window;
    theme.raised = colors.window;
    theme.text = colors.text;
    theme.dim = colors.text;
    theme.border = colors.text;
    theme.danger = colors.text;
    theme.active = colors.window;
    theme.hover = colors.text.alpha(0.1);
    theme.accent = colors.link;
    theme.playback = colors.link;
    theme.on_accent = colors.window;
    theme.solid = colors.highlight;
    theme.on_solid = colors.highlight_text;
}

fn zoom_target(current: u8, event: &KeyEvent, base: Option<char>) -> Option<u8> {
    let m = event.mods;
    if !m.shift || m.alt || !(m.cmd || m.ctrl) || (m.logo && !cfg!(target_os = "macos")) {
        return None;
    }
    // Windows can reserve Ctrl+Shift+0 for input languages. A lone key-up
    // doesn't say why the press was missing, so offer a second chord.
    if cfg!(windows) && event.is_command('r') {
        return Some(Settings::ZOOM);
    }
    let shifted = match &event.key {
        Key::Command(c) => *c,
        Key::Text(text) if text.len() == 1 => text.chars().next()?,
        _ => return None,
    };
    // On Italian and German layouts Shift turns + into * and 0 into =.
    // Prefer the key before Shift. French keyboards need Shift to type 0.
    let key = match base {
        Some(c @ ('+' | '=' | '-' | '0')) => c,
        Some(_) if matches!(shifted, ')' | '_') => return None,
        _ => shifted,
    };
    match key {
        '=' | '+' => Some(
            Settings::ZOOMS
                .into_iter()
                .find(|&v| v > current)
                .unwrap_or(current),
        ),
        '-' | '_' => Some(
            Settings::ZOOMS
                .into_iter()
                .rev()
                .find(|&v| v < current)
                .unwrap_or(current),
        ),
        '0' | ')' => Some(Settings::ZOOM),
        _ => None,
    }
}

pub(crate) fn zoom_key(s: &mut State, event: &KeyEvent, tx: &Tx) -> bool {
    let Some(zoom) = zoom_target(s.settings.zoom, event, tx.key_base()) else {
        return false;
    };
    if zoom != s.settings.zoom && s.send(Action::Account(AccountAction::Set(Change::Zoom(zoom)))) {
        s.settings.zoom = zoom;
        crate::menus::close(s);
        if crate::controls::opened(s) {
            crate::controls::close_panel(s);
        }
        s.tell(featherplay_core::tr!("Zoom {}%", zoom));
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::Mods;

    #[test]
    fn zoom_shortcuts_follow_the_saved_steps_and_stop_at_both_ends() {
        let target = |current, key| {
            zoom_target(
                current,
                &KeyEvent {
                    key,
                    mods: Mods::CTRL | Mods::SHIFT,
                },
                None,
            )
        };
        for pair in Settings::ZOOMS.windows(2) {
            assert_eq!(target(pair[0], Key::Command('=')), Some(pair[1]));
            assert_eq!(target(pair[1], Key::Text("_".into())), Some(pair[0]));
        }
        assert_eq!(target(150, Key::Command('+')), Some(150));
        assert_eq!(target(80, Key::Command('-')), Some(80));
        assert_eq!(target(130, Key::Text(")".into())), Some(Settings::ZOOM));
    }

    #[cfg(feature = "probe")]
    #[test]
    fn the_page_has_its_whole_ground_in_the_picture_after_the_material() {
        use featherplay_store::{Backdrop, ColourTheme};
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        let mut state = crate::probe::start("home", true).unwrap();
        state.settings.backdrop = Backdrop::Mica;
        state.settings.reduce_motion = ReduceMotion::Off;
        let env = rune::Env::new(true, 1.);
        let mut rt = crate::shell::app(state).headless_runtime((1200., 800.), env);
        // As painted: the first thing that covers the whole window.
        let ground = |rt: &mut rune::Runtime<State>| {
            let all = rt.instances();
            let whole = all.iter().find(|i| i.rect[2] >= 1200. && i.rect[3] >= 800.);
            whole.map_or(0., |i| i.fill[3])
        };
        rt.frame(0.);
        rt.frame(0.5);
        // Over the material it is the frame's, which lets that through.
        let frame = crate::shell::under(&rt.state).a;
        assert!(frame < 1.);
        assert_eq!(ground(&mut rt), frame);
        let all = [Backdrop::Solid, Backdrop::Mica, Backdrop::Solid];
        for (backdrop, whole) in all.into_iter().zip([1., frame, 1.]) {
            // Rune fades nothing in a window that has only just opened.
            for _ in 0..60 {
                rt.frame(1. / 60.);
            }
            rt.update(|s, tx| {
                // As a press does.
                tx.animated();
                s.settings.backdrop = backdrop;
            });
            rt.frame(1. / 60.);
            assert_eq!(ground(&mut rt), whole, "{backdrop:?}");
        }
        for backdrop in [Backdrop::Mica, Backdrop::MicaAlt] {
            for colour in ColourTheme::ALL.into_iter().chain([ColourTheme::Custom]) {
                rt.update(|s, _| {
                    s.settings.backdrop = backdrop;
                    s.settings.colour_theme = colour;
                    s.update_theme();
                });
                rt.frame(1. / 60.);
                // A colour theme is solid. Only the default look lets the material through.
                let expected = if colour == ColourTheme::Default {
                    frame
                } else {
                    1.
                };
                assert_eq!(ground(&mut rt), expected, "{colour:?} on {backdrop:?}");
            }
        }
        // A reply reaching the same frame as the press also updates the
        // palette. Run both directions without waiting for a worker.
        for (colour, expected) in [
            (ColourTheme::Default, frame),
            (ColourTheme::CatppuccinMocha, 1.),
            (ColourTheme::Default, frame),
        ] {
            rt.update(|s, tx| {
                tx.animated();
                assert!(crate::preferences::save(s, Change::ColourTheme(colour)));
                s.post().send(|_| {});
            });
            rt.frame(1. / 60.);
            assert_eq!(ground(&mut rt), expected, "{colour:?} with a reply");
        }
    }

    #[test]
    fn leave_text_lyrics_and_altgr_chords_alone() {
        for mods in [
            Mods::SHIFT,
            Mods::CTRL,
            Mods::CTRL | Mods::SHIFT | Mods::ALT,
        ] {
            assert_eq!(
                zoom_target(
                    100,
                    &KeyEvent {
                        key: Key::Command('+'),
                        mods,
                    },
                    Some('+'),
                ),
                None
            );
        }
    }
}
