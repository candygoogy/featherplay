//! A downloaded .deb, .rpm or .pisi that the desktop didn't install: the command that does it, in
//! a question over whatever page the person is on. The update can be begun from Settings,
//! from its own card and from the one after a song that stopped.
use std::sync::Arc;

use featherplay_controller::updates::install::{OpenError, Package};
use featherplay_core::tr;
use rune::{El, LiveRegion, col};

use crate::State;
use crate::ui::parts::{dialog, pop::Entry as _, words};
use crate::ui::tokens::Type;

pub(super) struct Command {
    why: String,
    line: Arc<String>,
    /// Whether the clipboard took it, once it was asked to.
    copied: Option<bool>,
}

#[cfg_attr(feature = "probe", allow(dead_code))]
pub(crate) fn show(s: &mut State, package: Package, error: &OpenError, line: String) {
    let why = match error {
        OpenError::NoInstaller => {
            let extension = match package {
                Package::Deb => ".deb",
                Package::Rpm => ".rpm",
                Package::Pisi => ".pisi",
            };
            tr!("Nothing on this desktop opens {} packages.", extension)
        }
        _ => tr!("The installer couldn't open the package.").into(),
    };
    s.preferences.package = Some(Command {
        why,
        line: Arc::new(line),
        copied: None,
    });
}

pub(crate) fn asks(s: &State) -> bool {
    s.preferences.package.is_some()
}

pub(crate) fn leave(s: &mut State) {
    s.preferences.package = None;
}

pub(crate) fn question(s: &State, window: f32) -> Option<El> {
    let Command { why, line, copied } = s.preferences.package.as_ref()?;
    let title = s.tr("Install the update in a terminal");
    let what = s.tr("Run this command to install the update. You may need your password.");
    let failed = (*copied == Some(false)).then(|| s.tr("Couldn't copy the command. Try again."));
    let says = [
        dialog::title(s, &title),
        col()
            .w_full()
            .gap(8.)
            .children([why, &what].map(|text| words(text, Type::Text, s.look.ink2))),
        super::about::command(&s.look, line, None).key("package-command"),
    ];
    let failed = failed.map(|text| words(&text, Type::Text, s.look.ink));
    let done = s.tr("Done");
    let copy = match copied {
        Some(true) => s.tr("Copied"),
        _ => s.tr("Copy"),
    };
    let copies = {
        let line = line.clone();
        dialog::answer(s, "package-copy", &copy, true)
            .autofocus()
            .on_entry(move |_, tx| {
                let line = line.clone();
                tx.copy_then((*line).clone(), move |s: &mut State, result, tx| {
                    if let Some(command) = &mut s.preferences.package
                        && Arc::ptr_eq(&command.line, &line)
                    {
                        command.copied = Some(result.is_ok());
                        let said = match result {
                            Ok(()) => s.tr("Copied"),
                            Err(_) => s.tr("Couldn't copy the command. Try again."),
                        };
                        tx.announce(said, LiveRegion::Polite);
                    }
                });
            })
    };
    let answers = dialog::answers(
        dialog::wide(window) - 2. * dialog::PAD,
        [
            (
                &done,
                dialog::answer(s, "package-done", &done, false).on_entry(|s, _| leave(s)),
            ),
            (&copy, copies),
        ],
    );
    let says = says.into_iter().chain(failed);
    Some(dialog::question(
        s,
        "package-dialog",
        &title,
        window,
        says,
        answers,
    ))
}

#[cfg(all(test, feature = "probe"))]
mod tests {
    use super::*;
    use rune::{CopyError, Key, tooling::HeadlessScopeGuard};

    const LINE: &str = "sudo apt install '/home/ada/My cache/updates/featherplay_99.0.0_amd64.deb'";

    #[test]
    fn the_command_is_in_sight_wherever_the_update_was_begun() {
        let _scope = HeadlessScopeGuard::enter();
        for (page, size) in [
            ("still-home", (480., 600.)),
            ("still-home", (1280., 800.)),
            ("settings/about", (480., 600.)),
            ("settings/about", (1280., 800.)),
        ] {
            let mut s = crate::probe::start(page, true).unwrap();
            show(&mut s, Package::Deb, &OpenError::NoInstaller, LINE.into());
            assert!(s.asking());
            let mut rt = crate::browse::tests::still(s, size);
            crate::probe::ceilings::settle(&mut rt);
            for key in ["package-command", "package-copy", "package-done"] {
                let [x, y, w, h] = rt.presented(key).unwrap().0;
                assert!(
                    w > 0. && h > 0. && x >= 0. && y >= 0. && x + w <= size.0 && y + h <= size.1,
                    "{key} on {page} at {size:?}"
                );
            }
            assert_eq!(rt.presented_focus_key(), Some("package-copy"));

            // The clipboard refuses, then takes it.
            for result in [Err(CopyError::Failed("busy".into())), Ok(())] {
                let ok = result.is_ok();
                rt.click("package-copy");
                let write = rt.take_copy_request().expect("Copy copies");
                assert_eq!(&*write, LINE);
                assert!(rt.complete_copy(write.id().unwrap(), result));
                rt.frame(0.02);
                let command = rt.state.preferences.package.as_ref().unwrap();
                assert_eq!(command.copied, Some(ok));
            }
            rt.click("package-copy");
            let old = rt.take_copy_request().unwrap();
            leave(&mut rt.state);
            show(
                &mut rt.state,
                Package::Deb,
                &OpenError::NoInstaller,
                LINE.into(),
            );
            assert!(rt.complete_copy(old.id().unwrap(), Ok(())));
            rt.frame(0.02);
            assert_eq!(rt.state.preferences.package.as_ref().unwrap().copied, None);
            if size.0 < 500. {
                rt.key(Key::Escape.into());
                rt.key_up(Key::Escape.into());
            } else {
                rt.click("package-done");
            }
            rt.frame(0.02);
            assert!(!rt.state.asking());
        }
    }

    #[test]
    fn it_says_why_the_desktop_did_not_install_the_package() {
        let mut s = crate::probe::start("still-home", true).unwrap();
        for (package, error, why) in [
            (
                Package::Deb,
                OpenError::NoInstaller,
                "Nothing on this desktop opens .deb packages.",
            ),
            (
                Package::Rpm,
                OpenError::NoInstaller,
                "Nothing on this desktop opens .rpm packages.",
            ),
            (
                Package::Pisi,
                OpenError::NoInstaller,
                "Nothing on this desktop opens .pisi packages.",
            ),
            (
                Package::Rpm,
                OpenError::Failed("exit 1".into()),
                "The installer couldn't open the package.",
            ),
        ] {
            show(&mut s, package, &error, LINE.into());
            assert_eq!(s.preferences.package.as_ref().unwrap().why, why);
        }
    }
}
