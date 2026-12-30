//! Featherplay's 24-unit glyphs. Rune caches static SVG masks by identity and
//! raster size. Using currentColor lets every tint share the same mask.

use rune::{Color, El, el, icon};

// `MARK`: the shapes of `ui/logo/tri-vane.svg` and their colours, from build.rs.
include!(concat!(env!("OUT_DIR"), "/mark.rs"));

/// The mark: a glyph for each of its four shapes, which don't touch. So it needs none of Rune's
/// renderer for coloured SVGs (0.4 MB).
pub fn brand(size: f32) -> El {
    let part = |(shape, colour): &'static (rune::Icon, u32)| {
        icon(shape, size)
            .absolute(0., 0.)
            .color(Color::srgb(*colour))
    };
    el().size(size, size).children(MARK.iter().map(part))
}

macro_rules! filled {
    ($path:expr) => {
        concat!(r#"<path fill="currentColor" d=""#, $path, r#""/>"#)
    };
}

macro_rules! outline {
    ($path:expr) => {
        concat!(
            r#"<path fill="none" stroke="currentColor" stroke-width="1.6" "#,
            r#"stroke-linecap="round" stroke-linejoin="round" d=""#,
            $path,
            r#""/>"#
        )
    };
}

macro_rules! heart {
    () => {
        "M12 19.5 C12 19.5 4 14.8 4 9.3 C4 6.9 5.9 5 8.2 5 C9.9 5 11.3 6 12 7.4 C12.7 6 14.1 \
        5 15.8 5 C18.1 5 20 6.9 20 9.3 C20 14.8 12 19.5 12 19.5 Z"
    };
}

macro_rules! icons {
    ($($name:ident => $body:expr,)+) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Icon { $($name,)+ }

        impl Icon {
            pub fn element(self, size: f32, color: Color) -> El {
                let glyph = match self {
                    $(Self::$name => {
                        static GLYPH: rune::Icon = rune::Icon {
                            name: concat!("featherplay-", stringify!($name)),
                            view: 24.0,
                            body: $body,
                        };
                        &GLYPH
                    },)+
                };
                icon(glyph, size).color(color)
            }
        }
    };
}

icons! {
    PlayNext => outline!("M10.5 7.5 H20 M4 12.5 H20 M4 17.5 H20 M4 4.5 V10.5 L8.5 7.5 Z"),
    Enqueue => outline!("M4 6.5 H20 M4 11.5 H20 M4 16.5 H11.5 M17 13.5 V20 M13.8 16.8 H20.2"),
    PlaylistAdd => outline!("M4 6.5 H16 M4 11.5 H16 M4 16.5 H11 M17.5 13 V20 M14 16.5 H21"),
    Copy => outline!("M8.5 8.5 H19.5 V19.5 H8.5 Z M15.5 8.5 V4.5 H4.5 V15.5 H8.5"),
    Link => outline!("M10.2 13.8 a3.6 3.6 0 0 0 5.1 0 L18.4 10.7 a3.6 3.6 0 0 0 -5.1 -5.1 L11.8 7.1 M13.8 10.2 a3.6 3.6 0 0 0 -5.1 0 L5.6 13.3 a3.6 3.6 0 0 0 5.1 5.1 L12.2 16.9"),
    Block => outline!("M12 4.5 a7.5 7.5 0 1 0 0.01 0 Z M6.7 6.7 L17.3 17.3"),
    Person => outline!("M12 4.5 a3.5 3.5 0 1 0 0.01 0 Z M5.5 19.5 C6.3 16.2 8.9 14.2 12 14.2 C15.1 14.2 17.7 16.2 18.5 19.5"),
    Album => outline!("M12 4 a8 8 0 1 0 0.01 0 Z M12 10.2 a1.8 1.8 0 1 0 0.01 0 Z"),
    Note => r#"<path fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" d="M11.5 17 V4.5 C13 6.5 17 6.5 17.5 10.5 M11.5 17 a2.5 2.5 0 1 1 -5 0 a2.5 2.5 0 1 1 5 0 Z"/>"#,
    Folder => outline!("M3 6a2 2 0 0 1 2-2h5l2.5 2.5H19a2 2 0 0 1 2 2V18a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"),
    Rename => outline!("M4.5 19.5 L5.4 15.6 L15.3 5.7 a1.9 1.9 0 0 1 2.7 0 L18.3 6 a1.9 1.9 0 0 1 0 2.7 L8.4 18.6 Z M13.5 7.5 L16.5 10.5"),
    Delete => outline!("M4.5 7 H19.5 M9.5 7 V5 H14.5 V7 M6.5 7 L7.5 19.5 H16.5 L17.5 7 M10.5 10.5 V16 M13.5 10.5 V16"),
    Remove => outline!("M4 6.5 H16 M4 11.5 H16 M4 16.5 H11 M14 16.5 H21"),
    Sidebar => outline!("M4 5H20V19H4Z M10 5V19 M6.5 9H7.5 M6.5 12H7.5"),
    Play => filled!("M8 5.2 V18.8 C8 19.4 8.7 19.8 9.2 19.4 L19.2 12.7 C19.7 12.4 19.7 11.6 19.2 11.3 \
        L9.2 4.6 C8.7 4.2 8 4.6 8 5.2 Z"),
    Pause => filled!("M7 5.5 C7 5.2 7.2 5 7.5 5 H9.5 C9.8 5 10 5.2 10 5.5 V18.5 C10 18.8 9.8 19 9.5 19 \
        H7.5 C7.2 19 7 18.8 7 18.5 Z M14 5.5 C14 5.2 14.2 5 14.5 5 H16.5 C16.8 5 17 5.2 17 \
        5.5 V18.5 C17 18.8 16.8 19 16.5 19 H14.5 C14.2 19 14 18.8 14 18.5 Z"),
    Next => filled!("M18 5.5 C18 5.2 17.8 5 17.5 5 H16.5 C16.2 5 16 5.2 16 5.5 V18.5 C16 18.8 16.2 19 \
        16.5 19 H17.5 C17.8 19 18 18.8 18 18.5 Z M5 6 V18 C5 18.6 5.6 18.9 6.1 18.6 L14.4 \
        12.6 C14.8 12.3 14.8 11.7 14.4 11.4 L6.1 5.4 C5.6 5.1 5 5.4 5 6 Z"),
    Shuffle => outline!("M4 7.5 H6.5 C10.5 7.5 12.5 16.5 16.5 16.5 H20 M17.5 14 L20 16.5 L17.5 19 M4 16.5 \
        H6.5 C8.3 16.5 9.6 14.8 10.6 12.8 M13.4 10.2 C14.3 8.6 15.2 7.5 16.5 7.5 H20 M17.5 5 \
        L20 7.5 L17.5 10"),
    Like => outline!(heart!()),
    Unlike => filled!(heart!()),
    Dislike => outline!("M7.4 4.5 H18.6 C19.4 4.5 20 5.1 20 5.9 V12.1 C20 12.9 19.4 13.5 18.6 13.5 H16.1 \
        C15.45 13.5 14.95 13.9 14.7 14.4 L12 19.5 C10.5 19.5 9.45 17.9 9.75 16.3 L10.3 13.5 H5.9 \
        C4.8 13.5 4 12.5 4.25 11.4 L5.6 5.9 C5.8 5.1 6.5 4.5 7.4 4.5 Z M16.6 4.5 V13.5"),
    Pin => outline!("M8.5 4.5 H15.5 M10 4.5 V9.5 L7 13.5 H17 L14 9.5 V4.5 M12 13.5 V19.5"),
    Open => outline!("M13.5 4.5 H19.5 V10.5 M19.5 4.5 L12 12 M17.5 14 V18 A1.5 1.5 0 0 1 16 19.5 H6 \
        A1.5 1.5 0 0 1 4.5 18 V8 A1.5 1.5 0 0 1 6 6.5 H10"),
    Lyrics => outline!("M12 3.5 a3 3 0 0 0 -3 3 V11.5 a3 3 0 0 0 6 0 V6.5 a3 3 0 0 0 -3 -3 Z M6 11 A6 6 0 0 \
        0 18 11 M12 17 V20.5"),
    Home => outline!("M4.5 10 L12 4 L19.5 10 V19 A1 1 0 0 1 18.5 20 H14.5 V14.5 H9.5 V20 H5.5 A1 1 0 0 1 \
        4.5 19 Z"),
    Library => outline!("M5 4.5 V19.5 M9.5 4.5 V19.5 M13.5 5.5 L18.5 19"),
    Explore => outline!("M12 3.5 a8.5 8.5 0 1 0 0.01 0 Z M14.8 9.2 L13.2 13.2 L9.2 14.8 L10.8 10.8 Z"),
    Radio => outline!("M10.5 12 a1.5 1.5 0 1 0 3 0 a1.5 1.5 0 1 0 -3 0 Z M8.5 8.5 A5 5 0 0 0 8.5 15.5 \
        M15.5 8.5 A5 5 0 0 1 15.5 15.5 M5.6 5.6 A9 9 0 0 0 5.6 18.4 M18.4 5.6 A9 9 0 0 1 18.4 18.4"),
    NowPlaying => outline!("M2.88 12 L4.4 12.46 5.92 11.12 7.44 8.99 8.96 8.31 10.48 10.3 12 13.76 13.52 16.11 \
        15.04 15.69 16.56 13.25 18.08 11.12 19.6 10.9 21.12 12"),
    Settings => outline!("M18.95 10.14 L21.51 10.66 L21.51 13.34 L18.95 13.86 L18.24 15.60 L19.67 17.78 L17.78 \
        19.67 L15.60 18.24 L13.86 18.95 L13.34 21.51 L10.66 21.51 L10.14 18.95 L8.40 18.24 \
        L6.22 19.67 L4.33 17.78 L5.76 15.60 L5.05 13.86 L2.49 13.34 L2.49 10.66 L5.05 10.14 \
        L5.76 8.40 L4.33 6.22 L6.22 4.33 L8.40 5.76 L10.14 5.05 L10.66 2.49 L13.34 2.49 \
        L13.86 5.05 L15.60 5.76 L17.78 4.33 L19.67 6.22 L18.24 8.40 Z M9 12 a3 3 0 1 0 6 0 \
        a3 3 0 1 0 -6 0 Z"),
    Forward => outline!("M9.5 5.5 L16 12 L9.5 18.5"),
    History => outline!("M4.6 9 A8 8 0 1 1 4 12 M4.6 9 L4.4 5.5 M4.6 9 L8 8.6 M12 8 V12 L14.8 13.8"),
    Stats => outline!("M5.5 19.5 V13.5 M10 19.5 V6.5 M14.5 19.5 V10 M19 19.5 V4.5"),
    Outputs => outline!("M9 17H4V5H20V10 M7 20H13 M10 17V20 M15 12H21V20H15Z M18 17V17.1"),
    Back => outline!("M14.5 5.5 L8 12 L14.5 18.5"),
    Queue => outline!("M8 4.5 H16 M6 7.5 H18 M4.5 10.5 H19.5 V19.5 H4.5 Z M10.7 12.75 L14.7 15 L10.7 17.25 Z"),
    Search => outline!("M10.5 4.5 a6 6 0 1 0 0.01 0 Z M15 15 L19.5 19.5"),
    More => filled!("M3.4 12 a1.6 1.6 0 1 0 3.2 0 a1.6 1.6 0 1 0 -3.2 0 Z M10.4 12 a1.6 1.6 0 1 0 3.2 0 \
        a1.6 1.6 0 1 0 -3.2 0 Z M17.4 12 a1.6 1.6 0 1 0 3.2 0 a1.6 1.6 0 1 0 -3.2 0 Z"),
    Close => outline!("M6.5 6.5 L17.5 17.5 M17.5 6.5 L6.5 17.5"),
    Room => outline!("M9.5 5 a3.3 3.3 0 1 0 0.01 0 Z M3.5 19.5 C4.2 16.4 6.5 14.5 9.5 14.5 C12.5 14.5 14.8 \
        16.4 15.5 19.5 M16 5.4 a2.8 2.8 0 1 1 0 5.6 M17.4 14.6 C19.1 15.3 20.2 17 20.5 19.5"),
    Plus => outline!("M12 5.5 V18.5 M5.5 12 H18.5"),
    Check => outline!("M5.5 12.5 L10 17 L18.5 7.5"),
    Down => outline!("M7.5 9.75 L12 14.25 L16.5 9.75"),
    Up => outline!("M7.5 14 L12 9.5 L16.5 14"),
}
