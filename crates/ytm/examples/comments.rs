//! Opt-in shape check. Do not print account details, user content or tokens.
use featherplay_ytm::YtMusic;
#[tokio::main]
async fn main() {
    let Some(video) = std::env::args().nth(1) else {
        return;
    };
    let Ok(api) = YtMusic::guest() else { return };
    match api.comments(&video, None, None).await {
        Ok(page) => {
            println!(
                "rows={} sorts={} more={}",
                page.rows.len(),
                page.sorts.iter().flatten().count(),
                page.more.is_some()
            );
            if let Some(row) = page.rows.iter().find(|r| r.more.is_some()) {
                println!(
                    "replies={:?}",
                    api.comments(&video, row.more.as_ref(), Some(&row.id))
                        .await
                        .map(|p| p.rows.len())
                );
            }
        }
        Err(e) => println!("read failed {e:?}"),
    }
}
