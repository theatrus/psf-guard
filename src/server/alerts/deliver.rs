//! Sending an alert to its destinations: ntfy, Discord, Slack, a webhook of
//! a person's own, or the Chatstronomy Hub.

use std::time::Duration;

use serde::Serialize;

use super::{chatstronomy, Alert, AlertSettings, Destination, DestinationKind};

/// How long one destination may take to accept a message.
const TIMEOUT: Duration = Duration::from_secs(15);

/// What happened when a message went to one destination.
#[derive(Debug, Clone, PartialEq, Serialize, schemars::JsonSchema, ts_rs::TS)]
#[ts(rename = "AlertDelivery")]
pub struct Delivery {
    /// The destination's name.
    pub destination: String,
    pub sent: bool,
    /// The HTTP status the destination answered with, when it answered.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub status: Option<u16>,
    /// Why the message was not sent. Never the body of the destination's
    /// reply, which may echo its address.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub error: Option<String>,
}

pub(super) fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(TIMEOUT)
        .user_agent(concat!("psf-guard/", env!("CARGO_PKG_VERSION")))
        .build()
        .expect("alerts HTTP client should build")
}

/// Send `alert` to every destination that is on, from a runner thread.
pub(super) fn send_all(settings: &AlertSettings, alert: &Alert) -> Vec<Delivery> {
    let Ok(runtime) = tokio::runtime::Handle::try_current() else {
        tracing::warn!("Alerts need the server's async runtime; nothing was sent");
        return Vec::new();
    };
    let client = client();
    // Only the Hub takes a picture; make it once, on this runner thread.
    let jpeg = if settings.sends_to(DestinationKind::Chatstronomy) {
        alert
            .preview
            .as_deref()
            .and_then(chatstronomy::preview_jpeg)
    } else {
        None
    };
    runtime.block_on(async {
        let mut deliveries = Vec::new();
        for destination in settings.destinations.iter().filter(|d| d.on) {
            deliveries.push(send(&client, destination, alert, jpeg.as_deref()).await);
        }
        deliveries
    })
}

/// Send `alert` to every destination that is on, from the async runtime. No
/// picture goes with it.
pub(crate) async fn send_to_all(settings: &AlertSettings, alert: &Alert) -> Vec<Delivery> {
    let client = client();
    let mut deliveries = Vec::new();
    for destination in settings.destinations.iter().filter(|d| d.on) {
        deliveries.push(send(&client, destination, alert, None).await);
    }
    deliveries
}

/// Send `alert` to `destination`, whether or not it is on: the Send test
/// button's message.
pub async fn send_one(destination: &Destination, alert: &Alert) -> Delivery {
    send(&client(), destination, alert, None).await
}

async fn send(
    client: &reqwest::Client,
    destination: &Destination,
    alert: &Alert,
    jpeg: Option<&[u8]>,
) -> Delivery {
    let failed = |error: String| Delivery {
        destination: destination.name.clone(),
        sent: false,
        status: None,
        error: Some(error),
    };
    let url = match destination.check_url() {
        Ok(url) => url,
        Err(error) => return failed(error),
    };
    if destination.kind == DestinationKind::Chatstronomy {
        return chatstronomy::send(client, destination, url, alert, jpeg).await;
    }
    let request = request(client, destination, url, alert);
    match request.send().await {
        Ok(response) => {
            let status = response.status();
            Delivery {
                destination: destination.name.clone(),
                sent: status.is_success(),
                status: Some(status.as_u16()),
                error: (!status.is_success())
                    .then(|| format!("{} answered {status}", destination.kind.label())),
            }
        }
        Err(error) => failed(request_error(&error)),
    }
}

/// Why a request got no answer, in a few words. Never the address, which
/// may be a destination's secret.
pub(super) fn request_error(error: &reqwest::Error) -> String {
    if error.is_timeout() {
        format!("no answer within {} seconds", TIMEOUT.as_secs())
    } else if error.is_connect() {
        "could not connect".to_owned()
    } else {
        "the request failed".to_owned()
    }
}

fn request(
    client: &reqwest::Client,
    destination: &Destination,
    url: url::Url,
    alert: &Alert,
) -> reqwest::RequestBuilder {
    let bearer = |request: reqwest::RequestBuilder| match &destination.token {
        Some(token) => request.bearer_auth(token),
        None => request,
    };
    match destination.kind {
        DestinationKind::Ntfy => {
            // ntfy's JSON form carries any text, where its headers carry
            // only ASCII. It goes to the server's root, with the topic in
            // the body: the topic is the address's last path segment.
            let (root, topic) = ntfy_root_and_topic(url);
            let mut body = serde_json::json!({
                "topic": topic,
                "title": alert.title,
                "message": alert.message,
                "tags": [ntfy_tag(alert.event)],
                "priority": ntfy_priority(alert.event),
            });
            if let Some(link) = &alert.link {
                body["click"] = link.as_str().into();
            }
            bearer(client.post(root).json(&body))
        }
        DestinationKind::Discord => client.post(url).json(&serde_json::json!({
            "content": format!("**{}**\n{}{}", alert.title, alert.message, link_line(alert)),
        })),
        DestinationKind::Slack => client.post(url).json(&serde_json::json!({
            "text": format!("*{}*\n{}{}", alert.title, alert.message, link_line(alert)),
        })),
        DestinationKind::Webhook => bearer(client.post(url).json(alert)),
        // `send` posts to the Hub with the destination's pairing.
        DestinationKind::Chatstronomy => {
            client.post(url).json(&chatstronomy::hub_alert(alert, None))
        }
    }
}

fn link_line(alert: &Alert) -> String {
    alert
        .link
        .as_deref()
        .map(|link| format!("\n{link}"))
        .unwrap_or_default()
}

/// `https://ntfy.sh/observatory` is the server `https://ntfy.sh/` and the
/// topic `observatory`. A server under a path keeps it:
/// `https://example.net/ntfy/observatory` posts to `https://example.net/ntfy/`.
fn ntfy_root_and_topic(mut url: url::Url) -> (url::Url, String) {
    let topic = url
        .path_segments()
        .and_then(|mut segments| segments.next_back().map(str::to_owned))
        .unwrap_or_default();
    if let Ok(mut segments) = url.path_segments_mut() {
        segments.pop().push("");
    }
    url.set_query(None);
    (url, topic)
}

fn ntfy_tag(event: &str) -> &'static str {
    match event {
        "frames_turning_bad" => "warning",
        "goal_reached" => "white_check_mark",
        "stacks_refreshed" => "milky_way",
        "tonights_plan" => "telescope",
        _ => "bell",
    }
}

/// ntfy's priorities run from 1 (min) to 5 (max); 3 is the default.
fn ntfy_priority(event: &str) -> u8 {
    match event {
        "frames_turning_bad" => 4,
        _ => 3,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alert() -> Alert {
        Alert {
            key: super::super::AlertKey::Test,
            profile_id: None,
            preview: None,
            event: "frames_turning_bad",
            title: "M31: Ha frames are failing".into(),
            message: "The last 3 Ha frames failed screening.".into(),
            database: "Observatory".into(),
            target: Some("M31".into()),
            filter: Some("Ha".into()),
            link: Some("https://guard.example.net/#/sequence?db=obs&project=1&target=2".into()),
            at: "2026-12-05T06:00:00Z".into(),
        }
    }

    fn destination(kind: DestinationKind, url: &str) -> Destination {
        Destination {
            id: "a".into(),
            name: "Phone".into(),
            kind,
            url: url.into(),
            token: Some("tk_secret".into()),
            on: true,
            pairing: None,
        }
    }

    fn built(kind: DestinationKind) -> reqwest::Request {
        built_at(kind, "https://example.net/hook", &alert())
    }

    fn built_at(kind: DestinationKind, url: &str, alert: &Alert) -> reqwest::Request {
        let destination = destination(kind, url);
        let url = destination.check_url().unwrap();
        request(&client(), &destination, url, alert)
            .build()
            .unwrap()
    }

    fn json(request: &reqwest::Request) -> serde_json::Value {
        serde_json::from_slice(request.body().unwrap().as_bytes().unwrap()).unwrap()
    }

    #[test]
    fn ntfy_gets_json_at_the_server_root_with_the_topic() {
        let mut alert = alert();
        alert.title = "NGC 7000 – Hα frames are failing".into();
        let request = built_at(
            DestinationKind::Ntfy,
            "https://ntfy.sh/my-observatory",
            &alert,
        );
        assert_eq!(request.url().as_str(), "https://ntfy.sh/");
        assert_eq!(request.headers()["Authorization"], "Bearer tk_secret");
        let body = json(&request);
        assert_eq!(body["topic"], "my-observatory");
        // Any text survives, where ntfy's headers would carry only ASCII.
        assert_eq!(body["title"], "NGC 7000 – Hα frames are failing");
        assert_eq!(body["message"], "The last 3 Ha frames failed screening.");
        assert_eq!(body["tags"], serde_json::json!(["warning"]));
        assert_eq!(body["priority"], 4);
        assert_eq!(
            body["click"],
            "https://guard.example.net/#/sequence?db=obs&project=1&target=2"
        );

        // A server under a path keeps it.
        let request = built_at(
            DestinationKind::Ntfy,
            "http://192.168.1.5/ntfy/rig?x=1",
            &alert,
        );
        assert_eq!(request.url().as_str(), "http://192.168.1.5/ntfy/");
        assert_eq!(json(&request)["topic"], "rig");
    }

    #[test]
    fn chats_get_json_with_the_title_and_link() {
        for (kind, field, title) in [
            (
                DestinationKind::Discord,
                "content",
                "**M31: Ha frames are failing**",
            ),
            (
                DestinationKind::Slack,
                "text",
                "*M31: Ha frames are failing*",
            ),
        ] {
            let request = built(kind);
            // A chat webhook's address is its secret: no token is sent.
            assert!(request.headers().get("Authorization").is_none());
            let body = json(&request);
            let text = body[field].as_str().unwrap();
            assert!(text.starts_with(title), "{text}");
            assert!(text.ends_with("target=2"), "{text}");
        }
    }

    #[test]
    fn a_webhook_gets_every_field() {
        let request = built(DestinationKind::Webhook);
        assert_eq!(request.headers()["Authorization"], "Bearer tk_secret");
        let body = json(&request);
        assert_eq!(body["event"], "frames_turning_bad");
        assert_eq!(body["target"], "M31");
        assert_eq!(body["filter"], "Ha");
        assert_eq!(body["database"], "Observatory");
        assert_eq!(body["at"], "2026-12-05T06:00:00Z");
    }
}
