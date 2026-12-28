use featherplay_controller::stats::{Ask, Now, Period, View, range};
use featherplay_core::{tr, trn};
use featherplay_platform::system::clock_format;
use featherplay_store::stats::civil;
use rune::{Cx, El, col, row};

use super::format::{count, date, listened, plays, step_label, weekday, weekday_of};
use super::{charts, enter, settings, tops};
use crate::home;
use crate::ui::parts::{Glyph, Inks, Say, button as buttons, choice};
use crate::ui::{Theme, body, button, muted, page_title, scroll, section, title};
use crate::{Page, State};

pub(crate) fn view(s: &State, _cx: &mut Cx<State>, column: &mut crate::stage::Column) -> El {
    let t = &s.theme;
    // Keep the counts close to the songs, as in History.
    let width = column.fit(crate::ui::size::SONG_COLUMN);
    // Room for the focus ring outside the first filter.
    let reach = 4.;
    let mut page = scroll("stats-page")
        .on_unmount(|s: &mut State, tx| {
            if s.library() != Page::Stats {
                s.stats.invalidate();
            }
            tx.live_only();
        })
        .w(width + 2. * reach)
        .ml(-reach)
        .px(reach)
        .gap(crate::ui::tokens::space::PAGE_GAP)
        .pb(32.)
        .child(page_title(t, tr!("Stats")));
    if !s.settings.keep_listening_stats {
        return page.child(
            button(t, "stats-settings", tr!("Settings"), false)
                .self_start()
                .on_press(|s: &mut State| s.navigate(Page::Settings)),
        );
    }
    let Some(v) = &s.stats.data else {
        return if s.stats.waiting() {
            page.child(crate::browse::loading_rows(s, width).key("stats-loading"))
        } else {
            let of = Glyph::Stats;
            let words = [
                /* tr */ "Your stats didn't load",
                /* tr */ "Nothing is lost.",
            ];
            let words = words.map(|text| s.tr(text));
            let words = words.each_ref().map(String::as_str);
            let again = home::again(s, "stats-retry", false, enter);
            page.child(home::quiet_page(s, of, words, Some(again), width))
        };
    };
    if v.nothing {
        let words = [
            tr!("Nothing played yet"),
            tr!(
                "Your stats are made from what you play here and kept on this PC. Nothing is sent."
            ),
        ];
        let go = home::act(s, "stats-home", "Go to Home")
            .on_press(|s: &mut State| s.navigate(Page::Home));
        let of = Glyph::Stats;
        return page
            .child(home::quiet_page(s, of, words, Some(go), width))
            .child(settings::past_controls(s));
    }
    let pending = v.ask != s.stats.ask;
    let slow = pending && s.stats.loading;
    page = page.child(periods(s, v, width, slow).key("stats-periods"));
    if slow {
        return page.child(muted(t, tr!("Loading")).key("stats-loading").role("status"));
    }
    // Keep the entire old answer in place until the new one can replace it.
    // No press, focus or screen reader can enter rows from the last count.
    let result = results(s, v, width);
    page.child(if pending {
        result.inert().a11y_hidden()
    } else {
        result
    })
}

fn results(s: &State, v: &View, width: f32) -> El {
    let t = &s.theme;
    let mut page = col().w_full().gap(20.);
    if v.first.is_none() {
        let line = if v.ask.back == 0 {
            tr!("Nothing played yet in this period.")
        } else {
            tr!("Nothing played in this period.")
        };
        return page.child(body(t, line).label(line).max_lines(0).wrap_anywhere());
    }
    if v.ask.period == Period::Year && v.total.plays > 0 {
        page = page.child(year(s, v, width).key("stats-recap"));
    }
    page = page
        .child(figures(t, v, width).key("stats-figures"))
        .child(charts::time(t, v, width).key("stats-time"));
    if !v.songs.is_empty() {
        page = page.child(tops::songs(s, v, width).key("stats-songs"));
    }
    if !v.artists.is_empty() {
        page = page.child(tops::tiles(s, &v.artists, true, width).key("stats-artists"));
    }
    if !v.albums.is_empty() {
        page = page.child(tops::tiles(s, &v.albums, false, width).key("stats-albums"));
    }
    page = page
        .child(charts::when(t, v, width).key("stats-when"))
        .child(moments(s, v).key("stats-moments"));
    if v.brought_in > 0 {
        page = page.child(
            muted(
                t,
                &trn!(
                    "Includes {} listen brought in from ListenBrainz."
                        | "Includes {} listens brought in from ListenBrainz." % v.brought_in,
                    count(v.brought_in)
                ),
            )
            .max_lines(0)
            .wrap_anywhere(),
        );
    }
    page
}

fn periods(s: &State, v: &View, width: f32, slow: bool) -> El {
    let t = &s.theme;
    let mut group = row().flex_wrap().gap(8.).center_y();
    let generation = s.stats.generation;
    let pick = |control: El, ask: Ask, last: bool| {
        control.on_press(move |s: &mut State, tx: &mut rune::Tx| {
            if s.page == Page::Stats && s.stats.generation == generation {
                // Earlier and Later go away at their limit. A second Enter
                // should not land on the player or the account menu.
                if last {
                    tx.focus("stats-date", tx.focus_visible());
                }
                s.stats.ask = ask;
                super::uncovered(s);
            }
        })
    };
    let periods = [
        (Period::Week, "stats-week", tr!("Week")),
        (Period::Month, "stats-month", tr!("Month")),
        (Period::Year, "stats-year", tr!("Year")),
        (Period::All, "stats-all", tr!("All time")),
    ];
    // Focus follows the request. Selection stays with the visible figures.
    let shown = if slow { s.stats.ask } else { v.ask };
    let chosen = periods
        .iter()
        .position(|(period, ..)| *period == shown.period);
    let still = s.wheel.reduced.get();
    let of = choice::Chips {
        key: "stats-range",
        names: &periods.map(|(_, _, name)| name),
        chosen,
        tab: false,
        room: width,
        still,
    };
    let list = row().label(tr!("Stats"));
    group = group.child(choice::chips(&s.look, list, &of, |i| {
        let (period, key, name) = periods[i];
        let chip = crate::ui::parts::target(&s.look, Say::new(key, name), false);
        pick(chip, Ask { period, back: 0 }, false)
    }));
    if shown.period != Period::All {
        let changing = shown.period != s.stats.ask.period;
        let ask = if changing { v.ask } else { s.stats.ask };
        let word =
            |key, name| buttons::words(Inks::plain(&s.look), &s.look, Say::new(key, name), false);
        let mut step = row().max_w(width).gap(14.).flex_wrap().center_y();
        // The figures stay dated until the count arrives. Step from the last
        // request, stopping at the first day with a play even on rapid presses.
        let now = Now(v.today * 86_400);
        let requested = range(ask, now, v.first_day);
        let [can_back, can_forward] = v.steps(ask, requested.0);
        let (from, to) = if slow { requested } else { (v.from, v.to) };
        let [earlier, later] = v.steps(shown, from);
        if earlier {
            let prev = Ask {
                back: ask.back.saturating_add(1),
                ..ask
            };
            let (start, _) = range(prev, now, v.first_day);
            step = step.child(pick(
                word("stats-earlier", tr!("Earlier")).disabled(!can_back),
                prev,
                !v.steps(prev, start)[0],
            ));
        }
        let date = body(t, &step_label(shown.period, from, to))
            .max_w(width)
            .max_lines(0)
            .wrap_anywhere()
            .key("stats-date")
            .focusable(true)
            .tab_index(-1)
            .keyboard_focus_only();
        step = step.child(crate::ui::tokens::ring(&s.look, date, false));
        if later {
            step = step.child(pick(
                word("stats-later", tr!("Later")).disabled(!can_forward),
                Ask {
                    back: ask.back.saturating_sub(1),
                    ..ask
                },
                ask.back == 1,
            ));
        }
        group = group.child(if changing {
            step.inert().a11y_hidden()
        } else {
            step
        });
    }
    group
}

fn figures(t: &Theme, v: &View, width: f32) -> El {
    let figures = [
        (tr!("Listened"), listened(v.total.heard)),
        (tr!("Plays"), count(v.total.plays)),
        (tr!("Artists"), count(v.artists_played)),
        (tr!("Songs new to you"), count(v.new_songs)),
    ];
    let n = if v.new_songs > 0 { 4 } else { 3 };
    let columns = if width >= 176. * n as f32 {
        n
    } else if width >= 328. {
        2
    } else {
        1
    };
    let mut group = row().flex_wrap().gap(12.);
    for (label, value) in &figures[..n] {
        let size = ((width + 12.) / columns as f32 - 12.).clamp(0., 240.);
        group = group.child(
            col()
                .w(size.floor())
                .gap(4.)
                .role("group")
                .label(format!("{label}: {value}"))
                .child(
                    crate::ui::figures::in_line(
                        title(t, value, if size >= 200. { 26. } else { 20. }),
                        value,
                    )
                    .help_when_truncated(value),
                )
                .child(muted(t, label).max_lines(0).wrap_anywhere()),
        );
    }
    group
}

fn moments(s: &State, v: &View) -> El {
    let t = &s.theme;
    let mut group = col().gap(14.).child(section(t, tr!("Moments")));
    let moment = |label: &str, line: String, value: String| {
        col()
            .gap(2.)
            .child(
                row()
                    .flex_wrap()
                    .gap(10.)
                    .justify_between()
                    .child(title(t, label, 15.))
                    .child(body(t, &value)),
            )
            .child(muted(t, &line).max_lines(0).wrap_anywhere())
    };
    if let Some((start, n)) = v.streak.filter(|s| s.1 >= 2) {
        let end = start + i64::from(n) - 1;
        let line = if end == v.today {
            tr!("You've played something every day since {}.", date(start))
        } else {
            tr!("From {} to {}.", date(start), date(end))
        };
        group = group.child(moment(
            tr!("Days in a row"),
            line,
            trn!("{} day" | "{} days" % n, count(n)),
        ));
    }
    if let Some((day, heard)) = v.busiest {
        group = group.child(moment(
            tr!("Busiest day"),
            format!("{} {}", weekday(weekday_of(day)), date(day)),
            listened(heard),
        ));
    }
    if v.new_songs > 0 {
        group = group.child(moment(
            tr!("New to you"),
            tr!("Songs and artists you played for the first time.").into(),
            format!(
                "{} · {}",
                trn!("{} song" | "{} songs" % v.new_songs, count(v.new_songs)),
                trn!(
                    "{} artist" | "{} artists" % v.new_artists,
                    count(v.new_artists)
                )
            ),
        ));
    }
    if let Some((r, at)) = &v.first {
        let label = match v.ask.period {
            Period::Week => tr!("First song of the week"),
            Period::Month => tr!("First song of the month"),
            Period::Year => tr!("First song of the year"),
            Period::All => tr!("The first song kept"),
        };
        let clock = clock_format().time(at.rem_euclid(86_400) as u64 / 60);
        let line = tr!("{}, {} at {}", r.title, date(at.div_euclid(86_400)), clock);
        group = group.child(
            row()
                .gap(10.)
                .center_y()
                .child(s.image(r.thumb.as_deref(), 44.))
                .child(moment(label, line, String::new()).grow(1.).min_w(0.)),
        );
    }
    group
}

fn year(s: &State, v: &View, width: f32) -> El {
    let t = &s.theme;
    let mut summary = col()
        .gap(4.)
        .grow(1.)
        .min_w(0.)
        .child(section(t, &tr!("Your {}", civil(v.from).0)));
    for line in year_lines(v) {
        summary = summary.child(body(t, &line).max_lines(0).wrap_anywhere());
    }
    let mut block = row().gap(16.).center_y();
    if width >= 480.
        && let Some(song) = v.songs.first()
    {
        block = block.child(s.image(song.record.thumb.as_deref(), 112.));
    }
    block.child(summary)
}

fn year_lines(v: &View) -> Vec<String> {
    let mut lines = vec![tr!("You listened for {}.", listened(v.total.heard))];
    if let Some(a) = v.artists.first() {
        lines.push(tr!(
            "{} was with you most: {}.",
            a.name,
            plays(a.tally.plays)
        ));
    }
    if let Some(s) = v.songs.first() {
        lines.push(tr!(
            "Your song of the year: {}, {}.",
            s.record.title,
            plays(s.tally.plays)
        ));
    }
    if let Some((name, at)) = &v.first_new_artist {
        lines.push(format!(
            "{} {}",
            trn!(
                "You found {} artist new to you."
                    | "You found {} artists new to you." % v.new_artists,
                count(v.new_artists)
            ),
            tr!(
                "The first was {}, on {}.",
                name,
                date(at.div_euclid(86_400))
            )
        ));
    }
    if let Some(first) = v
        .first_day
        .filter(|d| (v.from..v.to).contains(d) && *d > v.from)
    {
        lines.push(tr!("featherplay began keeping these on {}.", date(first)));
    }
    lines
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn back_waits_for_the_count_before_restoring_the_stats_list() {
    use crate::browse::tests::{still, wait_for};
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut rt = still(
        crate::probe::start("stats", true).unwrap(),
        crate::ui::size::LEAST,
    );
    wait_for(&mut rt, "figures", |rt| rt.state.stats.counted());
    rt.update(|s, tx| {
        s.stats.expanded = true;
        tx.scroll_to_instant("stats-page", 0., 240.);
    });
    rt.frame(0.1);
    rt.frame(0.1);
    let left = rt.scroll_offset_f64("stats-page").unwrap().1;
    assert!(left > 0.);
    rt.update(|s, _| s.navigate(crate::Page::Settings));
    rt.frame(0.1);
    let (release, hold) = std::sync::mpsc::channel();
    rt.update(|s, _| {
        s.stats.hold = Some(hold);
        s.back();
    });
    for _ in 0..8 {
        rt.frame(0.1);
    }
    drop(release);
    wait_for(&mut rt, "recount", |rt| rt.state.stats.counted());
    for _ in 0..6 {
        rt.frame(0.1);
    }
    assert_eq!(rt.scroll_offset_f64("stats-page").unwrap().1, left);
    assert!(rt.state.stats.expanded);
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn an_empty_week_across_new_year_shows_the_whole_range_and_message() {
    use crate::probe;
    use featherplay_store::stats::days_from_civil;

    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let from = days_from_civil(2026, 12, 28);
    let mut clipped = Vec::new();
    for lang in ["pt-BR", "qps-ploc"] {
        let mut s = probe::start("stats", true).unwrap();
        s.settings.zoom = 150;
        s.settings.language = lang.into();
        crate::i18n::Language::new(&s.settings);
        s.stats.hold_count(false);
        s.stats.ask = Ask {
            period: Period::Week,
            back: 0,
        };
        s.stats.data = Some(View {
            ask: s.stats.ask,
            first_day: Some(from - 15),
            today: from,
            from,
            to: from + 7,
            ..Default::default()
        });
        let rt = probe::reduced(s, (480., 600.));
        let [x, _, w, _] = rt.presented("stats-page").unwrap().0;
        let elements = rt.elements();
        for line in [
            step_label(Period::Week, from, from + 7),
            tr!("Nothing played yet in this period.").to_owned(),
        ] {
            let item = elements
                .iter()
                .find(|e| e.text.as_deref() == Some(&line))
                .unwrap();
            let [left, _, width, _] = item.rect;
            if item.text_cut || left < x || left + width > x + w + 1. {
                clipped.push(line);
            }
        }
    }
    assert!(clipped.is_empty(), "clipped text: {clipped:?}");
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn reaching_either_end_keeps_the_keyboard_on_the_date() {
    use crate::probe;
    use std::time::{Duration, Instant};

    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut s = probe::start("stats", true).unwrap();
    s.settings.zoom = 150;
    let mut rt = probe::reduced(s, (480., 600.));
    let counted = |rt: &mut rune::Runtime<State>| {
        let deadline = Instant::now() + Duration::from_secs(3);
        while !rt.state.stats.counted() {
            assert!(Instant::now() < deadline, "waiting for stats");
            std::thread::park_timeout(Duration::from_millis(5));
            rt.frame(0.005);
        }
        rt.frame(0.2);
    };
    counted(&mut rt);
    rt.update(|_, tx| tx.focus("stats-year", true));
    rt.frame(0.);
    probe::press(&mut rt, rune::Key::Enter);
    counted(&mut rt);
    for key in ["stats-earlier", "stats-later"] {
        rt.update(move |_, tx| tx.focus(key, true));
        rt.frame(0.);
        // The fixture spans two or three calendar years, depending on today.
        for _ in 0..2 {
            assert_eq!(rt.presented_focus_key(), Some(key));
            probe::press(&mut rt, rune::Key::Enter);
            counted(&mut rt);
            if rt.presented(key).is_none() {
                break;
            }
        }
        assert_eq!(rt.presented_focus_key(), Some("stats-date"));
        let shown = rt.state.stats.ask;
        probe::press(&mut rt, rune::Key::Enter);
        assert_eq!(rt.state.page, Page::Stats);
        assert_eq!(rt.state.stats.ask, shown);
    }
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn choosing_a_period_keeps_focus_and_refreshes_in_place() {
    use crate::browse::tests::{still, wait_for};
    use crate::probe;
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut rt = still(probe::start("stats", true).unwrap(), crate::ui::size::LEAST);
    wait_for(&mut rt, "periods", |rt| rt.find("stats-all").is_some());
    // Hold the answer on Month, first for a quick change and then a slow one.
    rt.update(|_, tx| tx.scroll_to_instant("stats-page", 0., 48.));
    rt.frame(0.);
    let place = |rt: &rune::Runtime<State>| {
        ["stats-figures", "stats-songs", "stats-moments"].map(|key| {
            rt.presented(key)
                .unwrap_or_else(|| panic!("missing {key}"))
                .0
        })
    };
    let before = place(&rt);
    let offset = rt.scroll_offset_f64("stats-page").unwrap().1;
    assert!(offset > 0.);
    let generation = rt.state.stats.generation;
    assert!(super::top_song(&rt.state, generation, 0).is_some());
    let totals = |rt: &rune::Runtime<State>| {
        rt.accessibility_tree()
            .nodes
            .iter()
            .any(|(_, n)| n.label().is_some_and(|label| label.starts_with("Plays: ")))
    };
    assert!(totals(&rt));
    for ask in [
        Ask {
            period: Period::All,
            back: 0,
        },
        Ask {
            period: Period::Month,
            back: 1,
        },
    ] {
        rt.update(|s, _| s.stats.ask = ask);
        rt.frame(0.);
        assert!(rt.presented("stats-loading").is_none(), "{ask:?} blinked");
        assert_eq!(place(&rt), before);
        assert_eq!(rt.scroll_offset_f64("stats-page").unwrap().1, offset);
        assert!(super::top_song(&rt.state, generation, 0).is_none());
        assert!(!totals(&rt));
        let tree = rt.accessibility_tree();
        let checked = tree.nodes.iter().find(|(_, n)| {
            n.author_id() == Some("stats-month") && format!("{:?}", n.toggled()) == "Some(True)"
        });
        assert!(checked.is_some(), "the figures still belong to Month");
    }
    let (release, hold) = std::sync::mpsc::channel();
    rt.update(|s, tx| {
        tx.focus("stats-earlier", true);
        s.stats.hold = Some(hold);
        super::uncovered(s);
    });
    wait_for(&mut rt, "slow count", |rt| {
        rt.presented("stats-loading").is_some()
    });
    assert_eq!(rt.presented_focus_key(), Some("stats-earlier"));
    assert!(rt.presented("stats-later").is_some());
    assert!(rt.presented("stats-loading").is_some());
    assert!(rt.presented("stats-songs").is_none());
    let (finish, hold) = std::sync::mpsc::channel();
    rt.update(|s, _| {
        s.stats.ask = Ask {
            period: Period::All,
            back: 0,
        };
        s.stats.hold = Some(hold);
        super::uncovered(s);
    });
    rt.frame(0.);
    assert!(rt.presented("stats-all").is_some());
    assert!(
        rt.presented("stats-figures").is_none(),
        "old month under All time"
    );
    assert!(rt.presented("stats-loading").is_some());
    drop(release);
    drop(finish);
    wait_for(&mut rt, "slow all time", |rt| {
        rt.state
            .stats
            .data
            .as_ref()
            .is_some_and(|v| v.ask.period == Period::All)
    });
    rt.click("stats-month");
    wait_for(&mut rt, "month", |rt| {
        rt.state
            .stats
            .data
            .as_ref()
            .is_some_and(|v| v.ask == Ask::default())
    });
    // The first step has been requested, but the previous month is still drawn.
    rt.update(|s, _| s.stats.ask.back = 1);
    rt.frame(0.);
    rt.click("stats-earlier");
    assert_eq!(rt.state.stats.ask.back, 2);
    wait_for(&mut rt, "two months back", |rt| {
        rt.state
            .stats
            .data
            .as_ref()
            .is_some_and(|v| v.ask.back == 2)
    });
    rt.update(|_, tx| tx.focus("stats-all", true));
    rt.frame(0.);
    assert_eq!(rt.presented_focus_key(), Some("stats-all"));
    probe::press(&mut rt, rune::Key::Enter);
    assert_eq!(rt.state.stats.ask.period, Period::All, "request on Enter");
    wait_for(&mut rt, "all time", |rt| {
        rt.state
            .stats
            .data
            .as_ref()
            .is_some_and(|v| v.ask.period == Period::All)
    });
    assert_eq!(rt.presented_focus_key(), Some("stats-all"));
    let counted = rt.state.stats.generation;
    probe::press(&mut rt, rune::Key::Enter);
    assert_ne!(rt.state.stats.generation, counted);
    assert!(rt.state.stats.data.is_some());
    assert_eq!(rt.presented_focus_key(), Some("stats-all"));
    probe::press(&mut rt, rune::Key::Left);
    assert_eq!(rt.presented_focus_key(), Some("stats-year"));
    assert_eq!(rt.state.stats.ask.period, Period::Year);
}
