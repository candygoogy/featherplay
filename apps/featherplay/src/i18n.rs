//! The UI, controller and desktop integrations share a single built-in gettext catalogue.

use featherplay_core::i18n;
use featherplay_store::Settings;

mod labels;

mod generated {
    include!(concat!(env!("OUT_DIR"), "/catalog.rs"));
}
use generated::CATALOG;

/// Inflates one bundled language's table (written by `rune_i18n::pack`) on first use.
fn inflate(deflated: &[u8]) -> &'static [i18n::Entry] {
    use std::io::Read;

    let mut raw = Vec::new();
    flate2::read::DeflateDecoder::new(deflated)
        .read_to_end(&mut raw)
        .expect("inflate translation catalog");
    let mut pos = 0;
    let take_u32 = |pos: &mut usize| -> usize {
        let v = u32::from_le_bytes(raw[*pos..*pos + 4].try_into().expect("u32")) as usize;
        *pos += 4;
        v
    };
    let take_u16 = |pos: &mut usize| -> usize {
        let v = u16::from_le_bytes(raw[*pos..*pos + 2].try_into().expect("u16")) as usize;
        *pos += 2;
        v
    };

    let text_len = take_u32(&mut pos);
    let text: &'static str = Box::leak(
        std::str::from_utf8(&raw[pos..pos + text_len])
            .expect("valid utf-8 catalog")
            .to_owned()
            .into_boxed_str(),
    );
    pos += text_len;

    let count = take_u32(&mut pos);
    let total_forms = take_u32(&mut pos);
    let mut all_forms = Vec::with_capacity(total_forms);
    let mut spans = Vec::with_capacity(count);
    let mut cursor = 0;
    let mut take_str = |len: usize| -> &'static str {
        let s = &text[cursor..cursor + len];
        cursor += len;
        s
    };
    for _ in 0..count {
        let context = take_str(take_u16(&mut pos));
        let id = take_str(take_u16(&mut pos));
        let n = raw[pos] as usize;
        pos += 1;
        let start = all_forms.len();
        for _ in 0..n {
            all_forms.push(take_str(take_u16(&mut pos)));
        }
        spans.push((context, id, start..all_forms.len()));
    }
    let all_forms: &'static [&'static str] = Box::leak(all_forms.into_boxed_slice());
    let entries: Vec<i18n::Entry> = spans
        .into_iter()
        .map(|(context, id, range)| i18n::Entry {
            context,
            id,
            forms: &all_forms[range],
        })
        .collect();
    Box::leak(entries.into_boxed_slice())
}

const PSEUDO: &str = "qps-ploc";

/// Select the language on startup and after settings changes. Lookups use the same
/// atomic selection as tr! and trn! on the controller and desktop threads.
pub(crate) struct Language;

impl Language {
    pub fn new(settings: &Settings) -> Self {
        let forced = std::env::var("FEATHERPLAY_LANGUAGE").ok();
        Self::choose(resolve(
            &settings.language,
            forced.as_deref(),
            featherplay_platform::system::languages,
        ))
    }

    fn choose(code: &'static str) -> Self {
        i18n::install(&CATALOG);
        i18n::select(code);
        rune::labels::set_locale(code);
        rune::set_labels(labels::name);
        Self
    }

    /// Return the translated template intact. Use featherplay_core::tr! with arguments
    /// for indexed interpolation, and trn! for count-dependent messages.
    pub fn tr(&self, msg: &'static str) -> String {
        i18n::text("", msg).to_owned()
    }
}

/// Only an explicit choice can select the debug pseudolocale. An invalid override
/// is ignored and an old or unknown setting follows the system.
fn resolve(
    setting: &str,
    forced: Option<&str>,
    preferred: impl FnOnce() -> Vec<String>,
) -> &'static str {
    let explicit = |code: &str| {
        if code == "en" {
            return Some("en");
        }
        CATALOG
            .languages
            .iter()
            .find(|l| l.code == code)
            .map(|l| l.code)
    };
    if let Some(code) = forced
        .map(str::trim)
        .and_then(explicit)
        .or_else(|| explicit(setting))
    {
        return code;
    }
    let available: Vec<_> = std::iter::once("en")
        .chain(
            CATALOG
                .languages
                .iter()
                .map(|l| l.code)
                .filter(|c| *c != PSEUDO),
        )
        .collect();
    i18n::best_match(&preferred(), &available).unwrap_or("en")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_choices_override_system_preferences() {
        let preferred = || vec![PSEUDO.into(), "pt_BR".into()];
        for setting in ["system", "", "no-longer-bundled"] {
            assert_eq!(resolve(setting, None, preferred), "pt-BR");
        }
        assert_eq!(
            resolve("system", None, || vec!["en-US".into(), "pt".into()]),
            "en"
        );
        let unused = || panic!("an explicit choice needs no system language list");
        assert_eq!(resolve("en", Some("missing"), unused), "en");
        assert_eq!(resolve("en", Some(" pt-BR "), unused), "pt-BR");
        assert_eq!(resolve("pt-BR", Some("en"), unused), "en");
        assert_eq!(
            resolve("en", Some(PSEUDO), unused),
            if cfg!(debug_assertions) { PSEUDO } else { "en" }
        );
    }

    #[test]
    fn switching_changes_both_window_and_controller_messages() {
        use rune::{Label, labels::label};
        let ui = Language::choose("pt-BR");
        assert_eq!(
            [Label::Cut, Label::Copy, Label::Paste, Label::SelectAll].map(label),
            ["Cortar", "Copiar", "Colar", "Selecionar tudo"]
        );
        assert_eq!(label(Label::MatchCount(2, 5)), "2 de 5");
        assert_eq!(label(Label::Menu("Edit")), "Editar");
        assert_eq!(label(Label::About("featherplay")), "Sobre featherplay");
        assert_eq!(label(Label::MoreNestedLines(2)), "Mais 2 linhas aninhadas");
        assert_eq!(label(Label::Key("Space")), "Espaço");
        assert_eq!(rune::labels::locale().as_deref(), Some("pt-BR"));
        assert_eq!(ui.tr("Settings"), "Configurações");
        assert_eq!(ui.tr("Now playing: {}"), "Tocando agora: {}");
        assert_eq!(
            featherplay_core::tr!("Now playing: {}", "Água"),
            "Tocando agora: Água"
        );
        assert_eq!(
            featherplay_core::trn!("{n} song" | "{n} songs" % 0),
            "0 música"
        );
        let missing = "Missing catalogue entry";
        assert_eq!(ui.tr(missing), missing);
        if cfg!(debug_assertions) {
            Language::choose(PSEUDO);
            assert_eq!(ui.tr("Settings"), "[Settings]");
            assert_eq!(label(Label::Cut), "[Cut]");
        }
        Language::choose("en");
        assert_eq!(label(Label::SelectAll), "Select All");
        assert_eq!(rune::labels::locale().as_deref(), Some("en"));
        assert_eq!(ui.tr("Settings"), "Settings");
        assert_eq!(
            featherplay_core::trn!("{n} song" | "{n} songs" % 0),
            "0 songs"
        );
    }
}
