//! Icons on a 20-unit grid with one weight of line.

use rune::{Color, El, icon};

macro_rules! line {
    ($path:expr) => {
        line!($path, "1.6")
    };
    ($path:expr, $width:expr) => {
        concat!(
            r#"<path fill="none" stroke="currentColor" stroke-width=""#,
            $width,
            r#"" stroke-linecap="round" stroke-linejoin="round" d=""#,
            $path,
            r#""/>"#
        )
    };
}

macro_rules! solid {
    ($path:expr) => {
        concat!(r#"<path fill="currentColor" d=""#, $path, r#""/>"#)
    };
}

/// A line icon with its inside filled, for what is on.
macro_rules! full {
    ($path:expr) => {
        concat!(solid!($path), line!($path))
    };
}

macro_rules! heart {
    () => {
        "M10 16.3S3.3 12.5 3.3 7.9A3.6 3.6 0 0 1 10 6.1a3.6 3.6 0 0 1 6.7 1.8c0 4.6-6.7 8.4-6.7 8.4z"
    };
}

// Shared by menu icons and the live transport drawing. Leave the top
// of the ring open so the arrow points clear of both digits.
macro_rules! jump {
    (back) => { "M8.2 3.3A7.6 7.6 0 1 1 3.7 6.4M10.9 1 8.2 3.3l2.7 2.3" };
    (forward) => { "M11.8 3.3A7.6 7.6 0 1 0 16.3 6.4M9.1 1l2.7 2.3-2.7 2.3" };
    (15) => { "M5.8 9.5 7.7 8v6M14 8h-3.1l-.25 2.55C15 9 15.7 15.8 10.4 13.6" };
    (30) => { "M5.3 8.45C8.7 6.5 10 10.5 7 11 10 11.3 9 15.6 5.2 13.55M11 10a1.8 2 0 0 1 3.6 0v2a1.8 2 0 0 1-3.6 0z" };
}
pub(crate) use jump;

macro_rules! repeat {
    () => {
        "M4 9.5V8.3A2.8 2.8 0 0 1 6.8 5.5H15.5M13.2 3.2l2.3 2.3-2.3 2.3M16 10.5v1.2a2.8 2.8 0 0 1-2.8 2.8H4.5M6.8 16.8l-2.3-2.3 2.3-2.3"
    };
}

// The thumb people know from "Not for me", from a 24-unit grid.
macro_rules! thumb {
    ($fill:expr) => {
        concat!(
            r#"<g transform="scale(.8333)" fill=""#,
            $fill,
            r#"" stroke="currentColor" stroke-width="1.9" stroke-linejoin="round">"#,
            r#"<path d="M7.4 3.9H15.8V14.5L12.8 19.9c-.2.4-.5.5-.9.5-2 0-3.3-2-3-4.2l.3-1.7H6c-1.7 "#,
            r#"0-2.9-1.5-2.5-3.2l1.3-5.4c.3-1.2 1.3-2 2.6-2z"/>"#,
            r#"<path d="M18 3.9h.8c1.2 0 2.1.9 2.1 2.1v6.4c0 1.2-.9 2.1-2.1 2.1h-.8z"/></g>"#
        )
    };
}

macro_rules! glyphs {
    ($($(#[$attr:meta])* $name:ident => $body:expr,)+) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub(crate) enum Glyph { $($(#[$attr])* $name,)+ }

        impl Glyph {
            #[cfg(feature = "probe")]
            pub(crate) const ALL: &[Self] = &[$(Self::$name,)+];

            pub(crate) fn el(self, size: f32, colour: Color) -> El {
                let glyph = match self {
                    $($(#[$attr])* Self::$name => {
                        static GLYPH: rune::Icon = rune::Icon {
                            name: concat!("part-", stringify!($name)),
                            view: 20.,
                            body: $body,
                        };
                        &GLYPH
                    },)+
                };
                icon(glyph, size).color(colour).a11y_hidden()
            }
        }
    };
}

glyphs! {
    Headphones => line!("M3 12V10a7 7 0 0 1 14 0v2M3 11h3.5v6H5a2 2 0 0 1-2-2zM17 11h-3.5v6H15a2 2 0 0 0 2-2z"),
    Play => solid!("M6.2 3.7v12.6c0 .6.7 1 1.2.6l9-6.3a.8.8 0 0 0 0-1.3l-9-6.2c-.5-.4-1.2 0-1.2.6z"),
    Pause => solid!("M5.5 3.8h3.2v12.4H5.5zM11.3 3.8h3.2v12.4h-3.2z"),
    Previous => solid!("M15.5 4.7v10.6c0 .5-.6.8-1 .5l-7.3-5.3a.6.6 0 0 1 0-1l7.3-5.3c.4-.3 1 0 1 .5zM4.3 4.2h1.7v11.6H4.3z"),
    Next => solid!("M4.5 4.7v10.6c0 .5.6.8 1 .5l7.3-5.3a.6.6 0 0 0 0-1L5.5 4.2c-.4-.3-1 0-1 .5zM14 4.2h1.7v11.6H14z"),
    Back15 => concat!(line!(jump!(back)), line!(jump!(15), "1.25")),
    Forward30 => concat!(line!(jump!(forward)), line!(jump!(30), "1.25")),
    Shuffle => line!("M3 6h2.5c4 0 5 8 9 8H17M3 14h2.5c1.5 0 2.6-1.1 3.5-2.5M11 8.5C11.9 7.1 13 6 14.5 6H17M14.9 3.8 17.1 6l-2.2 2.2M14.9 11.8l2.2 2.2-2.2 2.2"),
    Repeat => line!(repeat!()),
    RepeatOne => line!(concat!(repeat!(), "M8.9 8.9l1.3-1v4.3")),
    Heart => line!(heart!()),
    Liked => full!(heart!()),
    ThumbUp => concat!(r#"<g transform="rotate(180 10 10)">"#,thumb!("none"),"</g>"),
    Approved => concat!(r#"<g transform="rotate(180 10 10)">"#,thumb!("currentColor"),"</g>"),
    ThumbDown => thumb!("none"),
    Disliked => thumb!("currentColor"),
    #[cfg(feature = "probe")]
    Words => line!("M3.5 5h9M3.5 9h13M3.5 13h11M3.5 17h6"),
    Queue => line!("M3.5 5h13M3.5 9.5h13M3.5 14h5.5M12.5 11.9v5.2l4.2-2.6z"),
    Volume => line!("M3.5 8v4h2.7l3.6 3V5L6.2 8zM12.7 7.5a3.6 3.6 0 0 1 0 5M14.9 5.3a6.7 6.7 0 0 1 0 9.4"),
    VolumeLow => line!("M3.5 8v4h2.7l3.6 3V5L6.2 8zM12.7 7.5a3.6 3.6 0 0 1 0 5"),
    Muted => line!("M3.5 8v4h2.7l3.6 3V5L6.2 8zM13 8l4 4M17 8l-4 4"),
    Speaker => line!("M6.8 3h6.4a1.3 1.3 0 0 1 1.3 1.3v11.4a1.3 1.3 0 0 1-1.3 1.3H6.8a1.3 1.3 0 0 1-1.3-1.3V4.3A1.3 1.3 0 0 1 6.8 3zM10 9.4a2.3 2.3 0 1 0 0 4.6 2.3 2.3 0 0 0 0-4.6zM10 6.1h.01"),
    More => line!("M4.5 10h.01M10 10h.01M15.5 10h.01", "2.4"),
    PlayNext => line!("M10 16V4.6M5 9.4l5-5 5 5"),
    Close => line!("M5.5 5.5l9 9M14.5 5.5l-9 9"),
    // To the front of what comes next.
    First => line!("M5.5 4h9M10 16.5V7.5M6.2 11.2 10 7.4l3.8 3.8"),
    Rise => line!("M10 16V4.5M5.2 9.2 10 4.4l4.8 4.8"),
    Fall => line!("M10 4v11.5M5.2 10.8 10 15.6l4.8-4.8"),
    Bin => line!("M4 6h12M8 6V4h4v2M5.5 6l.8 10.5h7.4L14.5 6"),
    Offline => line!("M3.2 8.2a9.8 9.8 0 0 1 13.6 0M5.9 11a6 6 0 0 1 8.2 0M10 14.6h.01M4 3.5l12 13"),
    Plus => line!("M10 4v12M4 10h12"),
    Minus => line!("M4 10h12"),
    Info => line!("M10 3a7 7 0 1 0 0 14 7 7 0 0 0 0-14zM10 9.2v4.2M10 6.5h.01"),
    Check => line!("M4.5 10.5l3.7 3.7 7.3-8"),
    SwitchAccount => line!("M3 6.5h13.5M13.3 3.3l3.2 3.2-3.2 3.2M17 13.5H3.5M6.7 10.3l-3.2 3.2 3.2 3.2"),
    SignOut => line!("M9 3H4.5A1.5 1.5 0 0 0 3 4.5v11A1.5 1.5 0 0 0 4.5 17H9M8 10h9m-3.5-3.5L17 10l-3.5 3.5"),
    Refresh => line!("M16 8a6.3 6.3 0 1 0 0 5M12 8h4.5V3.5"),
    Search => line!("M9 3.5a5.5 5.5 0 1 0 0 11 5.5 5.5 0 0 0 0-11zM13.1 13.1l3.6 3.6"),
    Lyrics => line!("M6 3.7h8a3.3 3.3 0 0 1 3.3 3.3v4a3.3 3.3 0 0 1-3.3 3.3h-3.6l-4.1 3v-3H6A3.3 3.3 0 0 1 2.7 11V7A3.3 3.3 0 0 1 6 3.7zM8.7 7.1c-1.5.8-1.7 1.9-1.7 3.7h1.2V9.7h-1.1M13.2 7.1c-1.5.8-1.7 1.9-1.7 3.7h1.2V9.7h-1.1"),
    Microphone => line!("M10 2.9a2.5 2.5 0 0 0-2.5 2.5v4.3a2.5 2.5 0 0 0 5 0V5.4A2.5 2.5 0 0 0 10 2.9zM4.9 9.3a5.1 5.1 0 0 0 10.2 0M10 14.4v2.7M7.2 17.1h5.6"),
    Up => line!("M4.8 12.6 10 7.4l5.2 5.2"),
    Down => line!("M4.8 7.4 10 12.6l5.2-5.2"),
    ArrowUp => line!("M10 16V4.5M5.2 9.3 10 4.5l4.8 4.8"),
    ArrowDown => line!("M10 4v11.5M5.2 10.7l4.8 4.8 4.8-4.8"),
    Left => line!("M12.5 4.8 7.3 10l5.2 5.2"),
    Right => line!("M7.5 4.8 12.7 10l-5.2 5.2"),
    Grow => line!("M11.5 3.5h5v5M8.5 16.5h-5v-5M16.2 3.8l-5 5M3.8 16.2l5-5"),
    Shrink => line!("M16.5 8.5h-5v-5M3.5 11.5h5v5M11.8 8.2l4.7-4.7M8.2 11.8l-4.7 4.7"),
    Full => line!("M3.5 7.5v-4h4M12.5 3.5h4v4M16.5 12.5v4h-4M7.5 16.5h-4v-4"),
    NotFull => line!("M7.5 3.5v4h-4M16.5 7.5h-4v-4M12.5 16.5v-4h4M3.5 12.5h4v4"),
    Roman => line!("M3.2 15.5 7 5l3.8 10.5M4.5 12h5M13.5 8.2c1.6-.9 3.6-.2 3.6 1.8v5.5M17.1 11.8c-2.4 0-4 .5-4 2.1 0 2.3 3.2 2.1 4 .1"),
    Translate => line!("M3 5.2h8M7 3.2v2M9.3 5.2c-.6 3-2.8 5.4-5.8 6.5M4.8 7.8c1 1.9 2.7 3.2 4.9 3.9M10 17l3.5-8 3.5 8M11.2 14.3h4.6"),
    Speed => line!("M4.2 14.6a7.2 7.2 0 1 1 11.6 0M10 11.4l3.1-3.6"),
    Timer => line!("M10 5a6.1 6.1 0 1 0 0 12.2A6.1 6.1 0 0 0 10 5zM10 8v3.2l2 1.4M8 2.7h4"),
    People => line!("M7.6 9.4a2.7 2.7 0 1 0 0-5.4 2.7 2.7 0 0 0 0 5.4zM2.8 16c0-2.7 2-4.4 4.8-4.4s4.8 1.7 4.8 4.4M13 4.3a2.6 2.6 0 0 1 0 5M14.6 11.9c1.7.6 2.7 2 2.7 4.1"),
    Artist => line!("M10 9.6a3 3 0 1 0 0-6 3 3 0 0 0 0 6zM4.4 16.6c0-3 2.4-4.9 5.6-4.9s5.6 1.9 5.6 4.9"),
    Link => line!("M8.3 11.7l3.4-3.4M9 6l1.7-1.7a3.3 3.3 0 0 1 4.7 4.7L13.7 10.7M11 14l-1.7 1.7a3.3 3.3 0 0 1-4.7-4.7L6.3 9.3"),
    #[cfg(feature = "probe")]
    Radio => line!("M10 8.6a1.4 1.4 0 1 0 0 2.8 1.4 1.4 0 0 0 0-2.8zM6.7 6.7a4.7 4.7 0 0 0 0 6.6M13.3 6.7a4.7 4.7 0 0 1 0 6.6M4.3 4.3a8 8 0 0 0 0 11.4M15.7 4.3a8 8 0 0 1 0 11.4"),
    Note => line!("M8 14.5V4.5l8-1.5v10M8 14.5a2.2 2.2 0 1 1-4.4 0 2.2 2.2 0 0 1 4.4 0zM16 13a2.2 2.2 0 1 1-4.4 0 2.2 2.2 0 0 1 4.4 0z"),
    Open => line!("M8 4H4v12h12v-4M11.5 4H16v4.5M16 4l-7 7"),
    Return => line!("M16 5v5a2 2 0 0 1-2 2H4m3.3-3.3L4 12l3.3 3.3", "1.55"),
    Lock => line!("M5.8 9h8.4a1.2 1.2 0 0 1 1.2 1.2v5.1a1.2 1.2 0 0 1-1.2 1.2H5.8a1.2 1.2 0 0 1-1.2-1.2v-5.1A1.2 1.2 0 0 1 5.8 9zM7 9V6.5a3 3 0 0 1 6 0V9"),
    Grip => line!("M7.5 5.5h.01M12.5 5.5h.01M7.5 10h.01M12.5 10h.01M7.5 14.5h.01M12.5 14.5h.01", "2.2"),
    Pin => line!("M7 3.5h6M8 3.5v5L5.5 11.5h9L12 8.5v-5M10 11.5V17"),
    Mini => line!("M3 4.5h14v11H3zM10.5 10h4v3h-4z"),
    Sort => line!("M3.5 5.5h13M3.5 10h8.5M3.5 14.5h4.5"),
    Grid => line!("M3.5 3.5h5v5h-5zM11.5 3.5h5v5h-5zM3.5 11.5h5v5h-5zM11.5 11.5h5v5h-5z"),
    Rows => line!("M3.5 4h3v3h-3zM3.5 13h3v3h-3zM9.5 5.5h7M9.5 14.5h7"),
    Lines => line!("M3.5 5h13M3.5 10h8M3.5 15h5.5"),
    Settings => line!("M3 6h7.2M14.3 6H17M3 14h2.7M9.8 14H17M12.2 3.9a2.1 2.1 0 1 0 0 4.2 2.1 2.1 0 0 0 0-4.2zM7.8 11.9a2.1 2.1 0 1 0 0 4.2 2.1 2.1 0 0 0 0-4.2z"),
    Back => line!("M16 10H4.5M9 5.3 4.3 10 9 14.7"),
    Playback => line!("M7 4.5v11l8.6-5.5z"),
    Scrobble => line!("M10 12.5V4M6.8 7.2 10 4l3.2 3.2M4 12v3.2a1.3 1.3 0 0 0 1.3 1.3h9.4a1.3 1.3 0 0 0 1.3-1.3V12"),
    Chat => line!("M4.3 4h11.4A1.3 1.3 0 0 1 17 5.3v7a1.3 1.3 0 0 1-1.3 1.3H9.5L6 16.6v-3H4.3A1.3 1.3 0 0 1 3 12.3v-7A1.3 1.3 0 0 1 4.3 4z"),
    Look => line!("M10 2.8a7.2 7.2 0 1 0 0 14.4 7.2 7.2 0 0 0 0-14.4zM10 2.8v14.4M10 6.4h6.2M10 10h7.1M10 13.6h6.2"),
    Window => line!("M4.2 4h11.6A1.2 1.2 0 0 1 17 5.2v9.6a1.2 1.2 0 0 1-1.2 1.2H4.2A1.2 1.2 0 0 1 3 14.8V5.2A1.2 1.2 0 0 1 4.2 4zM3 7.6h14"),
    Keyboard => line!("M3 5.5h14v9H3zM6 8.5h.01M10 8.5h.01M14 8.5h.01M7 11.5h6"),
    Library => line!("M4 3.5v13M8 3.5v13M11.8 4.2l3.9 12.1"),
    History => line!("M3.3 10a6.9 6.9 0 1 0 2-4.9L3.3 7M3.3 3.3V7H7M10 6.4V10l2.5 1.6"),
    Stats => line!("M4.6 16v-4.8M8.2 16V5.4M11.9 16V8.4M15.5 16V3.9"),
    Disc => line!("M10 2.8a7.2 7.2 0 1 0 0 14.4 7.2 7.2 0 0 0 0-14.4zM10 8.3a1.7 1.7 0 1 0 0 3.4 1.7 1.7 0 0 0 0-3.4z"),
    Pen => line!("M4 16l.8-3.4L13.4 4l2.6 2.6-8.6 8.6zM11.6 5.8l2.6 2.6"),
    Folder => line!("M2.5 5a1.5 1.5 0 0 1 1.5-1.5h4l2 2h6a1.5 1.5 0 0 1 1.5 1.5v8a1.5 1.5 0 0 1-1.5 1.5H4A1.5 1.5 0 0 1 2.5 15z"),
    File => line!("M5 2.8h6.5L15.5 7v10.2H5zM11.3 3v4.2h4"),
    // What comes in from a file.
    Into => line!("M8 6.5V2.8h5l3.7 3.7v10.7H8v-3.7M12.8 3v3.7h3.7M2.8 10h8.4M8.7 7.3l2.7 2.7-2.7 2.7"),
    Globe => line!("M10 2.8a7.2 7.2 0 1 0 0 14.4 7.2 7.2 0 0 0 0-14.4zM2.9 10h14.2M10 2.8c2 2 3 4.5 3 7.2s-1 5.2-3 7.2c-2-2-3-4.5-3-7.2s1-5.2 3-7.2z"),
}
