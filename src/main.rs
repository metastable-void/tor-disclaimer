
use std::{net::{Ipv4Addr, SocketAddr}, sync::{Arc, Mutex}, time::Duration};

use axum::{
    extract::State, response::IntoResponse, routing::get, Router
};

use askama::Template;

use reqwest::Url;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone)]
struct AppState {
    public_ipv4_addr: Arc<Mutex<Option<Ipv4Addr>>>,
}

impl Default for AppState {
    fn default() -> Self {
        Self {
            public_ipv4_addr: Arc::new(Mutex::new(None)),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct IpResponse {
    ip: Ipv4Addr,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct OnionooRelay {
    nickname: String,
    fingerprint: String,
    or_addresses: Vec<SocketAddr>,
    advertised_bandwidth: usize,
    exit_policy: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct OnionooResponse {
    relays: Vec<OnionooRelay>,
}

#[derive(Template, Debug, Clone)]
#[template(path = "main.html")]
#[allow(dead_code)]
struct MainTemplate {
    has_exit: bool,
    relays: Vec<RelaySummary>,
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
struct RelaySummary {
    nickname: String,
    fingerprint: String,
    or_addresses: Vec<String>,
    advertised_bandwidth_mibps: f64,
    is_exit: bool,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    env_logger::init();

    let state = Arc::new(AppState::default());
    let state_clone = state.clone();

    let app = Router::new()
        .route("/", get(handler))
        .with_state(state);

    tokio::spawn(async move {
        loop {
            let state = state_clone.clone();
            let res = (move || async move {
                let body: IpResponse = reqwest::get("https://v4.ip.menhera.org/")
                    .await?
                    .json()
                    .await?;

                (*state.public_ipv4_addr.lock().unwrap()) = Some(body.ip);

                Ok::<_, anyhow::Error>(())
            })().await;

            if let Err(_) = res {
                log::warn!("Failed to get my IP");
                tokio::time::sleep(Duration::from_secs(5)).await;
            } else {
                tokio::time::sleep(Duration::from_secs(30)).await;
            }
        }
    });

    let listener = tokio::net::TcpListener::bind("[::]:80").await?;
    axum::serve(listener, app).await?;

    Ok(())
}

async fn handler(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let ipv4_addr = *state.public_ipv4_addr.lock().unwrap();
    let ipv4_addr = if let Some(addr) = ipv4_addr {
        addr
    } else {
        return (
            axum::http::StatusCode::SERVICE_UNAVAILABLE,
            "Temporary Unavailable",
        ).into_response();
    }.to_string();

    let mut relays = Vec::new();
    let mut has_exit = false;

    let raw_relays = if let Ok(r) = get_relays(&ipv4_addr).await {
        r
    } else {
        return (
            axum::http::StatusCode::SERVICE_UNAVAILABLE,
            "Temporary Unavailable",
        ).into_response();
    };

    for relay_raw in raw_relays {
        let is_exit = !relay_raw.exit_policy.iter().all(|p| p == "reject *:*");
        let nickname = relay_raw.nickname;
        let fingerprint = relay_raw.fingerprint;
        let or_addresses: Vec<String> = relay_raw.or_addresses.iter().map(|a| a.to_string()).collect();
        let advertised_bandwidth_mibps = (relay_raw.advertised_bandwidth as f64) * 8. / 1024. / 1024.;

        if is_exit {
            has_exit = true;
        }

        relays.push(RelaySummary {
            nickname,
            fingerprint,
            or_addresses,
            is_exit,
            advertised_bandwidth_mibps,
        });
    }
    
    let tmpl = MainTemplate {
        has_exit,
        relays,
    };

    let html = tmpl.render().unwrap();
    (
        axum::http::StatusCode::OK,
        [
            (
                "Content-Type",
                "text/html",
            )
        ],
        html,
    ).into_response()
}

async fn get_relays(search: &str) -> anyhow::Result<Vec<OnionooRelay>> {
    let url = Url::parse_with_params("https://onionoo.torproject.org/details", [("search", search)]).unwrap();
    let body: OnionooResponse = reqwest::get(url)
        .await?
        .json()
        .await?;

    Ok(body.relays)
}
