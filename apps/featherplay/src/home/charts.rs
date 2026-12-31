//! A chart response owns both the picker and its shelves. A country change
//! keeps the previous pair on screen until the service supplies the new one.

use featherplay_ytm::{Charts, HomeItem, HomeShelf};
#[cfg(all(test, feature = "probe"))]
use rune::Key;
use rune::{Align, El};
use tokio::task::JoinHandle;

use super::{State, Tab, clean_explore, origin, request};
use crate::ui::parts::{Can, Say, dropdown};

const ANCHOR: &str = "chart-country";

#[derive(Default)]
pub(super) struct ChartTab {
    pub data: Option<Charts>,
    pub offsets: super::Offsets,
    pub task: Option<(u64, JoinHandle<()>)>,
    pub open: bool,
    // Remember the requested code on failure so Try again retries that country.
    pub requested: Option<String>,
}

impl ChartTab {
    pub fn shelves(&self) -> &[HomeShelf] {
        self.data.as_ref().map_or(&[], |c| &c.shelves)
    }

    pub fn accept(&mut self, mut charts: Charts) {
        clean_explore(&mut charts.shelves);
        if !charts.artists.is_empty() {
            charts.shelves.push(HomeShelf {
                title: "Top artists".into(),
                strapline: None,
                items: std::mem::take(&mut charts.artists)
                    .into_iter()
                    .map(|a| HomeItem::Artist(a.artist))
                    .collect(),
            });
        }
        self.requested.clone_from(&charts.country);
        self.data = Some(charts);
        self.offsets.get_mut().clear();
        self.open = false;
    }
}

fn selected(charts: &Charts) -> Option<usize> {
    let code = charts.country.as_deref()?;
    charts.countries.iter().position(|c| c.code == code)
}

fn close(s: &mut State) {
    s.home.charts.open = false;
}

fn pick(s: &mut State, generation: u64, index: usize) {
    if !s.home.charts.open || origin(s, generation).is_none() {
        return;
    }
    close(s);
    let Some(charts) = &s.home.charts.data else {
        return;
    };
    let Some(country) = charts.countries.get(index) else {
        return;
    };
    if charts.country.as_deref() != Some(country.code.as_str()) {
        s.home.charts.requested = Some(country.code.clone());
        request(s, false);
    }
}

pub(super) fn picker(s: &State, width: f32) -> Option<El> {
    let tab = &s.home.charts;
    let charts = tab.data.as_ref()?;
    let current = selected(charts)?;
    let name = &charts.countries[current].name;
    let generation = s.home.generation;
    let label = s.tr("Country, {}").replace("{}", name);
    let busy = tab.task.is_some();
    let say = Say::new(ANCHOR, &label).can(if busy { Can::Busy } else { Can::Yes });
    let mut field = dropdown::trigger(s, say, name, width, tab.open)
        .disabled(busy)
        .self_start()
        .shrink_by(0.);
    field = dropdown::opens(field, move |s, _| {
        if s.home.tab == Tab::Charts && !s.home.loading() && origin(s, generation).is_some() {
            s.home.charts.open = true;
        }
    });
    if tab.open {
        let mut list = dropdown::List::new("chart-countries", width, "option");
        for (i, country) in charts.countries.iter().enumerate() {
            let key = format!("chart-country-{i}");
            list.add(
                &s.look,
                Say::new(&key, &country.name),
                &country.code,
                "",
                i == current,
                move |s, _| pick(s, generation, i),
            );
        }
        field = field.portal(
            "home-popup",
            list.show(
                s,
                "chart-country-menu",
                &s.tr("Countries"),
                Align::Start,
                "listbox",
                close,
            ),
        );
    }
    Some(field)
}

#[cfg(test)]
mod tests {
    use super::*;
    use featherplay_controller::fixtures::{FixtureSet, Fixtures};

    #[test]
    fn country_and_playlist_authors_follow_the_response() {
        let mut charts = Fixtures::load_set(FixtureSet::Recorded)
            .unwrap()
            .charts()
            .unwrap();
        for (code, index) in [(Some("ZZ"), Some(1)), (Some("XX"), None), (None, None)] {
            charts.country = code.map(str::to_owned);
            assert_eq!(selected(&charts), index);
        }
        for (item, by) in charts.shelves[0]
            .items
            .iter_mut()
            .zip(["YouTube Charts", "Listener"])
        {
            let HomeItem::Playlist(p) = item else {
                panic!("expected a chart playlist")
            };
            p.author = Some(by.to_owned());
        }
        let mut tab = ChartTab::default();
        tab.accept(charts);
        let [HomeItem::Playlist(first), HomeItem::Playlist(second), ..] =
            &tab.shelves()[0].items[..]
        else {
            panic!("expected chart playlists");
        };
        assert_eq!(first.author, None);
        assert_eq!(second.author.as_deref(), Some("Listener"));
    }

    #[cfg(feature = "probe")]
    #[test]
    fn picking_a_country_fetches_once_and_keeps_the_result_across_tabs() {
        use super::super::{reset, select};
        use rune::tooling::HeadlessScopeGuard;
        use std::time::{Duration, Instant};

        fn settle(rt: &mut rune::Runtime<State>) {
            let deadline = Instant::now() + Duration::from_secs(10);
            while rt.state.home.loading() || rt.state.home.charts.task.is_some() {
                assert!(Instant::now() < deadline, "waiting for Explore");
                std::thread::park_timeout(Duration::from_millis(5));
                rt.frame(0.005);
            }
            assert!(rt.state.home.error.is_none());
        }

        let _scope = HeadlessScopeGuard::enter();
        let state = crate::probe::start("explore", true).unwrap();
        let fixtures = state.transport.catalog.fixtures().unwrap();
        let mut rt = crate::browse::tests::window(state, (1100., 760.));
        rt.click("tab-charts");
        settle(&mut rt);
        rt.click(ANCHOR);
        rt.key(Key::Escape.into());
        rt.key_up(Key::Escape.into());
        rt.frame(1. / 60.);
        assert!(!rt.state.home.charts.open);
        rt.click(ANCHOR);
        rt.click("chart-country-0");
        assert!(!rt.state.home.charts.open);
        assert_eq!(fixtures.reads("explore_charts"), 1);

        rt.click(ANCHOR);
        rt.click("chart-country-1");
        settle(&mut rt);
        assert_eq!(fixtures.reads("explore_charts"), 2);
        // Dispatch the same selection and change tabs before polling the
        // response, even if a fixture read completes inside the click frame.
        rt.click(ANCHOR);
        let generation = rt.state.home.generation;
        pick(&mut rt.state, generation, 1);
        assert_eq!(rt.state.home.charts.requested.as_deref(), Some("ZZ"));
        select(&mut rt.state, Tab::Moods);
        settle(&mut rt);
        assert!(rt.state.home.tab == Tab::Moods);
        rt.click("tab-charts");
        assert_eq!(fixtures.reads("explore_charts"), 3);
        // The only recording is Italy. The picker follows the reply even when
        // the service returned a different country from the one requested.
        assert_eq!(rt.state.home.charts.requested.as_deref(), Some("IT"));
        assert!(rt.find(ANCHOR).is_some());

        reset(&mut rt.state);
        assert!(rt.state.home.charts.data.is_none());
        assert!(rt.state.home.charts.requested.is_none());
    }
}
