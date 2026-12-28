//! Compile every language into a deflated binary table shared by the UI and the other crates.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::PathBuf;

use flate2::Compression;
use flate2::write::DeflateEncoder;
use rspolib::prelude::TranslatedEntry;

pub fn build() {
    println!("cargo:rerun-if-changed=po");
    let debug = std::env::var_os("CARGO_CFG_DEBUG_ASSERTIONS").is_some();
    let mut dirs: Vec<_> = std::fs::read_dir("po")
        .expect("read po/")
        .map(|entry| entry.expect("read language directory").path())
        .filter(|dir| debug || !dir.ends_with("qps-ploc"))
        .filter(|dir| dir.join("LC_MESSAGES/featherplay.po").is_file())
        .collect();
    dirs.sort();

    let dir = PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR"));
    let mut out = String::from("use featherplay_core::i18n::{Catalog, Entry, Language};\n");
    out.push_str("pub static CATALOG: Catalog = Catalog { languages: &[\n");

    let mut files = Vec::with_capacity(dirs.len());
    for lang_dir in &dirs {
        let code = lang_dir
            .file_name()
            .and_then(|s| s.to_str())
            .expect("language tag");
        let path = lang_dir.join("LC_MESSAGES/featherplay.po");
        let file = rspolib::pofile(path.as_path())
            .unwrap_or_else(|e| panic!("parse {}: {e}", path.display()));
        let name = file
            .metadata
            .get("X-Language-Name")
            .map_or(code, String::as_str);
        let plural = file
            .metadata
            .get("Plural-Forms")
            .and_then(|header| {
                header.split(';').find_map(|part| {
                    let (key, value) = part.split_once('=')?;
                    (key.trim() == "plural").then(|| value.trim())
                })
            })
            .unwrap_or("n != 1");
        writeln!(
            out,
            "Language {{ code: {code:?}, name: {name:?}, plural: {plural:?} }},"
        )
        .expect("write language");

        // Entries sorted by (context, id) for Catalog::forms binary search.
        let mut entries: BTreeMap<(String, String), Vec<String>> = BTreeMap::new();
        for entry in file
            .entries
            .into_iter()
            .filter(|e| e.translated() && !e.msgid.is_empty())
        {
            let key = (entry.msgctxt.unwrap_or_default(), entry.msgid);
            let forms = match entry.msgid_plural {
                Some(_) => entry.msgstr_plural,
                None => vec![entry.msgstr.expect("translated singular")],
            };
            entries.insert(key, forms);
        }

        let packed = pack(&entries);
        let mut deflate = DeflateEncoder::new(Vec::new(), Compression::best());
        deflate.write_all(&packed).expect("deflate catalog");
        let deflated = deflate.finish().expect("finish deflate catalog");
        let file_name = format!("i18n-{code}.deflate");
        std::fs::write(dir.join(&file_name), deflated).expect("write deflated catalog");
        files.push(file_name);
    }

    out.push_str("], entries };\n");
    if files.is_empty() {
        out.push_str("fn entries(_: usize) -> &'static [Entry] { &[] }\n");
    } else {
        writeln!(out, "const LANGUAGES: usize = {};", files.len()).expect("write count");
        out.push_str("static TABLES: [&[u8]; LANGUAGES] = [\n");
        for file_name in &files {
            writeln!(
                out,
                "include_bytes!(concat!(env!(\"OUT_DIR\"), \"/{file_name}\")),"
            )
            .expect("write include_bytes");
        }
        out.push_str("];\n");
        out.push_str(
            "static CACHE: [std::sync::OnceLock<&'static [Entry]>; LANGUAGES] = \
             [const { std::sync::OnceLock::new() }; LANGUAGES];\n",
        );
        out.push_str(
            "fn entries(index: usize) -> &'static [Entry] {\n\
             CACHE[index].get_or_init(|| super::inflate(TABLES[index]))\n\
             }\n",
        );
    }
    std::fs::write(dir.join("catalog.rs"), out).expect("write catalog.rs");
}

/// Format: [u32 text_len][utf-8 text][u32 entry_count][u32 total_forms]
/// followed per entry by [u16 ctx_len][u16 id_len][u8 form_count][u16 form_len * form_count].
fn pack(entries: &BTreeMap<(String, String), Vec<String>>) -> Vec<u8> {
    let mut text = Vec::new();
    let mut index = Vec::new();
    let mut total_forms: u32 = 0;
    for ((context, id), forms) in entries {
        let ctx_len = u16::try_from(context.len()).expect("context length fits u16");
        let id_len = u16::try_from(id.len()).expect("id length fits u16");
        let form_count = u8::try_from(forms.len()).expect("form count fits u8");
        text.extend_from_slice(context.as_bytes());
        text.extend_from_slice(id.as_bytes());
        index.extend_from_slice(&ctx_len.to_le_bytes());
        index.extend_from_slice(&id_len.to_le_bytes());
        index.push(form_count);
        for form in forms {
            let form_len = u16::try_from(form.len()).expect("form length fits u16");
            text.extend_from_slice(form.as_bytes());
            index.extend_from_slice(&form_len.to_le_bytes());
        }
        total_forms = total_forms
            .checked_add(u32::from(form_count))
            .expect("form total fits u32");
    }
    let text_len = u32::try_from(text.len()).expect("text length fits u32");
    let count = u32::try_from(entries.len()).expect("entry count fits u32");
    let mut out = Vec::with_capacity(12 + text.len() + index.len());
    out.extend_from_slice(&text_len.to_le_bytes());
    out.extend_from_slice(&text);
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&total_forms.to_le_bytes());
    out.extend_from_slice(&index);
    out
}
