//! Public thumbnails only. No account headers or user-provided hosts, and no redirect to
//! an address that `url` wouldn't load itself.

mod cache;
mod flight;

use std::path::PathBuf;
use std::sync::Arc;
#[cfg(not(any(test, feature = "probe")))]
use std::sync::OnceLock;
#[cfg(not(any(test, feature = "probe")))]
use std::time::Duration;

#[cfg(not(any(test, feature = "probe")))]
use featherplay_store::Paths;
use tokio::sync::Semaphore;

use super::super::edge_for;
use super::{Crop, Decoded, DiskOutcome, Failure, blocking, decode, fetch_pipeline};
#[cfg(not(any(test, feature = "probe")))]
use super::{DOWNLOADS, MAX_BYTES, WORKERS};
#[cfg(not(any(test, feature = "probe")))]
use cache::file_name;
use cache::{Cache, Read};

#[derive(Default)]
pub(crate) struct Disk {
    downloads: flight::Downloads,
    cache: Cache,
}

#[cfg(not(any(test, feature = "probe")))]
pub(crate) async fn warm(disk: &Arc<Disk>, raw: &str, edge: u32) {
    let Some(url) = super::url::request_url(raw, edge, Crop::Square) else {
        return;
    };
    // A fixed address already supplies the bar's file.
    if super::url::request_url(raw, edge_for(0), Crop::Square).as_ref() == Some(&url) {
        return;
    }
    let path = Paths::resolve().cache.join("covers").join(file_name(&url));
    warm_with(&DOWNLOADS, disk.clone(), path, url, download).await;
}

async fn warm_with<F, Fut>(
    downloads: &Semaphore,
    disk: Arc<Disk>,
    path: PathBuf,
    url: String,
    transfer: F,
) where
    F: FnOnce(String) -> Fut + Send + 'static,
    Fut: Future<Output = Option<Vec<u8>>> + Send + 'static,
{
    let flight = disk.downloads.join(url);
    let Ok(Some((disk, path))) =
        blocking(move || disk.cache.missing(&path).then_some((disk, path))).await
    else {
        return;
    };
    let Ok(_permit) = downloads.acquire().await else {
        return;
    };
    if let Some(bytes) = flight.receive(transfer).await {
        let _ = blocking(move || {
            flight.saved.get_or_init(|| disk.cache.write(&path, &bytes));
        })
        .await;
    }
}

#[cfg(not(any(test, feature = "probe")))]
pub(super) async fn fetch(
    disk: Arc<Disk>,
    url: &str,
    physical: u32,
    crop: Crop,
    online: bool,
) -> Result<Decoded, Failure> {
    let edge = edge_for(physical);
    let Some(url) = super::url::request_url(url, edge, crop) else {
        let long = url.len() > super::url::LONGEST;
        super::url::failed(url, if long { "too long" } else { "refused" });
        return Err(Failure::Refused);
    };
    let path = Paths::resolve().cache.join("covers").join(file_name(&url));
    fetch_with(
        &WORKERS,
        &DOWNLOADS,
        disk,
        path,
        url,
        (physical, crop, online),
        download,
    )
    .await
}

async fn fetch_with<F, Fut>(
    workers: &'static Semaphore,
    downloads: &'static Semaphore,
    disk: Arc<Disk>,
    path: PathBuf,
    url: String,
    (physical, crop, online): (u32, Crop, bool),
    transfer: F,
) -> Result<Decoded, Failure>
where
    F: FnOnce(String) -> Fut + Send + 'static,
    Fut: Future<Output = Option<Vec<u8>>> + Send + 'static,
{
    let edge = edge_for(physical);
    // Join before checking disk so a second miss cannot race the first write.
    // Only an online miss starts the transfer.
    let flight = online.then(|| disk.downloads.join(url.clone()));
    fetch_pipeline(
        workers,
        downloads,
        move |permit| async move {
            blocking(move || {
                let repair = match disk.cache.read(&path, edge, crop) {
                    Read::Hit(decoded, bytes) => {
                        return Ok(DiskOutcome::Hit(Decoded::new(
                            decoded, &bytes, physical, crop, permit,
                        )));
                    }
                    Read::Refused => return Err(Failure::Refused),
                    Read::Miss => None,
                    Read::Repair(ticket) => Some(ticket),
                };
                Ok(DiskOutcome::Miss((permit, (disk, path, repair))))
            })
            .await
            .map_err(|_| Failure::Retry)?
        },
        move |(disk, path, repair)| async move {
            let flight = flight.ok_or(Failure::Retry)?;
            let ticket = repair.clone();
            let bytes = flight
                .receive(move |url| async move {
                    if ticket.is_some_and(|t| t.exhausted()) {
                        return None;
                    }
                    transfer(url).await
                })
                .await
                .ok_or_else(|| {
                    if repair.as_ref().is_some_and(|t| t.exhausted()) {
                        Failure::Refused
                    } else {
                        Failure::Retry
                    }
                })?;
            Ok((disk, path, flight, bytes, repair))
        },
        move |(disk, path, flight, bytes, repair), permit| async move {
            blocking(move || {
                let Some(image) = decode(&bytes, physical, crop, permit) else {
                    #[cfg(not(any(test, feature = "probe")))]
                    super::url::failed(&url, &format!("no picture in {} bytes", bytes.len()));
                    #[cfg(any(test, feature = "probe"))]
                    let _ = &url;
                    return Err(if let Some(ticket) = repair {
                        ticket.decode_failed();
                        Failure::Refused
                    } else {
                        Failure::Retry
                    });
                };
                flight.saved.get_or_init(|| disk.cache.write(&path, &bytes));
                Ok(image)
            })
            .await
            .map_err(|_| Failure::Retry)?
        },
    )
    .await
}

#[cfg(not(any(test, feature = "probe")))]
async fn download(url: String) -> Option<Vec<u8>> {
    match transfer(&url).await {
        Ok(bytes) => Some(bytes),
        Err(why) => {
            super::url::failed(&url, &why);
            None
        }
    }
}

/// The picture's bytes, or why they didn't come: words for the log, without the address.
#[cfg(not(any(test, feature = "probe")))]
async fn transfer(url: &str) -> Result<Vec<u8>, String> {
    let mut response = get(url).await?;
    if response.status().is_redirection() {
        // A mix whose songs have no picture is sent to a plain one on another host.
        let to = response.headers().get("location");
        let to = to.and_then(|to| response.url().join(to.to_str().ok()?).ok());
        let to = to.filter(|to| super::url::ours(to.as_str()));
        response = get(to.ok_or("sent elsewhere")?.as_str()).await?;
    }
    let size = response.content_length().unwrap_or_default();
    if !response.status().is_success() {
        return Err(format!("status {}", response.status().as_u16()));
    }
    let large = || format!("over {MAX_BYTES} bytes");
    if size > MAX_BYTES as u64 {
        return Err(large());
    }
    let mut bytes = Vec::with_capacity(size as usize);
    while let Some(chunk) = response.chunk().await.map_err(broke)? {
        if chunk.len() > MAX_BYTES - bytes.len() {
            return Err(large());
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

/// Covers come in bursts from two hosts, so they keep a few more connections
/// ready than the shared client, for a short time.
#[cfg(not(any(test, feature = "probe")))]
fn cover_client() -> reqwest::Client {
    static CLIENT: OnceLock<featherplay_proxy::Fresh> = OnceLock::new();
    CLIENT
        .get_or_init(|| {
            featherplay_proxy::Fresh::or_offline(|| {
                featherplay_proxy::client()
                    .connect_timeout(Duration::from_secs(5))
                    .redirect(reqwest::redirect::Policy::none())
                    .pool_max_idle_per_host(6)
                    .pool_idle_timeout(Duration::from_secs(15))
                    .build()
            })
        })
        .client()
}

#[cfg(not(any(test, feature = "probe")))]
async fn get(url: &str) -> Result<reqwest::Response, String> {
    let request = cover_client().get(url);
    let request = request.header("user-agent", "featherplay");
    let answer = request.timeout(Duration::from_secs(15)).send().await;
    answer.map_err(broke)
}

#[cfg(not(any(test, feature = "probe")))]
fn broke(e: reqwest::Error) -> String {
    let late = e.is_timeout();
    if late { "timed out" } else { "no connection" }.into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::art::load::{AT_ONCE, DOWNLOAD_AT_ONCE};
    use std::time::Duration;
    use tokio::sync::oneshot;
    use tokio::time::timeout;

    fn png() -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        image::RgbaImage::new(32, 32)
            .write_to(&mut out, image::ImageFormat::Png)
            .unwrap();
        out.into_inner()
    }

    #[tokio::test]
    async fn the_tile_joins_the_preload_and_the_next_song_finds_the_file() {
        static WORK: Semaphore = Semaphore::const_new(1);
        static NET: Semaphore = Semaphore::const_new(2);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(cache::file_name("album"));
        let disk = Arc::new(Disk::default());
        let (start, started) = oneshot::channel();
        let (land, reply) = oneshot::channel();
        let warm = tokio::spawn(warm_with(
            &NET,
            disk.clone(),
            path.clone(),
            "album".into(),
            move |_| async {
                start.send(()).unwrap();
                reply.await.ok()
            },
        ));
        timeout(Duration::from_secs(5), started)
            .await
            .unwrap()
            .unwrap();
        let no_second = |_| async { panic!("fetched the same sleeve twice") };
        let tile = fetch_with(
            &WORK,
            &NET,
            disk.clone(),
            path.clone(),
            "album".into(),
            (544, Crop::Square, true),
            no_second,
        );
        let send = async {
            while NET.available_permits() != 0 {
                tokio::task::yield_now().await;
            }
            land.send(png()).unwrap();
        };
        let (image, ()) = timeout(Duration::from_secs(5), async { tokio::join!(tile, send) })
            .await
            .unwrap();
        assert!(image.is_ok());
        warm.await.unwrap();
        assert_eq!(
            featherplay_store::read_sealed(&path, super::super::MAX_BYTES).unwrap(),
            png()
        );
        warm_with(&NET, disk, path, "album".into(), no_second).await;
    }

    #[tokio::test]
    async fn repair_only_counts_when_a_downloaded_cover_fails_to_decode() {
        const LIMIT: Duration = Duration::from_secs(3);
        static TEST_WORKERS: Semaphore = Semaphore::const_new(AT_ONCE);
        static TEST_DOWNLOADS: Semaphore = Semaphore::const_new(DOWNLOAD_AT_ONCE);

        let dir = tempfile::tempdir().unwrap();
        let disk = Arc::new(Disk::default());
        let good = png();

        // 1. Damaged cached cover: cancel during transfer, fail transfer, cancel before decode,
        // then succeed on a real decode.
        let path = dir.path().join(cache::file_name("cover-1"));
        disk.cache.write(&path, b"broken");

        // Cancel during transfer.
        let (started_tx, started_rx) = oneshot::channel();
        let task = tokio::spawn(fetch_with(
            &TEST_WORKERS,
            &TEST_DOWNLOADS,
            disk.clone(),
            path.clone(),
            "https://lh3.googleusercontent.com/cover-1".into(),
            (120, Crop::Square, true),
            move |_| async move {
                let _ = started_tx.send(());
                std::future::pending::<Option<Vec<u8>>>().await
            },
        ));
        timeout(LIMIT, started_rx).await.unwrap().unwrap();
        task.abort();
        let _ = timeout(LIMIT, task).await.unwrap();

        // Transfer fails: must return Retry (ordinary retry rules), not Refused.
        let err = timeout(
            LIMIT,
            fetch_with(
                &TEST_WORKERS,
                &TEST_DOWNLOADS,
                disk.clone(),
                path.clone(),
                "https://lh3.googleusercontent.com/cover-1".into(),
                (120, Crop::Square, true),
                |_| async { None },
            ),
        )
        .await
        .unwrap()
        .err()
        .expect("transfer failure should error");
        assert!(
            matches!(err, Failure::Retry),
            "transfer failure on a damaged cover must use Retry"
        );

        // Cancel after transfer finishes, while waiting for a decode worker.
        let (in_tx, in_rx) = oneshot::channel();
        let (go_tx, go_rx) = oneshot::channel();
        let (sent_tx, sent_rx) = oneshot::channel();
        let bytes = good.clone();
        let task = tokio::spawn(fetch_with(
            &TEST_WORKERS,
            &TEST_DOWNLOADS,
            disk.clone(),
            path.clone(),
            "https://lh3.googleusercontent.com/cover-1".into(),
            (120, Crop::Square, true),
            move |_| async move {
                let _ = in_tx.send(());
                let _ = go_rx.await;
                let _ = sent_tx.send(());
                Some(bytes)
            },
        ));
        timeout(LIMIT, in_rx).await.unwrap().unwrap();
        let held = TEST_WORKERS
            .try_acquire_many(AT_ONCE as u32)
            .expect("decode workers should be free during download");
        go_tx.send(()).unwrap();
        timeout(LIMIT, sent_rx).await.unwrap().unwrap();
        for _ in 0..20 {
            tokio::task::yield_now().await;
        }
        assert!(!task.is_finished(), "should wait for a decode worker");
        task.abort();
        let _ = timeout(LIMIT, task).await.unwrap();
        drop(held);

        // The picture can be shown even if its cache file cannot be saved.
        let blocked = path.clone();
        let bytes = good.clone();
        let unsaved = timeout(
            LIMIT,
            fetch_with(
                &TEST_WORKERS,
                &TEST_DOWNLOADS,
                disk.clone(),
                path.clone(),
                "https://lh3.googleusercontent.com/cover-1".into(),
                (120, Crop::Square, true),
                move |_| async move {
                    std::fs::create_dir(blocked).unwrap();
                    Some(bytes)
                },
            ),
        )
        .await
        .unwrap();
        assert!(unsaved.is_ok());
        drop(unsaved);
        std::fs::remove_dir(&path).unwrap();

        // Now a fresh transfer decodes and saves the cover.
        let bytes = good.clone();
        let loaded = timeout(
            LIMIT,
            fetch_with(
                &TEST_WORKERS,
                &TEST_DOWNLOADS,
                disk.clone(),
                path.clone(),
                "https://lh3.googleusercontent.com/cover-1".into(),
                (120, Crop::Square, true),
                move |_| async move { Some(bytes) },
            ),
        )
        .await
        .unwrap();
        assert!(loaded.is_ok(), "fresh transfer should repair the cover");

        // Now cached on disk: hits without downloading again.
        let hit = timeout(
            LIMIT,
            fetch_with(
                &TEST_WORKERS,
                &TEST_DOWNLOADS,
                disk.clone(),
                path.clone(),
                "https://lh3.googleusercontent.com/cover-1".into(),
                (120, Crop::Square, true),
                |_| async { panic!("should hit disk after repair") },
            ),
        )
        .await
        .unwrap();
        assert!(hit.is_ok());

        // 2. A fresh download that fails to decode uses up the single repair.
        let bad_path = dir.path().join(cache::file_name("cover-2"));
        disk.cache.write(&bad_path, b"broken");
        let err = timeout(
            LIMIT,
            fetch_with(
                &TEST_WORKERS,
                &TEST_DOWNLOADS,
                disk.clone(),
                bad_path.clone(),
                "https://lh3.googleusercontent.com/cover-2".into(),
                (120, Crop::Square, true),
                |_| async { Some(b"still not an image".to_vec()) },
            ),
        )
        .await
        .unwrap()
        .err()
        .expect("undecodable download should fail");
        assert!(
            matches!(err, Failure::Refused),
            "undecodable repair should refuse further tries"
        );
        let err = timeout(
            LIMIT,
            fetch_with(
                &TEST_WORKERS,
                &TEST_DOWNLOADS,
                disk.clone(),
                bad_path,
                "https://lh3.googleusercontent.com/cover-2".into(),
                (120, Crop::Square, true),
                |_| async { panic!("second repair download must not start") },
            ),
        )
        .await
        .unwrap()
        .err()
        .expect("second repair should be refused");
        assert!(matches!(err, Failure::Refused));
    }
}
