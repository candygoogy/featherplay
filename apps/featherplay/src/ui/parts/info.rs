//! A button that stays with the last word of a title. Its explanation has
//! its own scroll and focus, and takes no room in the page.

use featherplay_core::tr;
use rune::{Align, Cx, HasPopup, InlineAlign, InlineBox, Key, ScrollSpec, Side, Span};

use super::button::{On, Spot, round};
use super::*;

pub(crate) struct Info {
    pub text: String,
    pub action: Option<El>,
    /// Where to go if the title itself disappears while reading.
    pub fallback: Option<&'static str>,
    marked: bool,
}

impl Info {
    pub(crate) fn new(text: String) -> Self {
        Self {
            text,
            action: None,
            fallback: None,
            marked: false,
        }
    }

    /// Translated paragraphs can put ** around the words to stress. Keep
    /// filenames and diagnostics literal, even if they contain those marks.
    pub(crate) fn prose(text: String) -> Self {
        Self {
            marked: true,
            ..Self::new(text)
        }
    }

    /// The wrapping title contains exactly `label`. Return the block that
    /// holds it so the card clears any description or prerequisite too.
    pub(crate) fn title(
        self,
        s: &State,
        cx: &Cx<State>,
        id: &'static str,
        label: &str,
        title: El,
        block: impl FnOnce(El) -> El,
    ) -> El {
        let open = s.info == Some(id);
        let key = format!("info-{id}");
        let name = tr!("More about {}", label);
        let mut button = button(s, Say::new(&key, &name), open).on_press(move |s: &mut State| {
            s.wheel.stop();
            s.info = Some(id);
        });
        let anchor = format!("info-block-{id}");
        if open {
            let card = self.card(s, cx, &anchor, Say::new(&key, label));
            button = button.portal("home-popup", card);
        }
        // Only the glyph needs a place on the line. The larger hit target
        // reaches above and below it without changing the line height.
        let slot = InlineBox::new(36., 16.)
            .align(InlineAlign::TextCenter)
            .keep_with_prev(true);
        let target = el().child(button.absolute(8., -6.));
        block(title.inline(label.len(), slot, target)).key(anchor)
    }

    fn card(self, s: &State, cx: &Cx<State>, anchor: &str, say: Say<'_>) -> El {
        let look = &s.look;
        let (width, height) = cx.window_size();
        let mut wide = 344_f32;
        let mut flip = true;
        if let Some([_, y, w, h]) = cx.window_layout(anchor) {
            // A wide row leaves a gap after the title column for its switch.
            if width >= 900. {
                wide = wide.min(w.max(200.));
            }
            flip = height - y - h - 20. < 112.;
        }
        let paragraph = |line: &str| {
            let mut plain = line.to_owned();
            let mut spans = Vec::new();
            if self.marked
                && let Some((before, rest)) = line.split_once("**")
                && let Some((lead, after)) = rest.split_once("**")
            {
                plain = format!("{before}{lead}{after}");
                spans.push(
                    Span::new(before.len(), before.len() + lead.len())
                        .weight(600.)
                        .color(look.ink),
                );
            }
            words(&plain, Type::Text, look.ink2)
                .spans(spans)
                .wrap_anywhere()
                .a11y_hidden()
        };
        let spoken = if self.marked {
            self.text.replace("**", "")
        } else {
            self.text.clone()
        };
        let has_action = self.action.is_some();
        let body = col()
            .key("info-text")
            .w_full()
            .min_h(0.)
            .shrink()
            // Leave room inside the scroll clip for an action's focus ring.
            .padding(5.)
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .scroll_fade(rune::ScrollFade::strength(12.))
            .role("group")
            .label(spoken)
            .focusable(true)
            .autofocus()
            .no_focus_ring()
            .on_key(move |s: &mut State, event, tx| {
                let leave = event.key == Key::Tab
                    && (!has_action || event.mods.shift || tx.focused() != Some("info-text"));
                if leave {
                    s.info = None;
                }
                leave || menu::page_key("info-text", event, tx)
            })
            .gap(9.)
            .children(self.text.lines().map(paragraph))
            .children(self.action);
        let card = float::surface(look, pop::CORNER)
            .key("info-card")
            .w(wide)
            .padding(11.)
            .role("dialog")
            .label(say.name)
            .focus_return(say.key)
            .modal(true, |s: &mut State| s.info = None)
            .modal_wheel_outside(true)
            .anchored_fit(anchor, Side::Bottom, Align::Start, 8.)
            .anchored_flip(flip)
            .anchored_flip_align(false)
            .anchored_margin(12.)
            .anchored_in("page-body")
            .on_unmount(move |s: &mut State, tx| {
                if s.info.take().is_some()
                    && let Some(key) = self.fallback
                {
                    tx.focus_when_shown(key, tx.focus_visible());
                }
                tx.live_only();
            })
            .child(body);
        motion::info(card, s.wheel.reduced.get())
    }
}

pub(crate) fn button(s: &State, say: Say<'_>, open: bool) -> El {
    let on = if open { On::Tone } else { On::Never };
    round(
        &s.look,
        Inks::plain(&s.look),
        Spot::Info,
        say,
        Glyph::Info,
        on,
    )
    .has_popup(HasPopup::Dialog)
    .expanded(open)
}
