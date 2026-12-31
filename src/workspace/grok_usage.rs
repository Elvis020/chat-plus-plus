//! Grok Build weekly quota via an authenticated persistent `WKWebView` (`wry`).
//!
//! xAI's `grok` CLI does not expose subscription quota limits over ACP, so the
//! user signs in once at `grok.com/dashboard/usage` inside a native WebView tab.
//! WebKit persists the session cookies; an injected observer reads the
//! "Weekly included usage" card and feeds it into Chat++'s standard `seven_day`
//! `RateLimit` widget.
use super::ui::*;
use super::*;
use crate::agent::{LimitStatus, RateLimit};
use crate::icons::Glyph;
use futures::{StreamExt, channel::mpsc};
use gpui_component::{Sizable, button::Button, webview::WebView};

pub(super) const GROK_USAGE_URL: &str = "https://grok.com/dashboard/usage";

/// Injected into `grok.com/dashboard/usage` to extract the weekly included usage
/// card and post updates back to Chat++ over `window.ipc.postMessage`.
const GROK_USAGE_SCRIPT: &str = r#"(function() {
  if (window.__chatGrokUsageInstalled) return;
  window.__chatGrokUsageInstalled = true;

  let lastPayload = "";

  function post(obj) {
    const raw = JSON.stringify(obj);
    if (raw === lastPayload) return;
    lastPayload = raw;
    try {
      window.ipc.postMessage(raw);
    } catch (_) {}
  }

  function scan() {
    const href = String(window.location && window.location.href || "");
    const host = String(window.location && window.location.hostname || "");
    if (host.includes("accounts.x.ai") || href.includes("/sign-in") || href.includes("/login")) {
      post({ kind: "auth_required", url: href });
      return;
    }
    if (!href.includes("/dashboard/usage")) {
      return;
    }
    const text = (document.body && document.body.innerText) || "";
    if (!text) return;

    const idx = text.indexOf("Weekly included usage");
    if (idx === -1) {
      if (text.includes("Sign in") && text.length < 2500) {
        post({ kind: "auth_required", url: href });
      }
      return;
    }

    const slice = text.slice(idx, idx + 700);
    const pctMatch = slice.match(/(\d+(?:\.\d+)?)\s*%\s*used/i);
    if (!pctMatch) return;

    const usedPercent = parseFloat(pctMatch[1]);
    if (!Number.isFinite(usedPercent)) return;

    const resetMatch = slice.match(/Resets\s+([^\n]+)/i);
    const buildMatch = slice.match(/Grok Build\s+(\d+(?:\.\d+)?)\s*%/i);
    const totalMatch = text.slice(idx, idx + 1200).match(/Total\s+([0-9.,]+\s*[KMB]?\s*tokens)/i);

    post({
      kind: "usage",
      used_percent: usedPercent,
      resets_label: resetMatch ? ("Resets " + resetMatch[1].trim()) : null,
      grok_build_pct: buildMatch ? parseFloat(buildMatch[1]) : null,
      total_tokens: totalMatch ? totalMatch[1].replace(/\s+/g, " ").trim() : null
    });
  }

  function start() {
    scan();
    setInterval(scan, 2000);
    if (document.body) {
      new MutationObserver(() => scan()).observe(document.body, {
        childList: true,
        subtree: true,
        characterData: true
      });
    }
  }

  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", start, { once: true });
  } else {
    start();
  }
})();"#;

#[derive(Clone, Debug, PartialEq)]
pub(super) struct GrokQuotaSnapshot {
    pub used_percent: f64,
    pub resets_at: Option<i64>,
    pub resets_label: Option<String>,
    pub grok_build_pct: Option<f64>,
    pub total_tokens: Option<String>,
    pub fetched_at: chrono::DateTime<chrono::Utc>,
}

impl GrokQuotaSnapshot {
    pub(super) fn to_rate_limit(&self) -> RateLimit {
        let used = self.used_percent.clamp(0.0, 100.0);
        let status = if used >= 100.0 {
            LimitStatus::Rejected
        } else if used >= 85.0 {
            LimitStatus::Warning
        } else {
            LimitStatus::Allowed
        };
        RateLimit {
            window: "seven_day".to_string(),
            status,
            used: Some(used),
            resets_at: self.resets_at,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
enum GrokIpcMessage {
    AuthRequired,
    Usage {
        used_percent: f64,
        resets_label: Option<String>,
        grok_build_pct: Option<f64>,
        total_tokens: Option<String>,
    },
}

fn parse_grok_ipc(body: &str) -> Option<GrokIpcMessage> {
    let val: serde_json::Value = serde_json::from_str(body).ok()?;
    match val.get("kind")?.as_str()? {
        "auth_required" => Some(GrokIpcMessage::AuthRequired),
        "usage" => {
            let used_percent = val.get("used_percent")?.as_f64()?;
            if !used_percent.is_finite() || used_percent < 0.0 {
                return None;
            }
            let resets_label = val
                .get("resets_label")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let grok_build_pct = val
                .get("grok_build_pct")
                .and_then(|v| v.as_f64())
                .filter(|n| n.is_finite());
            let total_tokens = val
                .get("total_tokens")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            Some(GrokIpcMessage::Usage {
                used_percent,
                resets_label,
                grok_build_pct,
                total_tokens,
            })
        }
        _ => None,
    }
}

/// Parse reset labels like `"Resets 6 Jan 2027 (UTC)"` or `"Resets Jan 6, 2027"`
/// into a UTC Unix timestamp (midnight UTC of the reset day).
fn parse_reset_date_utc(label: &str) -> Option<i64> {
    let cleaned = label
        .trim()
        .trim_start_matches("Resets")
        .trim_start_matches("resets")
        .trim()
        .trim_end_matches("(UTC)")
        .trim_end_matches("UTC")
        .trim();
    for fmt in ["%d %b %Y", "%d %B %Y", "%b %d, %Y", "%B %d, %Y", "%Y-%m-%d"] {
        if let Ok(date) = chrono::NaiveDate::parse_from_str(cleaned, fmt) {
            return date
                .and_hms_opt(0, 0, 0)
                .map(|dt| dt.and_utc().timestamp());
        }
    }
    None
}

#[derive(Default)]
pub(super) struct GrokUsageState {
    pub(super) snapshot: Option<GrokQuotaSnapshot>,
    pub(super) auth_required: bool,
    pub(super) refreshing: bool,
    pub(super) error: Option<String>,
    pub(super) webview: Option<Entity<WebView>>,
    ipc_tx: Option<mpsc::UnboundedSender<GrokIpcMessage>>,
    _ipc_task: Option<Task<()>>,
}

impl Workspace {
    pub(super) fn current_agent_is_grok(&self) -> bool {
        self.current_thread()
            .and_then(|thread| self.settings.agents.get(thread.agent))
            .is_some_and(crate::agent::AgentSpec::uses_grok_adapter)
    }

    pub(super) fn grok_weekly_limit(&self) -> Option<RateLimit> {
        self.grok_usage.snapshot.as_ref().map(GrokQuotaSnapshot::to_rate_limit)
    }

    /// Open (or focus) the Grok Usage WebView tab so the user can sign in once
    /// or inspect `grok.com/dashboard/usage` directly inside Chat++.
    pub(super) fn open_grok_usage_tab(&mut self, cx: &mut Context<Self>) {
        self.close_usage(cx);
        self.open(TabKind::GrokUsage, cx);
    }

    /// Reload the persistent Grok Usage WebView in the background to pull a fresh
    /// weekly usage reading. If no WebView exists yet, opens the tab so the user
    /// can complete initial sign-in if needed.
    pub(super) fn refresh_grok_usage(&mut self, open_if_missing: bool, cx: &mut Context<Self>) {
        if let Some(webview) = self.grok_usage.webview.clone() {
            self.grok_usage.refreshing = true;
            self.grok_usage.error = None;
            let _ = webview.update(cx, |view, _| {
                let _ = view.load_url(GROK_USAGE_URL);
            });
            cx.notify();
        } else if open_if_missing {
            self.open_grok_usage_tab(cx);
        }
    }

    fn ensure_grok_usage_webview(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<WebView>> {
        if let Some(existing) = &self.grok_usage.webview {
            return Some(existing.clone());
        }
        let (tx, mut rx) = mpsc::unbounded::<GrokIpcMessage>();
        let tx_for_ipc = tx.clone();
        let builder = wry::WebViewBuilder::new()
            .with_url(GROK_USAGE_URL)
            .with_initialization_script(GROK_USAGE_SCRIPT)
            .with_ipc_handler(move |request| {
                if let Some(msg) = parse_grok_ipc(request.body()) {
                    let _ = tx_for_ipc.unbounded_send(msg);
                }
            });
        match builder.build_as_child(window) {
            Ok(raw) => {
                let webview = cx.new(|cx| WebView::new(raw, window, cx));
                let task = cx.spawn(async move |this, cx| {
                    while let Some(msg) = rx.next().await {
                        if this
                            .update(cx, |workspace, cx| {
                                workspace.apply_grok_ipc(msg, cx);
                            })
                            .is_err()
                        {
                            break;
                        }
                    }
                });
                self.grok_usage.ipc_tx = Some(tx);
                self.grok_usage._ipc_task = Some(task);
                self.grok_usage.refreshing = true;
                self.grok_usage.error = None;
                self.grok_usage.webview = Some(webview.clone());
                Some(webview)
            }
            Err(err) => {
                self.grok_usage.error = Some(format!("Could not open Grok Usage view: {err}"));
                None
            }
        }
    }

    fn apply_grok_ipc(&mut self, msg: GrokIpcMessage, cx: &mut Context<Self>) {
        match msg {
            GrokIpcMessage::AuthRequired => {
                self.grok_usage.auth_required = true;
                self.grok_usage.refreshing = false;
                self.grok_usage.error = None;
            }
            GrokIpcMessage::Usage {
                used_percent,
                resets_label,
                grok_build_pct,
                total_tokens,
            } => {
                let resets_at = resets_label.as_deref().and_then(parse_reset_date_utc);
                let snapshot = GrokQuotaSnapshot {
                    used_percent,
                    resets_at,
                    resets_label,
                    grok_build_pct,
                    total_tokens,
                    fetched_at: chrono::Utc::now(),
                };
                let limit = snapshot.to_rate_limit();
                self.grok_usage.snapshot = Some(snapshot);
                self.grok_usage.auth_required = false;
                self.grok_usage.refreshing = false;
                self.grok_usage.error = None;
                // Populate `self.limits` for every configured Grok agent so the
                // status bar and usage popover reflect it immediately.
                let grok_indices: Vec<(usize, String)> = self
                    .settings
                    .agents
                    .iter()
                    .enumerate()
                    .filter(|(_, spec)| spec.uses_grok_adapter())
                    .map(|(i, spec)| (i, spec.name.clone()))
                    .collect();
                for (agent_idx, agent_name) in grok_indices {
                    if let Some(store) = &mut self.store {
                        store.note_limits(&agent_name, std::slice::from_ref(&limit));
                    }
                    self.limits
                        .entry(agent_idx)
                        .or_default()
                        .insert(limit.window.clone(), limit.clone());
                }
            }
        }
        cx.notify();
    }

    /// Hide the native Grok Usage child WebView whenever another tab or overlay
    /// is in front of it, matching `observe_prototype_visibility`.
    pub(super) fn observe_grok_usage_visibility(&mut self, cx: &mut Context<Self>) {
        let Some(webview) = &self.grok_usage.webview else {
            return;
        };
        let tab_active = self
            .tabs
            .get(self.active)
            .is_some_and(|tab| tab.kind == TabKind::GrokUsage);
        let covered = self.prefs_open
            || self.prefs_exiting
            || self.popup.is_some()
            || self.launcher.open
            || self.renaming.is_some()
            || self.dashboard.is_some()
            || self.remote.open
            || self.usage_open()
            || self.preview_image.is_some();
        let shown = tab_active && !covered;
        webview.update(cx, |view, _| {
            if shown {
                view.show();
            } else {
                view.hide();
            }
        });
    }

    pub(super) fn grok_usage_tab_view(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = palette(cx);
        let webview = self.ensure_grok_usage_webview(window, cx);
        let status_text = if let Some(snap) = &self.grok_usage.snapshot {
            let mut parts = vec![format!("Weekly: {:.0}% used", snap.used_percent)];
            if let Some(resets) = &snap.resets_label {
                parts.push(resets.clone());
            }
            if let Some(tok) = &snap.total_tokens {
                parts.push(tok.clone());
            }
            parts.join(" · ")
        } else if self.grok_usage.auth_required {
            "Sign in to grok.com to sync weekly quota into Chat++".to_string()
        } else {
            "Loading grok.com/dashboard/usage…".to_string()
        };

        let toolbar = row()
            .h(px(36.))
            .flex_shrink_0()
            .px_3()
            .gap_2()
            .items_center()
            .bg(rgb(colors.chrome))
            .border_b_1()
            .border_color(rgb(colors.border))
            .child(icon(Glyph::Grok).size(px(14.)).text_color(rgb(colors.text)))
            .child(
                div()
                    .text_size(px(crate::theme::scaled_ui(12.)))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(colors.text))
                    .child("Grok Usage"),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(crate::theme::scaled_ui(11.5)))
                    .text_color(rgb(colors.muted))
                    .child(status_text),
            )
            .child(
                Button::new("grok-usage-reload")
                    .label("Reload")
                    .outline()
                    .xsmall()
                    .on_click(cx.listener(|s, _, _, cx| s.refresh_grok_usage(false, cx))),
            );

        let content = if let Some(view) = webview {
            div().flex_1().min_h_0().size_full().child(view).into_any_element()
        } else {
            let err = self
                .grok_usage
                .error
                .clone()
                .unwrap_or_else(|| "Unable to initialize Grok Usage WebView.".into());
            empty(colors, Glyph::Grok, "Grok Usage unavailable", err).into_any_element()
        };

        col()
            .size_full()
            .bg(rgb(colors.background))
            .child(toolbar)
            .child(content)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{
        GrokIpcMessage, GrokQuotaSnapshot, LimitStatus, parse_grok_ipc, parse_reset_date_utc,
    };

    #[test]
    fn parses_grok_dashboard_usage_ipc_and_reset_date() {
        let raw = r#"{
            "kind": "usage",
            "used_percent": 1.0,
            "resets_label": "Resets 6 Jan 2027 (UTC)",
            "grok_build_pct": 1.0,
            "total_tokens": "1.9M tokens"
        }"#;
        let msg = parse_grok_ipc(raw).expect("usage payload should parse");
        assert_eq!(
            msg,
            GrokIpcMessage::Usage {
                used_percent: 1.0,
                resets_label: Some("Resets 6 Jan 2027 (UTC)".into()),
                grok_build_pct: Some(1.0),
                total_tokens: Some("1.9M tokens".into()),
            }
        );

        let ts = parse_reset_date_utc("Resets 6 Jan 2027 (UTC)").expect("date should parse");
        let dt = chrono::DateTime::from_timestamp(ts, 0).unwrap();
        assert_eq!(dt.format("%Y-%m-%d").to_string(), "2027-01-06");

        let snap = GrokQuotaSnapshot {
            used_percent: 87.0,
            resets_at: Some(ts),
            resets_label: Some("Resets 6 Jan 2027 (UTC)".into()),
            grok_build_pct: Some(87.0),
            total_tokens: Some("1.9M tokens".into()),
            fetched_at: chrono::Utc::now(),
        };
        let limit = snap.to_rate_limit();
        assert_eq!(limit.window, "seven_day");
        assert_eq!(limit.status, LimitStatus::Warning);
        assert_eq!(limit.used, Some(87.0));
        assert_eq!(limit.resets_at, Some(ts));
    }

    #[test]
    fn parses_auth_required_ipc() {
        assert_eq!(
            parse_grok_ipc(r#"{"kind":"auth_required","url":"https://accounts.x.ai/sign-in"}"#),
            Some(GrokIpcMessage::AuthRequired)
        );
    }
}
