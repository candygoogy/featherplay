use super::*;

#[test]
fn language_menu_stays_between_full_screen_and_more_and_keeps_focus() {
    let _scope = HeadlessScopeGuard::enter();
    for width in [480., 1100., 2560.] {
        let mut s = crate::probe::start("still-now-playing", true).unwrap();
        s.settings.nowplaying_side_open = false;
        let mut rt = with_lines(s, (width, 760.));
        rt.update(|s, _| preview_words(s, "original"));
        arrive(&mut rt);
        let button = "lyrics-language";
        let lyrics = rt.presented("song-lyrics").unwrap().0;
        assert!(rt.find(button).is_none());
        rt.click("song-lyrics");
        arrive(&mut rt);
        assert_eq!(rt.presented("song-lyrics").unwrap().0, lyrics);
        let more = rt.presented("lyrics-menu").unwrap().0;
        let [x, y, w, _] = rt.presented(button).expect("one language button").0;
        assert_eq!(y, more[1]);
        assert!(x + w <= more[0]);
        if width >= 800. {
            let full = rt.presented("lyrics-immersive").unwrap().0;
            assert!(full[0] + full[2] <= x && y > rt.presented("now-title").unwrap().0[1]);
        }
        let rows = ["lyrics-romanization-toggle", "lyrics-translation-toggle"];
        assert!(rt.find(rows[1]).is_none());
        rt.click(button);
        arrive(&mut rt);
        for key in rows {
            assert!(rt.find(key).is_some());
            rt.click(key);
            arrive(&mut rt);
            assert_eq!(rt.presented("lyrics-menu").unwrap().0, more);
            assert!(rt.find("lyrics-languages").is_some());
        }
        press(&mut rt, Key::Escape);
        arrive(&mut rt);
        assert!(rt.find(rows[1]).is_none());
        assert_eq!(rt.presented_focus_key(), Some(button));
    }
}
