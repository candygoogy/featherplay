//! WEB comments have their own client version. Never pass a Music cursor
//! here or follow a redirect with account headers or a public write.
use super::{YtMusic, http};
use crate::comments::{Cursor, Failure, Page, video_id};
use crate::convert::comments::{answer, discover, page};
use reqwest::Client;
use serde_json::{Value, json};
use std::time::Duration;

const FIELDS: &str = "currentVideoEndpoint/watchEndpoint/videoId,responseContext/mainAppWebResponseContext/loggedOut,contents/twoColumnWatchNextResults/results/results/contents/itemSectionRenderer(sectionIdentifier,contents(continuationItemRenderer/continuationEndpoint/continuationCommand/token,messageRenderer/text))";
const ROOT: &str = "https://www.youtube.com/youtubei/v1/";

impl YtMusic {
    fn discussion_client(&self) -> Result<Client, Failure> {
        featherplay_proxy::client()
            .http1_only()
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(20))
            .default_headers(http::identity_headers(self.identity()))
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .build()
            .map_err(|_| Failure::Offline)
    }

    fn discussion_request(
        &self,
        http: &Client,
        path: &str,
        mut body: Value,
    ) -> Result<reqwest::RequestBuilder, Failure> {
        body["context"] =
            json!({"client":{"clientName":"WEB","clientVersion":"2.20261215.01.00","hl":"en"}});
        let request = http
            .post(format!("{ROOT}{path}?prettyPrint=false"))
            .json(&body);
        let request = if self.signed_in() {
            self.sign_web(request).map_err(|_| Failure::Unverified)?
        } else {
            request
        };
        Ok(request.header("User-Agent", "Mozilla/5.0 (gzip)"))
    }

    async fn discussion_read(
        &self,
        http: &Client,
        path: &str,
        body: Value,
        mask: bool,
    ) -> Result<Value, Failure> {
        let mut req = self.discussion_request(http, path, body)?;
        if mask {
            req = req.query(&[("fields", FIELDS)])
        }
        let res = req.send().await.map_err(|_| Failure::Offline)?;
        match res.status().as_u16() {
            200 => {}
            401 | 403 => return Err(Failure::Restricted),
            429 => return Err(wait(&res)),
            _ => return Err(Failure::Offline),
        }
        let raw = http::sized_body(res).await.map_err(|_| Failure::Invalid)?;
        answer(&raw, self.signed_in())
    }

    pub async fn comments(
        &self,
        video: &str,
        at: Option<&Cursor>,
        parent: Option<&str>,
    ) -> Result<Page, Failure> {
        if !video_id(video) || at.is_none() && parent.is_some() {
            return Err(Failure::Unavailable);
        }
        let http = self.discussion_client()?;
        let cursor = match at {
            Some(c) => c.clone(),
            None => {
                let data = self
                    .discussion_read(&http, "next", json!({"videoId":video}), true)
                    .await?;
                discover(&data, video)?
            }
        };
        let data = self
            .discussion_read(&http, "next", json!({"continuation":cursor.0}), false)
            .await?;
        page(&data, video, parent)
    }
}

fn wait(res: &reqwest::Response) -> Failure {
    Failure::Wait(
        res.headers()
            .get("Retry-After")
            .and_then(|v| v.to_str().ok()?.parse().ok())
            .unwrap_or(60),
    )
}
