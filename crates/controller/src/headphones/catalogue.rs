//! `FPHQ` v1 binary reader, persistent curve identity, and lazy shared loading.
//!
//! All parsing is bounds-checked and capped before allocation so damaged or hostile bytes
//! return `Err(CatalogueError)` and never panic or exhaust memory.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::io::Read;
use std::sync::{Arc, Mutex, Weak};

use featherplay_audio::{
    FilterKind, HeadphoneCorrection, HeadphoneError, HeadphoneFilter, HeadphoneMode,
    MAX_HEADPHONE_FILTERS,
};
use featherplay_core::sync::LockExt;
use flate2::read::DeflateDecoder;
use sha2::{Digest, Sha256};

use super::search::{self, fold, fold_into};

/// Embedded raw-DEFLATE `FPHQ` v1 catalogue (CC BY-SA 4.0, adapted from OPRA; see
/// `crates/controller/data/headphones/NOTICE.md`).
const PACKED: &[u8] = include_bytes!("../../data/headphones/headphones_v1.fphq.deflate");

const MAGIC: &[u8; 4] = b"FPHQ";
const VERSION: u8 = 1;
const HEADER_LEN: usize = 20;
/// Cap on inflated size (real dataset is ~935 KiB) to stop zip-bombs in hostile bytes.
const MAX_UNCOMPRESSED: usize = 8 * 1024 * 1024;
const MAX_MODELS: usize = 65_536;
const MAX_CURVES: usize = 262_144;
const MAX_BANDS: usize = 2_621_440;
const MAX_STRING_BYTES: usize = 4096;

/// Shared weak slot so concurrent opens reuse one inflated catalogue and dropping the last
/// `Arc<HeadphoneCatalogue>` frees all memory immediately.
static LIVE: Mutex<Weak<HeadphoneCatalogue>> = Mutex::new(Weak::new());

/// Opaque index of a headphone model within an open [`HeadphoneCatalogue`]. Never persisted
/// to disk (indices shift across catalogue updates); persist `(vendor, model, curve_id)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ModelId(pub u32);

/// Physical form factor recorded by OPRA.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeadphoneSubtype {
    OverTheEar = 0,
    OnEar = 1,
    InEar = 2,
    Earbuds = 3,
}

impl HeadphoneSubtype {
    fn from_bits(bits: u8) -> Self {
        match bits & 0x03 {
            0 => Self::OverTheEar,
            1 => Self::OnEar,
            2 => Self::InEar,
            _ => Self::Earbuds,
        }
    }
}

/// Summary of a headphone model returned by search or lookup.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelHit {
    pub id: ModelId,
    pub vendor: String,
    pub model: String,
    pub display_name: String,
    pub subtype: HeadphoneSubtype,
    pub curve_count: usize,
    pub default_curve_id: String,
}

/// Display metadata for one EQ curve of a model (default curve is at index 0 with
/// `recommended: true`).
#[derive(Clone, Debug, PartialEq)]
pub struct CurveInfo {
    pub curve_id: String,
    pub author: String,
    pub details: String,
    pub preamp_db: f32,
    pub band_count: u8,
    pub recommended: bool,
}

/// A resolved curve ready to build a [`HeadphoneCorrection`] for the audio engine.
#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedCurve {
    pub model_id: ModelId,
    pub vendor: String,
    pub model: String,
    pub curve_count: usize,
    pub info: CurveInfo,
    pub filters: Vec<HeadphoneFilter>,
}

impl ResolvedCurve {
    /// Builds a validated [`HeadphoneCorrection`] at `strength` (`0..=100` percent) and `mode`.
    pub fn to_correction(
        &self,
        strength: u8,
        mode: HeadphoneMode,
    ) -> Result<HeadphoneCorrection, HeadphoneError> {
        let strength = f32::from(strength.min(100)) / 100.0;
        HeadphoneCorrection::new(mode, self.info.preamp_db, strength, &self.filters)
    }
}

/// Why an `FPHQ` v1 payload could not be loaded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CatalogueError {
    Decompress,
    TooLarge,
    BadHeader,
    Truncated,
    InvalidData,
}

impl fmt::Display for CatalogueError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Decompress => f.write_str("failed to decompress headphone catalogue"),
            Self::TooLarge => f.write_str("headphone catalogue exceeds size limit"),
            Self::BadHeader => f.write_str("invalid headphone catalogue header"),
            Self::Truncated => f.write_str("unexpected end of headphone catalogue"),
            Self::InvalidData => f.write_str("invalid headphone catalogue data"),
        }
    }
}

impl std::error::Error for CatalogueError {}

pub(super) struct ModelRec {
    pub alias: bool,
    pub vendor_idx: u16,
    pub subtype: HeadphoneSubtype,
    pub name_start: u32,
    pub name_len: u16,
    pub curves_start: u32,
    pub curves_len: u16,
    pub folded_start: u32,
    pub folded_brand_len: u16,
    pub folded_len: u16,
}

#[derive(Clone, Copy)]
struct CurveRec {
    author_idx: u8,
    details_idx: u16,
    preamp_d10: i16,
    bands_start: u32,
    bands_len: u8,
}

#[derive(Clone, Copy)]
struct BandRec {
    kind: FilterKind,
    freq_d10: u32,
    gain_d10: i16,
    q_d100: u16,
}

/// Inflated in-memory offline headphone catalogue. Held via `Arc` only while needed (e.g.
/// while the headphone picker is open) and dropped automatically when unused.
pub struct HeadphoneCatalogue {
    pub(super) vendors: Vec<String>,
    authors: Vec<String>,
    details: Vec<String>,
    pub(super) models: Vec<ModelRec>,
    model_count: usize,
    pub(super) name_buf: String,
    pub(super) folded_buf: String,
    curves: Vec<CurveRec>,
    bands: Vec<BandRec>,
}

impl HeadphoneCatalogue {
    /// Opens the embedded catalogue on a blocking worker thread (never on the UI thread).
    /// Shares one live instance while anyone holds an `Arc`; returns `None` if damaged.
    pub async fn open(rt: &tokio::runtime::Handle) -> Option<Arc<Self>> {
        if let Ok(slot) = LIVE.try_lock()
            && let Some(live) = slot.upgrade()
        {
            return Some(live);
        }
        rt.spawn_blocking(Self::open_blocking).await.ok().flatten()
    }

    /// Opens the embedded catalogue synchronously (for the controller thread or tests).
    /// Reuses any live instance; logs a warning and returns `None` if damaged.
    pub fn open_blocking() -> Option<Arc<Self>> {
        let mut slot = LIVE.lock_or_recover();
        if let Some(live) = slot.upgrade() {
            return Some(live);
        }
        match Self::from_deflated(PACKED).and_then(Self::merge_split_names) {
            Ok(cat) => {
                let arc = Arc::new(cat);
                *slot = Arc::downgrade(&arc);
                Some(arc)
            }
            Err(e) => {
                log!("headphones: embedded catalogue could not be loaded: {e}");
                None
            }
        }
    }

    /// Whether the shared embedded catalogue is currently resident in memory.
    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    pub fn is_loaded() -> bool {
        LIVE.lock_or_recover().strong_count() > 0
    }

    /// Raw DEFLATE has no checksum. Verify this release against pack.py's output_sha256.
    fn from_deflated(comp: &[u8]) -> Result<Self, CatalogueError> {
        let mut raw = Vec::new();
        let mut decoder = DeflateDecoder::new(comp).take(MAX_UNCOMPRESSED as u64 + 1);
        decoder
            .read_to_end(&mut raw)
            .map_err(|_| CatalogueError::Decompress)?;
        if raw.len() > MAX_UNCOMPRESSED {
            return Err(CatalogueError::TooLarge);
        }
        const PACKED_SHA256: [u8; 32] = [
            0x38, 0xb6, 0x7f, 0xd7, 0x20, 0x87, 0x4d, 0x45, 0x32, 0xf0, 0x47, 0x50, 0x00, 0x94,
            0xad, 0x9d, 0x9e, 0xd1, 0xed, 0x2b, 0xc6, 0xfd, 0x41, 0x9a, 0xc6, 0xc8, 0x25, 0xec,
            0xc5, 0x98, 0x10, 0x6c,
        ];
        let hash: [u8; 32] = Sha256::digest(comp).into();
        if hash != PACKED_SHA256 {
            return Err(CatalogueError::InvalidData);
        }
        Self::from_raw(&raw)
    }

    fn from_raw(raw: &[u8]) -> Result<Self, CatalogueError> {
        if raw.len() < HEADER_LEN || &raw[..4] != MAGIC {
            return Err(CatalogueError::BadHeader);
        }
        let version = raw[4];
        let flags = raw[5];
        if version != VERSION || flags != 0 {
            return Err(CatalogueError::BadHeader);
        }
        let n_vendors = u16::from_le_bytes([raw[6], raw[7]]) as usize;
        let n_models = u32::from_le_bytes([raw[8], raw[9], raw[10], raw[11]]) as usize;
        let n_curves = u32::from_le_bytes([raw[12], raw[13], raw[14], raw[15]]) as usize;
        let n_bands = u32::from_le_bytes([raw[16], raw[17], raw[18], raw[19]]) as usize;
        if n_models > MAX_MODELS || n_curves > MAX_CURVES || n_bands > MAX_BANDS {
            return Err(CatalogueError::InvalidData);
        }
        if n_models > 0 && (n_vendors == 0 || n_curves == 0) {
            return Err(CatalogueError::InvalidData);
        }
        let mut r = Reader::new(&raw[HEADER_LEN..]);

        let vendors = r.str_table(n_vendors)?;
        let authors = r.str_table(256)?;
        let details = r.str_table(usize::from(u16::MAX))?;
        if vendors.len() != n_vendors {
            return Err(CatalogueError::InvalidData);
        }
        if n_curves > 0 && (authors.is_empty() || details.is_empty()) {
            return Err(CatalogueError::InvalidData);
        }

        // Model vendor indices (delta-encoded).
        if n_models > r.remaining() {
            return Err(CatalogueError::Truncated);
        }
        let mut m_vidx = Vec::with_capacity(n_models);
        let mut cur_v: usize = 0;
        for _ in 0..n_models {
            let d = r.varint_usize()?;
            cur_v = cur_v.checked_add(d).ok_or(CatalogueError::InvalidData)?;
            if cur_v >= n_vendors {
                return Err(CatalogueError::InvalidData);
            }
            m_vidx.push(cur_v as u16);
        }

        let m_sub_nc = r.bytes(n_models)?;

        // Model names in a single flat buffer.
        let mut name_buf = String::new();
        let mut name_spans = Vec::with_capacity(n_models);
        for _ in 0..n_models {
            let s = r.str_slice()?;
            let start = u32::try_from(name_buf.len()).map_err(|_| CatalogueError::TooLarge)?;
            let len = u16::try_from(s.len()).map_err(|_| CatalogueError::InvalidData)?;
            name_buf.push_str(s);
            name_spans.push((start, len));
        }

        // Curves section.
        let c_meta = r.bytes(n_curves)?;
        if n_curves > r.remaining() {
            return Err(CatalogueError::Truncated);
        }
        let mut c_det = Vec::with_capacity(n_curves);
        for _ in 0..n_curves {
            let di = r.varint_usize()?;
            if di >= details.len() {
                return Err(CatalogueError::InvalidData);
            }
            c_det.push(di as u16);
        }
        let mut c_preamp = Vec::with_capacity(n_curves);
        for _ in 0..n_curves {
            let p = r.zigzag_i32()?;
            // Matches HeadphoneCorrection's accepted preamp range (-20.0..=2.0 dB).
            if !(-200..=20).contains(&p) {
                return Err(CatalogueError::InvalidData);
            }
            c_preamp.push(p as i16);
        }

        // Bands section.
        let n_type_bytes = n_bands.div_ceil(4);
        let b_types = r.bytes(n_type_bytes)?;

        // Validate curve band counts match n_bands.
        let mut total_bands: usize = 0;
        for &meta in c_meta {
            let ai = usize::from(meta >> 4);
            let nb = usize::from(meta & 0x0F);
            if ai >= authors.len() || nb > MAX_HEADPHONE_FILTERS {
                return Err(CatalogueError::InvalidData);
            }
            total_bands = total_bands
                .checked_add(nb)
                .ok_or(CatalogueError::InvalidData)?;
        }
        if total_bands != n_bands {
            return Err(CatalogueError::InvalidData);
        }

        let f_lo = r.bytes(n_bands)?;
        let f_hi = r.bytes(n_bands)?;

        // Fractional tenth-Hz overrides.
        let n_frac = r.varint_usize()?;
        if n_frac > n_bands || n_frac.saturating_mul(2) > r.remaining() {
            return Err(CatalogueError::InvalidData);
        }
        let mut frac_overrides = Vec::with_capacity(n_frac);
        let mut cur_bi: usize = 0;
        for i in 0..n_frac {
            let dbi = r.varint_usize()?;
            if i != 0 && dbi == 0 {
                return Err(CatalogueError::InvalidData);
            }
            cur_bi = cur_bi.checked_add(dbi).ok_or(CatalogueError::InvalidData)?;
            if cur_bi >= n_bands {
                return Err(CatalogueError::InvalidData);
            }
            let frac = r.u8()?;
            if !(1..=9).contains(&frac) {
                return Err(CatalogueError::InvalidData);
            }
            frac_overrides.push((cur_bi, frac));
        }

        let g_lo = r.bytes(n_bands)?;
        let g_hi = r.bytes(n_bands)?;
        let q_lo = r.bytes(n_bands)?;
        let q_hi = r.bytes(n_bands)?;

        if r.remaining() != 0 {
            return Err(CatalogueError::InvalidData);
        }

        // Assemble bands from byte-split u16 planes with fractional frequencies applied.
        let mut bands = Vec::with_capacity(n_bands);
        let mut frac_cursor = 0usize;
        for bi in 0..n_bands {
            let tc = (b_types[bi >> 2] >> ((bi & 3) * 2)) & 3;
            let kind = match tc {
                0 => FilterKind::Peak,
                1 => FilterKind::LowShelf,
                2 => FilterKind::HighShelf,
                _ => return Err(CatalogueError::InvalidData),
            };
            let f_int = u32::from(u16::from_le_bytes([f_lo[bi], f_hi[bi]]));
            let mut frac = 0u32;
            if frac_cursor < frac_overrides.len() && frac_overrides[frac_cursor].0 == bi {
                frac = u32::from(frac_overrides[frac_cursor].1);
                frac_cursor += 1;
            }
            let freq_d10 = f_int * 10 + frac;
            if !(85..=200_000).contains(&freq_d10) {
                return Err(CatalogueError::InvalidData);
            }
            let gz = u32::from(u16::from_le_bytes([g_lo[bi], g_hi[bi]]));
            let gain = ((gz >> 1) as i32) ^ -((gz & 1) as i32);
            if !(-200..=200).contains(&gain) {
                return Err(CatalogueError::InvalidData);
            }
            let q_d100 = u16::from_le_bytes([q_lo[bi], q_hi[bi]]);
            if !(15..=1200).contains(&q_d100) {
                return Err(CatalogueError::InvalidData);
            }
            bands.push(BandRec {
                kind,
                freq_d10,
                gain_d10: gain as i16,
                q_d100,
            });
        }

        // Assemble curves.
        let mut curves = Vec::with_capacity(n_curves);
        let mut bi = 0u32;
        for ci in 0..n_curves {
            let nb = c_meta[ci] & 0x0F;
            curves.push(CurveRec {
                author_idx: c_meta[ci] >> 4,
                details_idx: c_det[ci],
                preamp_d10: c_preamp[ci],
                bands_start: bi,
                bands_len: nb,
            });
            bi += u32::from(nb);
        }

        // Assemble models + folded search arena.
        let mut models = Vec::with_capacity(n_models);
        let mut folded_buf = String::with_capacity(name_buf.len() + n_models * 10);
        let folded_vendors: Vec<String> = vendors.iter().map(|v| fold(v)).collect();
        let mut ci = 0usize;
        for mi in 0..n_models {
            let nc = usize::from(m_sub_nc[mi] & 0x3F);
            if nc == 0 || ci + nc > n_curves {
                return Err(CatalogueError::InvalidData);
            }
            let vendor_idx = m_vidx[mi];
            let (name_start, name_len) = name_spans[mi];
            let model_name =
                &name_buf[name_start as usize..name_start as usize + name_len as usize];
            let folded_start =
                u32::try_from(folded_buf.len()).map_err(|_| CatalogueError::TooLarge)?;
            let fv = &folded_vendors[usize::from(vendor_idx)];
            folded_buf.push_str(fv);
            let folded_brand_len =
                u16::try_from(fv.len()).map_err(|_| CatalogueError::InvalidData)?;
            fold_into(model_name, &mut folded_buf);
            let folded_len = u16::try_from(folded_buf.len() - folded_start as usize)
                .map_err(|_| CatalogueError::InvalidData)?;
            models.push(ModelRec {
                alias: false,
                vendor_idx,
                subtype: HeadphoneSubtype::from_bits(m_sub_nc[mi] >> 6),
                name_start,
                name_len,
                curves_start: ci as u32,
                curves_len: nc as u16,
                folded_start,
                folded_brand_len,
                folded_len,
            });
            ci += nc;
        }
        if ci != n_curves {
            return Err(CatalogueError::InvalidData);
        }

        Ok(Self {
            vendors,
            authors,
            details,
            models,
            model_count: n_models,
            name_buf,
            folded_buf,
            curves,
            bands,
        })
    }

    // OPRA sometimes splits the same printed name at different spaces. Keep
    // both spellings for saved profiles: curve IDs include the vendor and
    // model separately. Only the search result and the curve list are shared.
    fn merge_split_names(mut self) -> Result<Self, CatalogueError> {
        let mut first = HashMap::with_capacity(self.models.len());
        let mut groups = HashMap::<usize, Vec<usize>>::new();
        let mut extra = 0;
        for (i, rec) in self.models.iter().enumerate() {
            let label = format!("{} {}", self.vendor_name(rec), self.model_name(rec));
            let primary = *first.entry(label).or_insert(i);
            if primary != i {
                let others = groups.entry(primary).or_default();
                if others.is_empty() {
                    extra += usize::from(self.models[primary].curves_len);
                }
                others.push(i);
                extra += usize::from(rec.curves_len);
            }
        }
        self.model_count = first.len();
        drop(first);
        // The extra spans are small. Don't double the entire curve arena.
        self.curves.reserve_exact(extra);
        for (primary, others) in groups {
            let mut seen = HashSet::new();
            let mut merged = Vec::new();
            for i in std::iter::once(&primary).chain(&others) {
                let rec = &self.models[*i];
                let start = rec.curves_start as usize;
                for curve in &self.curves[start..start + usize::from(rec.curves_len)] {
                    // Same credit and preamp can still mean different filters.
                    if seen.insert(self.curve_id("", "", curve)) {
                        merged.push(*curve);
                    }
                }
            }
            let len = u16::try_from(merged.len()).map_err(|_| CatalogueError::TooLarge)?;
            for i in std::iter::once(primary).chain(others) {
                let rec = &mut self.models[i];
                rec.alias = i != primary;
                rec.curves_start = self.curves.len() as u32;
                rec.curves_len = len;
            }
            self.curves.extend(merged);
        }
        Ok(self)
    }

    /// Number of headphone models in this catalogue.
    pub fn model_count(&self) -> usize {
        self.model_count
    }

    /// Total number of EQ curves across all models in this catalogue.
    pub fn curve_count(&self) -> usize {
        self.models
            .iter()
            .filter(|m| !m.alias)
            .map(|m| usize::from(m.curves_len))
            .sum()
    }

    /// Searches models, returning at most [`super::MAX_RESULTS`] (5) hits.
    /// An empty query returns the five featured models.
    pub fn search(&self, query: &str) -> Vec<ModelHit> {
        search::search(self, query)
    }

    /// Returns the summary of `id`, if valid.
    pub fn model(&self, id: ModelId) -> Option<ModelHit> {
        let idx = id.0 as usize;
        (idx < self.models.len()).then(|| self.model_hit(idx))
    }

    /// Returns all EQ curves for `id` in priority order (index 0 is recommended).
    pub fn curves(&self, id: ModelId) -> Vec<CurveInfo> {
        let Some(rec) = self.models.get(id.0 as usize) else {
            return Vec::new();
        };
        let vendor = self.vendor_name(rec);
        let model = self.model_name(rec);
        let start = rec.curves_start as usize;
        let len = usize::from(rec.curves_len);
        (0..len)
            .map(|offset| self.curve_info(vendor, model, &self.curves[start + offset], offset == 0))
            .collect()
    }

    /// Returns all EQ curves for the model matching `(vendor, model)`.
    pub fn curves_for_name(&self, vendor: &str, model: &str) -> Vec<CurveInfo> {
        self.find_model_index(vendor, model)
            .map(|idx| self.curves(ModelId(idx as u32)))
            .unwrap_or_default()
    }

    /// Resolves a model's default curve (index 0) by `(vendor, model)`.
    pub fn resolve_default(&self, vendor: &str, model: &str) -> Option<ResolvedCurve> {
        let idx = self.find_model_index(vendor, model)?;
        Some(self.resolved_curve(idx, 0))
    }

    /// Resolves a saved curve by `(vendor, model, curve_id)`. Returns `None` if either the
    /// model or that exact curve is no longer in this catalogue.
    pub fn resolve_curve(
        &self,
        vendor: &str,
        model: &str,
        curve_id: &str,
    ) -> Option<ResolvedCurve> {
        let idx = self.find_model_index(vendor, model)?;
        let rec = &self.models[idx];
        let v = self.vendor_name(rec);
        let m = self.model_name(rec);
        let start = rec.curves_start as usize;
        let len = usize::from(rec.curves_len);
        for offset in 0..len {
            let c = &self.curves[start + offset];
            if self.curve_id(v, m, c) == curve_id {
                return Some(self.resolved_curve(idx, offset));
            }
        }
        None
    }

    /// Resolves a curve by `model_id` and `curve_id` (`None` picks the default curve).
    pub fn resolve_model_curve(
        &self,
        model_id: ModelId,
        curve_id: Option<&str>,
    ) -> Option<ResolvedCurve> {
        let idx = model_id.0 as usize;
        let rec = self.models.get(idx)?;
        let Some(wanted) = curve_id else {
            return Some(self.resolved_curve(idx, 0));
        };
        let v = self.vendor_name(rec);
        let m = self.model_name(rec);
        let start = rec.curves_start as usize;
        let len = usize::from(rec.curves_len);
        for offset in 0..len {
            if self.curve_id(v, m, &self.curves[start + offset]) == wanted {
                return Some(self.resolved_curve(idx, offset));
            }
        }
        None
    }

    /// Returns a copy of this catalogue without the specified curve (for tests).
    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    pub fn without_curve(&self, vendor: &str, model: &str, curve_id: &str) -> Self {
        let target_idx = self.find_model_index(vendor, model);
        let mut models = Vec::with_capacity(self.models.len());
        let mut curves = Vec::with_capacity(self.curves.len());
        let mut bands = Vec::with_capacity(self.bands.len());

        for (mi, rec) in self.models.iter().enumerate() {
            let v = self.vendor_name(rec);
            let m = self.model_name(rec);
            let c_start = curves.len() as u32;
            let start = rec.curves_start as usize;
            let len = usize::from(rec.curves_len);
            for offset in 0..len {
                let c = &self.curves[start + offset];
                if target_idx == Some(mi) && self.curve_id(v, m, c) == curve_id {
                    continue;
                }
                let b_start = bands.len() as u32;
                let bs = c.bands_start as usize;
                let bl = usize::from(c.bands_len);
                bands.extend_from_slice(&self.bands[bs..bs + bl]);
                curves.push(CurveRec {
                    author_idx: c.author_idx,
                    details_idx: c.details_idx,
                    preamp_d10: c.preamp_d10,
                    bands_start: b_start,
                    bands_len: c.bands_len,
                });
            }
            let kept = curves.len() - c_start as usize;
            if kept > 0 {
                models.push(ModelRec {
                    alias: rec.alias,
                    vendor_idx: rec.vendor_idx,
                    subtype: rec.subtype,
                    name_start: rec.name_start,
                    name_len: rec.name_len,
                    curves_start: c_start,
                    curves_len: kept as u16,
                    folded_start: rec.folded_start,
                    folded_brand_len: rec.folded_brand_len,
                    folded_len: rec.folded_len,
                });
            }
        }

        Self {
            vendors: self.vendors.clone(),
            authors: self.authors.clone(),
            details: self.details.clone(),
            model_count: models.iter().filter(|rec| !rec.alias).count(),
            models,
            name_buf: self.name_buf.clone(),
            folded_buf: self.folded_buf.clone(),
            curves,
            bands,
        }
    }

    pub(super) fn vendor_name(&self, rec: &ModelRec) -> &str {
        &self.vendors[usize::from(rec.vendor_idx)]
    }

    pub(super) fn model_name(&self, rec: &ModelRec) -> &str {
        let start = rec.name_start as usize;
        &self.name_buf[start..start + usize::from(rec.name_len)]
    }

    pub(super) fn folded_full(&self, rec: &ModelRec) -> &str {
        let start = rec.folded_start as usize;
        &self.folded_buf[start..start + usize::from(rec.folded_len)]
    }

    pub(super) fn folded_model(&self, rec: &ModelRec) -> &str {
        let start = rec.folded_start as usize + usize::from(rec.folded_brand_len);
        let end = rec.folded_start as usize + usize::from(rec.folded_len);
        &self.folded_buf[start..end]
    }

    pub(super) fn model_hit(&self, idx: usize) -> ModelHit {
        let rec = &self.models[idx];
        let vendor = self.vendor_name(rec);
        let model = self.model_name(rec);
        let default_curve = &self.curves[rec.curves_start as usize];
        ModelHit {
            id: ModelId(idx as u32),
            vendor: vendor.to_owned(),
            model: model.to_owned(),
            display_name: format!("{vendor} {model}"),
            subtype: rec.subtype,
            curve_count: usize::from(rec.curves_len),
            default_curve_id: self.curve_id(vendor, model, default_curve),
        }
    }

    fn find_model_index(&self, vendor: &str, model: &str) -> Option<usize> {
        if let Some(idx) = self
            .models
            .iter()
            .position(|rec| self.vendor_name(rec) == vendor && self.model_name(rec) == model)
        {
            return Some(idx);
        }
        let fv = fold(vendor);
        let fm = fold(model);
        self.models.iter().position(|rec| {
            let full = self.folded_full(rec);
            let bl = usize::from(rec.folded_brand_len);
            full[..bl] == fv && full[bl..] == fm
        })
    }

    fn resolved_curve(&self, model_idx: usize, curve_offset: usize) -> ResolvedCurve {
        let rec = &self.models[model_idx];
        let vendor = self.vendor_name(rec);
        let model = self.model_name(rec);
        let c = &self.curves[rec.curves_start as usize + curve_offset];
        let info = self.curve_info(vendor, model, c, curve_offset == 0);
        let bs = c.bands_start as usize;
        let bl = usize::from(c.bands_len);
        let filters = self.bands[bs..bs + bl]
            .iter()
            .map(|b| {
                HeadphoneFilter::new(
                    b.kind,
                    b.freq_d10 as f32 / 10.0,
                    f32::from(b.gain_d10) / 10.0,
                    f32::from(b.q_d100) / 100.0,
                )
            })
            .collect();
        ResolvedCurve {
            model_id: ModelId(model_idx as u32),
            vendor: vendor.to_owned(),
            model: model.to_owned(),
            curve_count: usize::from(rec.curves_len),
            info,
            filters,
        }
    }

    fn curve_info(&self, vendor: &str, model: &str, c: &CurveRec, recommended: bool) -> CurveInfo {
        CurveInfo {
            curve_id: self.curve_id(vendor, model, c),
            author: self.authors[usize::from(c.author_idx)].clone(),
            details: self.details[usize::from(c.details_idx)].clone(),
            preamp_db: f32::from(c.preamp_d10) / 10.0,
            band_count: c.bands_len,
            recommended,
        }
    }

    /// Deterministic 16-hex-char SHA-256 fingerprint of `(vendor, model, author, details,
    /// preamp, bands)`. Independent of catalogue indices so saved choices survive newer lists.
    fn curve_id(&self, vendor: &str, model: &str, c: &CurveRec) -> String {
        let mut h = Sha256::new();
        let feed_str = |h: &mut Sha256, s: &str| {
            h.update((s.len() as u32).to_le_bytes());
            h.update(s.as_bytes());
        };
        h.update(b"FPHQ-curve-v1");
        feed_str(&mut h, vendor);
        feed_str(&mut h, model);
        feed_str(&mut h, &self.authors[usize::from(c.author_idx)]);
        feed_str(&mut h, &self.details[usize::from(c.details_idx)]);
        h.update(c.preamp_d10.to_le_bytes());
        h.update([c.bands_len]);
        let bs = c.bands_start as usize;
        let bl = usize::from(c.bands_len);
        for b in &self.bands[bs..bs + bl] {
            h.update([b.kind as u8]);
            h.update(b.freq_d10.to_le_bytes());
            h.update(b.gain_d10.to_le_bytes());
            h.update(b.q_d100.to_le_bytes());
        }
        let digest = h.finalize();
        let mut hex = String::with_capacity(16);
        const HEX: &[u8; 16] = b"0123456789abcdef";
        for &byte in &digest[..8] {
            hex.push(HEX[(byte >> 4) as usize] as char);
            hex.push(HEX[(byte & 0x0F) as usize] as char);
        }
        hex
    }
}

struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0 }
    }

    fn remaining(&self) -> usize {
        self.buf.len().saturating_sub(self.pos)
    }

    fn u8(&mut self) -> Result<u8, CatalogueError> {
        let b = *self.buf.get(self.pos).ok_or(CatalogueError::Truncated)?;
        self.pos += 1;
        Ok(b)
    }

    fn bytes(&mut self, n: usize) -> Result<&'a [u8], CatalogueError> {
        let end = self
            .pos
            .checked_add(n)
            .filter(|&e| e <= self.buf.len())
            .ok_or(CatalogueError::Truncated)?;
        let slice = &self.buf[self.pos..end];
        self.pos = end;
        Ok(slice)
    }

    fn varint_u32(&mut self) -> Result<u32, CatalogueError> {
        let mut val: u32 = 0;
        let mut shift: u32 = 0;
        loop {
            let b = self.u8()?;
            let low = u32::from(b & 0x7F);
            if shift >= 32 || (shift == 28 && low > 0x0F) {
                return Err(CatalogueError::InvalidData);
            }
            val |= low << shift;
            if b & 0x80 == 0 {
                return Ok(val);
            }
            shift += 7;
        }
    }

    fn varint_usize(&mut self) -> Result<usize, CatalogueError> {
        Ok(self.varint_u32()? as usize)
    }

    fn zigzag_i32(&mut self) -> Result<i32, CatalogueError> {
        let u = self.varint_u32()?;
        Ok(((u >> 1) as i32) ^ -((u & 1) as i32))
    }

    fn str_slice(&mut self) -> Result<&'a str, CatalogueError> {
        let len = self.varint_usize()?;
        if len > MAX_STRING_BYTES {
            return Err(CatalogueError::InvalidData);
        }
        let bytes = self.bytes(len)?;
        std::str::from_utf8(bytes).map_err(|_| CatalogueError::InvalidData)
    }

    fn str_table(&mut self, max_count: usize) -> Result<Vec<String>, CatalogueError> {
        let count = self.varint_usize()?;
        if count > max_count || count > self.remaining() {
            return Err(CatalogueError::InvalidData);
        }
        let mut out = Vec::with_capacity(count);
        for _ in 0..count {
            out.push(self.str_slice()?.to_owned());
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn embedded_catalogue_loads_and_every_curve_passes_headphone_correction() {
        let cat = HeadphoneCatalogue::from_deflated(PACKED).expect("embedded FPHQ v1 must load");
        assert_eq!(cat.model_count(), 6_111);
        assert_eq!(cat.curve_count(), 12_314);

        // pack.py computes source_sha256 from OPRA before encoding any planes.
        let mut digest = Sha256::new();
        digest.update(b"FPHQ-all-v1");
        digest.update((cat.model_count() as u32).to_le_bytes());
        digest.update((cat.curve_count() as u32).to_le_bytes());
        let feed = |h: &mut Sha256, text: &str| {
            h.update((text.len() as u32).to_le_bytes());
            h.update(text.as_bytes());
        };
        let mut ids = HashSet::with_capacity(cat.curve_count());
        for (mi, rec) in cat.models.iter().enumerate() {
            feed(&mut digest, cat.vendor_name(rec));
            feed(&mut digest, cat.model_name(rec));
            digest.update([rec.subtype as u8]);
            digest.update(rec.curves_len.to_le_bytes());
            for offset in 0..usize::from(rec.curves_len) {
                let resolved = cat.resolved_curve(mi, offset);
                feed(&mut digest, &resolved.info.author);
                feed(&mut digest, &resolved.info.details);
                digest.update(((resolved.info.preamp_db * 10.0).round() as i16).to_le_bytes());
                digest.update([resolved.filters.len() as u8]);
                for band in &resolved.filters {
                    digest.update([band.kind as u8]);
                    digest.update(((band.freq_hz * 10.0).round() as u32).to_le_bytes());
                    digest.update(((band.gain_db * 10.0).round() as i16).to_le_bytes());
                    digest.update(((band.q * 100.0).round() as u16).to_le_bytes());
                }
                assert!(
                    ids.insert(resolved.info.curve_id.clone()),
                    "duplicate curve_id for {} {}",
                    resolved.vendor,
                    resolved.model
                );
                let corr = resolved
                    .to_correction(100, HeadphoneMode::On)
                    .unwrap_or_else(|e| {
                        panic!(
                            "HeadphoneCorrection rejected {} {} ({} / {}): {e}",
                            resolved.vendor,
                            resolved.model,
                            resolved.info.author,
                            resolved.info.details
                        )
                    });
                assert_ne!(corr, HeadphoneCorrection::off());
            }
        }
        assert_eq!(ids.len(), 12_314);
        assert_eq!(cat.bands.len(), 119_992);
        let mut hex = String::with_capacity(64);
        for byte in digest.finalize() {
            use std::fmt::Write;
            write!(hex, "{byte:02x}").unwrap();
        }
        assert_eq!(
            hex,
            "e0b5da569a89ff8fe457c643c29a2dacbad7cd1a3c19fff28ce53195adf68a02"
        );
    }

    #[test]
    fn split_brand_names_have_one_result_and_keep_every_measurement() {
        let raw = HeadphoneCatalogue::from_deflated(PACKED).unwrap();
        let cat = HeadphoneCatalogue::open_blocking().unwrap();
        let mut names = HashMap::<_, Vec<_>>::new();
        for i in 0..raw.models.len() {
            names
                .entry(raw.model_hit(i).display_name)
                .or_default()
                .push(i);
        }
        assert_eq!(names.len(), 6_063);
        assert_eq!(cat.model_count(), names.len());
        assert_eq!(cat.curve_count(), 12_263);
        for (name, records) in names.into_iter().filter(|(_, group)| group.len() > 1) {
            let hits = cat.search(&name);
            let mut matches = hits.iter().filter(|hit| hit.display_name == name);
            let hit = matches.next().unwrap();
            assert!(matches.next().is_none(), "{name}");
            let choices = cat.curves(hit.id);
            assert_eq!(choices.len(), hit.curve_count);
            assert_eq!(choices.iter().filter(|c| c.recommended).count(), 1);
            for idx in records {
                let rec = &raw.models[idx];
                let vendor = raw.vendor_name(rec);
                let model = raw.model_name(rec);
                let available = cat.curves_for_name(vendor, model);
                assert_eq!(available.len(), choices.len());
                for offset in 0..usize::from(rec.curves_len) {
                    let old = raw.resolved_curve(idx, offset);
                    let saved = cat
                        .resolve_curve(vendor, model, &old.info.curve_id)
                        .unwrap();
                    assert_eq!(saved.filters, old.filters);
                    assert!(available.iter().any(|c| c.curve_id == old.info.curve_id));
                    assert!(
                        choices.iter().any(|choice| {
                            let new = cat
                                .resolve_curve(&hit.vendor, &hit.model, &choice.curve_id)
                                .unwrap();
                            new.filters == old.filters && new.info.preamp_db == old.info.preamp_db
                        }),
                        "{name}"
                    );
                }
            }
        }
    }

    #[test]
    fn lazy_shared_catalogue_is_reused_while_open_and_dropped_when_unused() {
        let a = HeadphoneCatalogue::open_blocking().expect("open");
        let b = HeadphoneCatalogue::open_blocking().expect("reuse");
        assert!(Arc::ptr_eq(&a, &b));
        assert!(HeadphoneCatalogue::is_loaded());
        drop(a);
        assert!(HeadphoneCatalogue::is_loaded());
        drop(b);
        assert!(!HeadphoneCatalogue::is_loaded());
    }

    #[test]
    fn same_label_linked_dedup_kept_only_linked_oratory_harman_curves() {
        let cat = HeadphoneCatalogue::from_deflated(PACKED).unwrap();
        for (vendor, model) in [
            ("Sennheiser", "HD 540 Reference II"),
            ("Sennheiser", "HD 560S"),
            ("Sennheiser", "HD 599"),
            ("Sennheiser", "HD 660S2"),
            ("Sennheiser", "HD 820"),
            ("Sennheiser", "HE 90 Orpheus"),
        ] {
            let curves = cat.curves_for_name(vendor, model);
            let harman = curves
                .iter()
                .filter(|c| c.author == "oratory1990" && c.details == "Harman Target")
                .count();
            assert_eq!(
                harman, 1,
                "{vendor} {model} expected 1 linked oratory1990 Harman Target, got {harman}"
            );
        }
    }

    #[test]
    fn damaged_and_truncated_packed_copies_fail_cleanly() {
        assert!(HeadphoneCatalogue::from_deflated(&[]).is_err());
        assert!(HeadphoneCatalogue::from_deflated(&PACKED[..PACKED.len() / 2]).is_err());
        let mut flipped = PACKED.to_vec();
        flipped[100] ^= 0xFF;
        assert!(HeadphoneCatalogue::from_deflated(&flipped).is_err());
        let mut trailing = PACKED.to_vec();
        trailing.push(0);
        assert!(HeadphoneCatalogue::from_deflated(&trailing).is_err());
    }

    // One model, one curve, two bands. The band planes start at byte 36.
    const TWO_BANDS: &[u8] = b"FPHQ\x01\0\x01\0\x01\0\0\0\x01\0\0\0\x02\0\0\0\
        \x01\x01V\x01\x01A\x01\x01D\0\x01\x01M\x02\0\0\
        \x04\x08\x1f\0\x4e\x02\0\x05\x01\x09\x90\x8f\x01\x01\x0f\xb0\0\x04";

    #[test]
    fn rejects_damaged_band_planes() {
        let parse = HeadphoneCatalogue::from_raw;
        assert!(parse(TWO_BANDS).is_ok());
        assert_eq!(
            parse(&TWO_BANDS[..TWO_BANDS.len() - 1]).err(),
            Some(CatalogueError::Truncated)
        );
        let mut trailing = TWO_BANDS.to_vec();
        trailing.push(0);
        assert!(parse(&trailing).is_err());
        for (byte, value) in [
            (4, 2),
            (5, 1), // version, flags
            (36, 3),
            (37, 7),
            (38, 0x20), // type, 7.5 Hz, 20,000.9 Hz
            (43, 0),
            (44, 0),
            (45, 10), // empty, repeated and invalid fractional overrides
            (46, 0x92),
            (47, 0x91), // +20.1 dB, -20.1 dB
            (50, 14),
            (51, 0xb1), // Q 0.14 and 12.01
        ] {
            let mut raw = TWO_BANDS.to_vec();
            raw[byte] = value;
            assert!(parse(&raw).is_err(), "accepted byte {byte} = {value}");
        }
    }

    #[test]
    fn inflated_size_is_bounded() {
        use std::io::Write;
        let mut enc = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::fast());
        enc.write_all(&vec![0; MAX_UNCOMPRESSED + 1]).unwrap();
        assert_eq!(
            HeadphoneCatalogue::from_deflated(&enc.finish().unwrap()).err(),
            Some(CatalogueError::TooLarge)
        );
    }

    proptest! {
        #[test]
        fn reader_never_panics_on_hostile_bytes(
            bytes in proptest::collection::vec(any::<u8>(), 0..2048)
        ) {
            prop_assert!(HeadphoneCatalogue::from_deflated(&bytes).is_err());
        }

        #[test]
        fn reader_checks_mutated_records_and_hostile_headers(
            bytes in proptest::collection::vec(any::<u8>(), 0..512),
            byte in 0..TWO_BANDS.len(),
            value in any::<u8>(),
        ) {
            let mut raw = TWO_BANDS.to_vec();
            raw[byte] = value;
            let mut header = b"FPHQ\x01\x00".to_vec();
            header.extend_from_slice(&bytes);
            for raw in [raw, header] {
                if let Ok(cat) = HeadphoneCatalogue::from_raw(&raw) {
                    for mi in 0..cat.model_count() {
                        let curve = cat.resolved_curve(mi, 0);
                        prop_assert!(curve.to_correction(100, HeadphoneMode::On).is_ok());
                    }
                }
            }
        }
    }
}
