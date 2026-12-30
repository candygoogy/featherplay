//! Offscreen Linux font probe. The desktop rig repeats this test with fontconfig
//! restricted to DejaVu, where it must report missing glyphs.

use featherplay_core::text::plain;
use featherplay_platform::memory::private_bytes;
use rune::render::cpu_boot::{self, Scene, Target};
use rune::text::{FontConfig, TextSystem};
use rune::{Cx, El, Env, RendererKind, Runtime, col};

use crate::ui::{FONTS, Theme, body, muted, title};

const SIZE: (u32, u32) = (1280, 800);
const TRACKS: &[(&str, &str)] = &[
    (
        "𝙡𝙪𝙪, 𝙣𝙤𝙨𝙜𝙤𝙫 - 𝙚𝙭 𝙛𝙧𝙚𝙪𝙣𝙙𝙞𝙣 ( 𝙎𝙡𝙤𝙬𝙚𝙙 ~ 𝙏𝙞𝙠𝙏𝙤𝙠 𝙑𝙚𝙧𝙨𝙞𝙤𝙣 )",
        "𝓑𝓵𝓸𝓸𝓭𝓶𝓸𝓸𝓷",
    ),
    (
        "【和訳/歌詞付き】Song of Wings Rise Above エースコンバット８",
        "Ace Combat 8",
    ),
    ("Группа крови", "Кино"),
    ("Σαν σήμερα", "Ελένη Βιτάλη"),
    ("أنا لحبيبي", "فيروز"),
    ("봄날", "방탄소년단"),
    ("月亮代表我的心", "邓丽君"),
    ("तुम ही हो", "अरिजीत सिंह"),
    ("Fire 🔥🎵 ✨", "Emoji ❤️ Band"),
];

fn view(t: &Theme, _: &mut Cx<Theme>) -> El {
    let (playing, artist) = TRACKS[0];
    let mut list = col()
        .w_full()
        .h_full()
        .fill(t.bg)
        .padding(32.)
        .gap(12.)
        .child(title(t, playing, 28.))
        .child(body(t, artist))
        .child(title(t, playing, 15.));
    for &(name, by) in TRACKS {
        list = list.child(body(t, name)).child(muted(t, by));
    }
    list
}

#[test]
fn titles_in_other_scripts_draw_no_notdef_boxes() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let (w, h) = SIZE;
    let mut rt = Runtime::with_text(
        Theme::new(&Default::default(), true),
        view,
        (w as f32, h as f32),
        Env::new(true, 1.),
        TextSystem::with_config(FontConfig::new().fonts(FONTS)),
    );
    rt.set_renderer_kind(RendererKind::Cpu);
    cpu_boot::attach_text(&mut rt.text.atlas);
    let before = private_bytes();
    rt.frame(0.);
    cpu_boot::fill_masks(&mut rt.text.atlas, 1);
    let core = rt.core();
    let scene = Scene::new(
        &core.instances,
        &core.text.atlas,
        &core.images,
        SIZE,
        core.clear_color(),
    )
    .srgb_blend(core.srgb_blend())
    .spatial_nodes(core.spatial_nodes());
    let mut pixels = vec![0; (w * h * 4) as usize];
    let report = cpu_boot::paint(&scene, &mut Target::new(&mut pixels, w, h), 1)
        .expect("paint the title and artist rows");
    let grew = private_bytes().saturating_sub(before);

    if let Some(dir) = std::env::var_os("FEATHERPLAY_TEST_SHOTS") {
        // The CPU target is BGRA over an opaque background.
        for pixel in pixels.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
        image::save_buffer(
            std::path::Path::new(&dir).join("glyph_fallback-scripts.png"),
            &pixels,
            w,
            h,
            image::ExtendedColorType::Rgba8,
        )
        .expect("write the glyph fallback snapshot");
    }
    assert!(report.glyph_px > 0, "no text painted");

    // Inspect the glyphs Rune actually laid out for this frame. Glyph zero
    // is .notdef, even when two fonts draw different missing-glyph boxes.
    let (playing, artist) = TRACKS[0];
    let expected = [playing, artist, playing]
        .into_iter()
        .chain(TRACKS.iter().flat_map(|&(name, by)| [name, by]));
    let mut rows = core
        .tree
        .nodes
        .iter()
        .filter_map(|n| Some((n.text_spec()?.content.as_str(), n.text_layout()?.single()?)));
    let mut boxes = 0;
    let mut missing = Vec::new();
    for raw in expected {
        let (shown, layout) = rows.next().unwrap_or_else(|| panic!("no layout for {raw}"));
        assert_eq!(shown, plain(raw));
        let line = layout.line(0).expect("one line per title or artist");
        assert_eq!(line.text_range(), 0..shown.len(), "truncated {shown}");
        let mut glyphs = line.glyph_runs().flat_map(|r| r.glyphs()).peekable();
        assert!(glyphs.peek().is_some(), "no glyphs for {shown}");
        let count = glyphs.filter(|g| g.id == 0).count();
        if count > 0 {
            boxes += count;
            missing.push(shown);
        }
    }
    assert_eq!(
        boxes, 0,
        "{boxes} glyphs drew as .notdef boxes in {missing:?}"
    );
    // Colour emoji (e.g. Noto Color Emoji's PNG CBDT strikes on Linux) must rasterize
    // colour glyphs rather than shaping to blank gaps when PNG decoding is missing.
    let color_glyphs = (1u32..=16)
        .take_while(|&i| core.text.color_glyph_opt(i).is_some())
        .count();
    assert!(
        color_glyphs >= 4,
        "expected at least 4 rasterized colour emoji glyphs, got {color_glyphs}"
    );
    // System fallback faces should be mapped from disk, including the CJK collection.
    assert!(
        grew < 40 * 1024 * 1024,
        "private memory grew {grew} bytes drawing the scripts"
    );
}
