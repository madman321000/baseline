//! Tauri commands: the UI's only API. Thin wrappers over `baseline_service`; errors become strings.

use std::time::Duration as StdDuration;

use baseline_core::metrics::weight_goal::WeightGoal;
use baseline_service::dashboard::{
    self, ActivityItem, FuelPoint, RawSummary, RecoveryDay, Running, Strength, Today, TrainingLoad,
};
use baseline_service::repcount::{RepCountCounts, RepCountStatus};
use baseline_service::scheduler::Command;
use baseline_service::secrets::{hae_token, rotate_hae_token};
use baseline_service::settings::Settings;
use baseline_service::{Connection, Provider};
use chrono::{Duration, NaiveDate, Utc};
use serde::Serialize;
use tauri::State;

use crate::state::AppState;

type Res<T> = Result<T, String>;

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// How long the OAuth connect flow waits for the browser.
pub const CONNECT_TIMEOUT: StdDuration = StdDuration::from_secs(300);

#[derive(Debug, Clone, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct AppInfo {
    pub version: String,
    pub data_dir: String,
    pub log_dir: String,
    /// Today in the user's time zone.
    pub today: String,
}

#[derive(Debug, Clone, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct HaeInfo {
    pub url: String,
    pub lan_ip: Option<String>,
    pub port: u16,
    pub token: String,
    pub listening: bool,
    pub last_ingest: Option<IngestInfo>,
    /// Apple Health source apps seen so far (to check MacroFactor is arriving).
    pub source_apps: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct IngestInfo {
    pub received_at: String,
    pub bytes: f64,
    pub metrics: f64,
    pub workouts: f64,
    pub status: String,
    pub detail: Option<String>,
}

fn today(st: &AppState) -> NaiveDate {
    Utc::now()
        .with_timezone(&st.rt.settings().tz())
        .date_naive()
}

fn day_or_today(st: &AppState, d: Option<String>) -> Res<NaiveDate> {
    match d {
        Some(s) => s.parse().map_err(|_| format!("bad date {s:?}")),
        None => Ok(today(st)),
    }
}

#[tauri::command]
pub fn app_info(st: State<'_, AppState>) -> AppInfo {
    AppInfo {
        version: baseline_core::version().to_string(),
        data_dir: st.data_dir.display().to_string(),
        log_dir: st.log_dir.display().to_string(),
        today: today(&st).to_string(),
    }
}

#[tauri::command]
pub fn get_settings(st: State<'_, AppState>) -> Settings {
    st.rt.settings()
}

#[tauri::command]
pub async fn save_settings(
    app: tauri::AppHandle,
    st: State<'_, AppState>,
    settings: Settings,
) -> Res<Settings> {
    let old = st.rt.settings();
    let new = st.rt.save_settings(settings).await.map_err(err)?;
    if old.launch_at_login != new.launch_at_login {
        crate::set_autostart(&app, new.launch_at_login);
    }
    crate::emit_changed(&app, "data");
    Ok(new)
}

#[tauri::command]
pub async fn today_view(st: State<'_, AppState>, date: Option<String>) -> Res<Today> {
    let d = day_or_today(&st, date)?;
    dashboard::today(&st.rt.store, &st.rt.settings(), d)
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn training_load(st: State<'_, AppState>, days: i64) -> Res<TrainingLoad> {
    dashboard::training_load(&st.rt.store, &st.rt.settings(), today(&st), days)
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn running(st: State<'_, AppState>, weeks: i64) -> Res<Running> {
    dashboard::running(&st.rt.store, &st.rt.settings(), today(&st), weeks)
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn strength(st: State<'_, AppState>, weeks: i64) -> Res<Strength> {
    dashboard::strength(&st.rt.store, &st.rt.settings(), today(&st), weeks)
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn recovery(st: State<'_, AppState>, days: i64) -> Res<Vec<RecoveryDay>> {
    dashboard::recovery(&st.rt.store, &st.rt.settings(), today(&st), days)
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn fuel(st: State<'_, AppState>, days: i64) -> Res<Vec<FuelPoint>> {
    dashboard::fuel(&st.rt.store, &st.rt.settings(), today(&st), days)
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn weight_goal(st: State<'_, AppState>, date: Option<String>) -> Res<Option<WeightGoal>> {
    let d = day_or_today(&st, date)?;
    dashboard::weight_goal_progress(&st.rt.store, &st.rt.settings(), d)
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn activities(st: State<'_, AppState>, days: i64) -> Res<Vec<ActivityItem>> {
    let to = today(&st);
    let from = to - Duration::days(days.clamp(1, 3650) - 1);
    dashboard::activities(&st.rt.store, &st.rt.settings(), from, to)
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn unlinked_records(st: State<'_, AppState>, days: i64) -> Res<Vec<RawSummary>> {
    let to = today(&st);
    let from = to - Duration::days(days.clamp(1, 3650) - 1);
    dashboard::unlinked_records(&st.rt.store, &st.rt.settings(), from, to)
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn merge_activities(
    app: tauri::AppHandle,
    st: State<'_, AppState>,
    ids: Vec<i64>,
    records: Vec<i64>,
) -> Res<i64> {
    let id = st.rt.merge_activities(&ids, &records).await.map_err(err)?;
    crate::emit_changed(&app, "data");
    Ok(id)
}

#[tauri::command]
pub async fn unmerge_activity(
    app: tauri::AppHandle,
    st: State<'_, AppState>,
    id: i64,
) -> Res<Vec<i64>> {
    let ids = st.rt.unmerge_activity(id).await.map_err(err)?;
    crate::emit_changed(&app, "data");
    Ok(ids)
}

#[tauri::command]
pub async fn reset_activity(app: tauri::AppHandle, st: State<'_, AppState>, id: i64) -> Res<()> {
    st.rt.reset_activity(id).await.map_err(err)?;
    crate::emit_changed(&app, "data");
    Ok(())
}

#[tauri::command]
pub fn connections(st: State<'_, AppState>) -> Res<Vec<Connection>> {
    Provider::ALL
        .iter()
        .map(|p| st.rt.connection(*p).map_err(err))
        .collect()
}

#[tauri::command]
pub fn set_client_secret(
    st: State<'_, AppState>,
    provider: Provider,
    secret: String,
) -> Res<Connection> {
    st.rt.set_client_secret(provider, &secret).map_err(err)?;
    st.rt.connection(provider).map_err(err)
}

#[tauri::command]
pub async fn connect(
    app: tauri::AppHandle,
    st: State<'_, AppState>,
    provider: Provider,
) -> Res<Connection> {
    let open = |url: &str| {
        use tauri_plugin_opener::OpenerExt;
        app.opener()
            .open_url(url, None::<&str>)
            .map_err(|e| e.to_string())
    };
    let c = st
        .rt
        .connect(provider, &st.waiters, open, CONNECT_TIMEOUT)
        .await
        .map_err(err)?;
    let _ = st.sched.try_send(Command::SyncNow);
    Ok(c)
}

#[tauri::command]
pub fn cancel_connect(st: State<'_, AppState>, provider: Provider) {
    st.rt.cancel_connect(provider, &st.waiters);
}

#[tauri::command]
pub fn disconnect(st: State<'_, AppState>, provider: Provider) -> Res<Connection> {
    st.rt.disconnect(provider).map_err(err)?;
    st.rt.connection(provider).map_err(err)
}

#[tauri::command]
pub fn sync_now(st: State<'_, AppState>) -> Res<()> {
    st.sched
        .try_send(Command::SyncNow)
        .map_err(|_| "a sync is already queued".to_string())
}

#[tauri::command]
pub async fn repcount_status(st: State<'_, AppState>) -> Res<RepCountStatus> {
    st.rt.repcount_status().await.map_err(err)
}

#[tauri::command]
pub async fn import_repcount_csv(
    app: tauri::AppHandle,
    st: State<'_, AppState>,
    name: String,
    text: String,
) -> Res<RepCountCounts> {
    let counts = st
        .rt
        .import_repcount_csv(&name, &text, Utc::now())
        .await
        .map_err(err)?;
    crate::emit_changed(&app, "data");
    Ok(counts)
}

/// Source address of the default route. A UDP `connect` sends nothing. With a VPN this is the
/// tunnel address, so it is only a fallback.
fn default_route_ip() -> Option<String> {
    let s = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("192.0.2.1:9").ok()?; // TEST-NET-1: never routed, nothing is sent
    Some(s.local_addr().ok()?.ip().to_string())
}

/// `(interface, IPv4)` pairs from `ifconfig -a` output.
fn parse_ifconfig(out: &str) -> Vec<(String, std::net::Ipv4Addr)> {
    let mut iface = "";
    let mut pairs = Vec::new();
    for line in out.lines() {
        if !line.starts_with([' ', '\t']) {
            iface = line.split(':').next().unwrap_or("");
        } else if let Some(rest) = line.trim_start().strip_prefix("inet ") {
            let addr = rest.split_whitespace().next().and_then(|a| a.parse().ok());
            if let Some(a) = addr {
                pairs.push((iface.to_string(), a));
            }
        }
    }
    pairs
}

/// Best address for a phone on the LAN: a private IPv4 on a non-tunnel interface, `en0` first.
fn pick_lan_ip(ifaces: &[(String, std::net::Ipv4Addr)]) -> Option<std::net::Ipv4Addr> {
    let usable = |(name, ip): &&(String, std::net::Ipv4Addr)| {
        let o = ip.octets();
        let cgnat = o[0] == 100 && (64..128).contains(&o[1]);
        let tunnel = ["utun", "ipsec", "ppp", "lo"]
            .iter()
            .any(|p| name.starts_with(p));
        ip.is_private() && !cgnat && !tunnel
    };
    let mut ok: Vec<_> = ifaces.iter().filter(usable).collect();
    ok.sort_by_key(|(name, _)| name != "en0"); // stable: keeps list order otherwise
    ok.first().map(|(_, ip)| *ip)
}

/// This Mac's LAN address, falling back to the default-route address.
fn lan_ip() -> Option<String> {
    let out = std::process::Command::new("/sbin/ifconfig")
        .arg("-a")
        .output()
        .ok();
    let text = out.map(|o| String::from_utf8_lossy(&o.stdout).into_owned());
    let picked = text.and_then(|t| pick_lan_ip(&parse_ifconfig(&t)));
    picked.map(|ip| ip.to_string()).or_else(default_route_ip)
}

#[cfg(test)]
mod lan_ip_tests {
    use super::*;

    fn p(n: &str, a: &str) -> (String, std::net::Ipv4Addr) {
        (
            n.to_string(),
            a.parse().unwrap_or(std::net::Ipv4Addr::UNSPECIFIED),
        )
    }

    #[test]
    fn vpn_active_picks_en0() {
        let l = [
            p("lo0", "127.0.0.1"),
            p("utun3", "100.64.1.2"),
            p("en0", "192.168.1.20"),
        ];
        assert_eq!(pick_lan_ip(&l), "192.168.1.20".parse().ok());
    }

    #[test]
    fn only_tunnel_gives_none() {
        let l = [
            p("lo0", "127.0.0.1"),
            p("utun3", "100.64.1.2"),
            p("utun4", "10.8.0.2"),
        ];
        assert_eq!(pick_lan_ip(&l), None);
    }

    #[test]
    fn prefers_en0() {
        let l = [p("en5", "10.0.0.7"), p("en0", "172.16.4.9")];
        assert_eq!(pick_lan_ip(&l), "172.16.4.9".parse().ok());
    }

    #[test]
    fn no_interfaces_gives_none() {
        assert_eq!(pick_lan_ip(&[]), None);
    }

    #[test]
    fn parses_ifconfig() {
        let t = "lo0: flags=8049<UP>\n\tinet 127.0.0.1 netmask 0xff000000\n\tinet6 ::1 prefixlen 128\nen0: flags=8863<UP>\n\tinet 192.168.1.20 netmask 0xffffff00 broadcast 192.168.1.255\n";
        assert_eq!(
            parse_ifconfig(t),
            vec![p("lo0", "127.0.0.1"), p("en0", "192.168.1.20")]
        );
    }
}

#[tauri::command]
pub async fn hae_info(st: State<'_, AppState>) -> Res<HaeInfo> {
    let token = match st.hae_token.read() {
        Ok(g) => g.clone(),
        Err(p) => p.into_inner().clone(),
    };
    let port = st.hae_port;
    let ip = lan_ip();
    let last = st
        .rt
        .store
        .last_ingest(baseline_core::model::Source::AppleHealth)
        .await
        .map_err(err)?;
    Ok(HaeInfo {
        url: format!(
            "http://{}:{port}/hae/ingest",
            ip.as_deref().unwrap_or("<this-mac>")
        ),
        lan_ip: ip,
        port,
        token,
        listening: st.server_ok,
        last_ingest: last.map(|e| IngestInfo {
            received_at: e.received_at.to_rfc3339(),
            bytes: e.bytes as f64,
            metrics: e.metrics as f64,
            workouts: e.workouts as f64,
            status: e.status,
            detail: e.detail,
        }),
        source_apps: st.rt.store.apple_health_source_apps().await.map_err(err)?,
    })
}

#[tauri::command]
pub async fn rotate_hae(st: State<'_, AppState>) -> Res<HaeInfo> {
    let t = rotate_hae_token(st.rt.secrets()).map_err(err)?;
    match st.hae_token.write() {
        Ok(mut g) => *g = t,
        Err(p) => *p.into_inner() = t,
    }
    hae_info(st).await
}

/// Ensure the HAE token exists (first run) and return it.
pub fn initial_hae_token(st: &baseline_service::Runtime) -> anyhow::Result<String> {
    Ok(hae_token(st.secrets())?)
}
