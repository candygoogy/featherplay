use super::{AdaptiveFormat, NativeError, failed, form_value, query_param};

pub(super) fn pick(
    formats: &mut [AdaptiveFormat],
    wanted: &[u32],
    master: Option<&str>,
) -> Result<(u32, AdaptiveFormat), NativeError> {
    let mut missing = true;
    for &itag in wanted {
        let Some(f) = formats
            .iter_mut()
            .filter(|f| f.itag == Some(u64::from(itag)))
            .min_by_key(|f| f.track_rank())
        else {
            continue;
        };
        missing = false;
        if f.has_drm_families {
            continue;
        }
        if f.target_duration_sec.is_some() {
            return Err(NativeError::Skip("segmented broadcast".into()));
        }
        if master.is_none()
            || f.url.as_deref().is_some_and(|url| {
                url.starts_with("https://") && query_param(url, "n").is_none_or(|n| n.is_empty())
            })
        {
            return Ok((itag, std::mem::take(f)));
        }
    }
    if let Some(url) = master
        && !formats
            .iter()
            .any(|f| f.has_drm_families || f.target_duration_sec.is_some())
    {
        return Ok((
            234,
            AdaptiveFormat {
                url: Some(url.to_owned()),
                ..Default::default()
            },
        ));
    }
    if missing {
        let names: Vec<_> = wanted.iter().map(u32::to_string).collect();
        return Err(NativeError::Skip(format!(
            "no format {}",
            names.join(" or ")
        )));
    }
    Err(NativeError::Skip("the stream is DRM-protected".into()))
}

type Address = (String, Option<(String, String)>, String);

pub(super) fn address(f: &AdaptiveFormat, itag: u32) -> Result<Address, NativeError> {
    if itag == 234 {
        return Ok((
            f.url.clone().unwrap_or_default(),
            None,
            featherplay_core::model::HLS_MIME.into(),
        ));
    }
    let (url, sig) = match f.url.as_deref() {
        Some(u) => (u.to_string(), None),
        None => {
            let sc = f
                .signature_cipher
                .as_deref()
                .ok_or_else(|| NativeError::NoUrl(format!("format {itag} has no URL")))?;
            let url = form_value(sc, "url").ok_or_else(|| failed("a cipher without a URL"))?;
            let s = form_value(sc, "s").ok_or_else(|| failed("a cipher without s"))?;
            let sp = form_value(sc, "sp").unwrap_or_else(|| "signature".into());
            (url, Some((sp, s)))
        }
    };
    if !url.starts_with("https://") {
        return Err(failed(format!("format {itag}'s URL isn't https")));
    }
    let mime = query_param(&url, "mime")
        .filter(|m| m.contains('/'))
        .or_else(|| {
            f.mime_type
                .as_deref()
                .map(|m| m.split(';').next().unwrap_or(m).trim().to_string())
        })
        .unwrap_or_else(|| "audio/mp4".into());
    Ok((url, sig, mime))
}
