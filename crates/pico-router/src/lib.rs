use pico_core::routing::{
    match_emergency_privacy_command, DeterministicBypassFlags, DeterministicCommandKind,
    DeterministicIntentRouter, DeterministicRouteMatch, ExecutionPath, MediaAction, RoutePriority,
    RouteTrace, RoutingContext, ScrollDirection, SteeringAction,
};
use serde::{Deserialize, Serialize};
use std::time::Instant;
use tracing::info;

/// Privacy-redacted decision trace emitted by the deterministic router.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecisionTrace {
    pub priority: RoutePriority,
    pub path: ExecutionPath,
    pub bypass: DeterministicBypassFlags,
    pub command_kind: String,
    pub requires_confirmation: bool,
    pub latency_us: u64,
    pub redacted_summary: String,
}

impl DecisionTrace {
    pub fn to_route_trace(&self) -> RouteTrace {
        RouteTrace {
            priority: self.priority,
            path: self.path,
            bypass: self.bypass,
            provider_id: Some("pico-deterministic-router".to_string()),
            latency_ms: self.latency_us / 1000,
            summary: self.redacted_summary.clone(),
        }
    }
}

/// Complete output of deterministic routing with observability trace.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RouterDecision {
    pub matched: DeterministicRouteMatch,
    pub trace: DecisionTrace,
}

/// Priority 1–3 deterministic intent router.
///
/// Resolves emergency privacy overrides and predictable desktop commands
/// without invoking LLM inference, embeddings, tool-index scans, or TTS init.
#[derive(Debug, Clone)]
pub struct PicoDeterministicRouter {
    confirm_window_close: bool,
}

impl Default for PicoDeterministicRouter {
    fn default() -> Self {
        Self::new(true)
    }
}

impl PicoDeterministicRouter {
    pub fn new(confirm_window_close: bool) -> Self {
        Self {
            confirm_window_close,
        }
    }

    /// Routes `transcript` through Priorities 1–3 and emits a redacted `DecisionTrace`.
    pub fn route_with_trace(
        &self,
        transcript: &str,
        context: &RoutingContext,
    ) -> Option<RouterDecision> {
        let start = Instant::now();
        let matched = self.route(transcript, context)?;
        let latency_us = start.elapsed().as_micros() as u64;
        let command_kind = command_label(&matched.command);
        let redacted_summary = redacted_summary(&matched.command, matched.priority);

        info!(
            priority = matched.priority.rank(),
            command = command_kind,
            latency_us,
            bypass_llm = matched.bypass.bypass_llm_inference,
            "Deterministic route matched"
        );

        let trace = DecisionTrace {
            priority: matched.priority,
            path: matched.priority.execution_path(),
            bypass: matched.bypass,
            command_kind: command_kind.to_string(),
            requires_confirmation: matched.requires_confirmation,
            latency_us,
            redacted_summary,
        };

        Some(RouterDecision { matched, trace })
    }
}

impl DeterministicIntentRouter for PicoDeterministicRouter {
    fn route(&self, transcript: &str, context: &RoutingContext) -> Option<DeterministicRouteMatch> {
        // Priority 1: Emergency privacy and safety overrides preempt everything.
        if let Some(emergency) = match_emergency_privacy_command(transcript) {
            return Some(emergency);
        }

        let raw_trimmed = transcript.trim();
        if raw_trimmed.is_empty() {
            return None;
        }

        // Preserve exact casing, punctuation, Unicode, and newlines for `type <text>`.
        if let Some(text) =
            extract_prefix_preserving_payload(raw_trimmed, &["type ", "type:\n", "type:"])
        {
            if !text.is_empty() {
                let priority = if context.has_focused_editable {
                    RoutePriority::ContextualDeterministic
                } else {
                    RoutePriority::ExactDeterministic
                };
                return Some(DeterministicRouteMatch {
                    priority,
                    command: DeterministicCommandKind::TypeText { text },
                    bypass: DeterministicBypassFlags::full_bypass(),
                    requires_confirmation: false,
                });
            }
        }

        let normalized = normalize_command(raw_trimmed);

        // Priority 2: Exact deterministic editing, window, navigation, and media commands.
        if let Some(exact) = match_exact_command(&normalized, self.confirm_window_close) {
            return Some(exact);
        }

        // Priority 3: Contextual deterministic commands (prefix/parameterized or context-aware).
        match_contextual_command(raw_trimmed, &normalized, context)
    }
}

fn normalize_command(raw: &str) -> String {
    raw.trim()
        .trim_end_matches(['.', '!', '?'])
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn extract_prefix_preserving_payload(raw: &str, prefixes: &[&str]) -> Option<String> {
    let lower_chars: Vec<char> = raw.chars().collect();
    for prefix in prefixes {
        let p_len = prefix.chars().count();
        if lower_chars.len() >= p_len {
            let head: String = lower_chars[..p_len].iter().collect();
            if head.eq_ignore_ascii_case(prefix) {
                let rest: String = lower_chars[p_len..].iter().collect();
                let cleaned = if prefix.ends_with(' ') {
                    rest
                } else {
                    rest.trim_start_matches(' ').to_string()
                };
                return Some(cleaned);
            }
        }
    }
    None
}

fn match_exact_command(
    normalized: &str,
    confirm_window_close: bool,
) -> Option<DeterministicRouteMatch> {
    let (command, requires_confirmation) = match normalized {
        "copy" | "copy this" | "copy selection" => (DeterministicCommandKind::CopySelection, false),
        "cut" | "cut this" | "cut selection" => (DeterministicCommandKind::CutSelection, false),
        "paste" | "paste here" | "paste this" => (DeterministicCommandKind::PasteClipboard, false),
        "select all" => (DeterministicCommandKind::SelectAll, false),
        "undo" => (DeterministicCommandKind::Undo, false),
        "send it" | "enter" | "press enter" | "submit" => {
            (DeterministicCommandKind::SendEnter, false)
        }
        "new line" | "next line" => (DeterministicCommandKind::NewLine, false),
        "pause workflow" | "pause agent" => (
            DeterministicCommandKind::SteeringControl {
                action: SteeringAction::Pause,
            },
            false,
        ),
        "resume workflow" | "resume agent" => (
            DeterministicCommandKind::SteeringControl {
                action: SteeringAction::Resume,
            },
            false,
        ),
        "skip that" | "skip step" | "skip that step" => (
            DeterministicCommandKind::SteeringControl {
                action: SteeringAction::SkipStep,
            },
            false,
        ),
        "abort workflow" | "abort agent" | "cancel workflow" => (
            DeterministicCommandKind::SteeringControl {
                action: SteeringAction::AbortWorkflow,
            },
            false,
        ),
        "minimize" | "minimize window" | "minimize this window" | "minimise this window" => {
            (DeterministicCommandKind::MinimizeActiveWindow, false)
        }
        "maximize" | "maximize window" | "maximize this window" | "maximise this window" => {
            (DeterministicCommandKind::MaximizeActiveWindow, false)
        }
        "restore" | "restore window" | "restore this window" | "unmaximize window" => {
            (DeterministicCommandKind::RestoreActiveWindow, false)
        }
        "close window" | "close this window" => (
            DeterministicCommandKind::CloseActiveWindow,
            confirm_window_close,
        ),
        "open settings" | "settings" | "pico settings" => {
            (DeterministicCommandKind::OpenSettings, false)
        }
        "scroll down" => (
            DeterministicCommandKind::Scroll {
                direction: ScrollDirection::Down,
                lines: 5,
            },
            false,
        ),
        "scroll up" => (
            DeterministicCommandKind::Scroll {
                direction: ScrollDirection::Up,
                lines: 5,
            },
            false,
        ),
        "scroll left" => (
            DeterministicCommandKind::Scroll {
                direction: ScrollDirection::Left,
                lines: 5,
            },
            false,
        ),
        "scroll right" => (
            DeterministicCommandKind::Scroll {
                direction: ScrollDirection::Right,
                lines: 5,
            },
            false,
        ),
        "volume up" | "increase volume" | "turn up volume" => (
            DeterministicCommandKind::MediaControl {
                action: MediaAction::VolumeUp,
            },
            false,
        ),
        "volume down" | "decrease volume" | "turn down volume" => (
            DeterministicCommandKind::MediaControl {
                action: MediaAction::VolumeDown,
            },
            false,
        ),
        "mute volume" | "mute audio" | "unmute audio" => (
            DeterministicCommandKind::MediaControl {
                action: MediaAction::MuteToggle,
            },
            false,
        ),
        "play" | "pause" | "play pause" | "resume playback" | "pause playback" => (
            DeterministicCommandKind::MediaControl {
                action: MediaAction::PlayPause,
            },
            false,
        ),
        "next track" | "next song" | "skip track" => (
            DeterministicCommandKind::MediaControl {
                action: MediaAction::Next,
            },
            false,
        ),
        "previous track" | "previous song" | "prev track" => (
            DeterministicCommandKind::MediaControl {
                action: MediaAction::Previous,
            },
            false,
        ),
        "brightness up" | "increase brightness" => (
            DeterministicCommandKind::Custom {
                action_id: "display.brightness_up".to_string(),
                arguments: serde_json::json!({ "delta": 10 }),
            },
            false,
        ),
        "brightness down" | "decrease brightness" => (
            DeterministicCommandKind::Custom {
                action_id: "display.brightness_down".to_string(),
                arguments: serde_json::json!({ "delta": -10 }),
            },
            false,
        ),
        "summarize this page" | "summarise this page" | "summarize page" | "summarise page" => (
            DeterministicCommandKind::Custom {
                action_id: "browser.extract_page_content".to_string(),
                arguments: serde_json::json!({ "intent": "summarize" }),
            },
            false,
        ),
        _ => return None,
    };

    Some(DeterministicRouteMatch {
        priority: RoutePriority::ExactDeterministic,
        command,
        bypass: DeterministicBypassFlags::full_bypass(),
        requires_confirmation,
    })
}

fn match_contextual_command(
    raw_trimmed: &str,
    normalized: &str,
    context: &RoutingContext,
) -> Option<DeterministicRouteMatch> {
    if let Some(query) = extract_prefix_preserving_payload(
        raw_trimmed,
        &[
            "search on this page for ",
            "find on this page ",
            "search page for ",
        ],
    ) {
        let query = query.trim_end_matches(['.', '!', '?']).trim().to_string();
        if !query.is_empty() {
            return Some(DeterministicRouteMatch {
                priority: RoutePriority::ContextualDeterministic,
                command: DeterministicCommandKind::SearchCurrentPage { query },
                bypass: DeterministicBypassFlags::full_bypass(),
                requires_confirmation: false,
            });
        }
    }

    for prefix in ["switch to ", "go to ", "focus ", "activate "] {
        if let Some(target) = normalized.strip_prefix(prefix) {
            let target = target.trim();
            if !target.is_empty() {
                return Some(DeterministicRouteMatch {
                    priority: RoutePriority::ContextualDeterministic,
                    command: DeterministicCommandKind::SwitchApplication {
                        target: normalize_app_alias(target),
                    },
                    bypass: DeterministicBypassFlags::full_bypass(),
                    requires_confirmation: false,
                });
            }
        }
    }

    for prefix in ["open ", "launch ", "start "] {
        if let Some(target) = normalized.strip_prefix(prefix) {
            let target = target.trim();
            if !target.is_empty() && target != "settings" {
                return Some(DeterministicRouteMatch {
                    priority: RoutePriority::ContextualDeterministic,
                    command: DeterministicCommandKind::LaunchApplication {
                        target: normalize_app_alias(target),
                    },
                    bypass: DeterministicBypassFlags::full_bypass(),
                    requires_confirmation: false,
                });
            }
        }
    }

    // Contextual selection copy when user simply says "this" is not guessed; only explicit edit verbs.
    if normalized == "copy selection" && context.has_selection {
        return Some(DeterministicRouteMatch {
            priority: RoutePriority::ContextualDeterministic,
            command: DeterministicCommandKind::CopySelection,
            bypass: DeterministicBypassFlags::full_bypass(),
            requires_confirmation: false,
        });
    }

    None
}

/// Maps spoken multi-agent and desktop app aliases to canonical executable/app identifiers.
pub fn normalize_app_alias(target: &str) -> String {
    match target.trim().to_lowercase().as_str() {
        "open code" | "opencode" => "opencode",
        "claude code" | "claude-code" => "claude-code",
        "vs code" | "vscode" | "visual studio code" => "code",
        "apple notes" | "notes" => "notes",
        "codex" => "codex",
        "cursor" => "cursor",
        "slack" => "slack",
        "perplexity" => "perplexity",
        other => return other.to_string(),
    }
    .to_string()
}

fn command_label(cmd: &DeterministicCommandKind) -> &'static str {
    match cmd {
        DeterministicCommandKind::EmergencyMuteMicrophone => "emergency.mute_microphone",
        DeterministicCommandKind::EmergencyStopListening => "emergency.stop_listening",
        DeterministicCommandKind::TypeText { .. } => "edit.type_text",
        DeterministicCommandKind::SendEnter => "edit.send_enter",
        DeterministicCommandKind::NewLine => "edit.new_line",
        DeterministicCommandKind::SearchCurrentPage { .. } => "browser.search_page",
        DeterministicCommandKind::CopySelection => "edit.copy",
        DeterministicCommandKind::PasteClipboard => "edit.paste",
        DeterministicCommandKind::CutSelection => "edit.cut",
        DeterministicCommandKind::SelectAll => "edit.select_all",
        DeterministicCommandKind::Undo => "edit.undo",
        DeterministicCommandKind::SwitchApplication { .. } => "window.switch_app",
        DeterministicCommandKind::MinimizeActiveWindow => "window.minimize",
        DeterministicCommandKind::MaximizeActiveWindow => "window.maximize",
        DeterministicCommandKind::RestoreActiveWindow => "window.restore",
        DeterministicCommandKind::CloseActiveWindow => "window.close",
        DeterministicCommandKind::Scroll { .. } => "nav.scroll",
        DeterministicCommandKind::OpenSettings => "app.open_settings",
        DeterministicCommandKind::LaunchApplication { .. } => "app.launch",
        DeterministicCommandKind::MediaControl { .. } => "media.control",
        DeterministicCommandKind::SteeringControl { .. } => "workflow.steering",
        DeterministicCommandKind::Custom { .. } => "custom.deterministic",
    }
}

fn redacted_summary(cmd: &DeterministicCommandKind, priority: RoutePriority) -> String {
    match cmd {
        DeterministicCommandKind::TypeText { text } => format!(
            "priority={} route=edit.type_text payload_chars=[REDACTED:{}]",
            priority.rank(),
            text.chars().count()
        ),
        DeterministicCommandKind::SearchCurrentPage { query } => format!(
            "priority={} route=browser.search_page query_chars=[REDACTED:{}]",
            priority.rank(),
            query.chars().count()
        ),
        _ => format!("priority={} route={}", priority.rank(), command_label(cmd)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emergency_privacy_overrides_preempt_and_bypass_all_ai() {
        let router = PicoDeterministicRouter::default();
        let ctx = RoutingContext::default();

        for phrase in ["mute microphone", "Mute Mic!", "stop listening."] {
            let dec = router.route_with_trace(phrase, &ctx).unwrap();
            assert_eq!(
                dec.matched.priority,
                RoutePriority::EmergencyPrivacyOverride
            );
            assert_eq!(dec.matched.bypass, DeterministicBypassFlags::full_bypass());
            assert_eq!(dec.trace.path, ExecutionPath::EmergencyPrivacy);
        }
    }

    #[test]
    fn type_command_preserves_unicode_multiline_punctuation_and_redacts_trace() {
        let router = PicoDeterministicRouter::default();
        let ctx = RoutingContext {
            has_focused_editable: true,
            ..Default::default()
        };
        let input = "type Hello, 世界!\nLine 2: 100% ✅";
        let dec = router.route_with_trace(input, &ctx).unwrap();
        assert_eq!(dec.matched.priority, RoutePriority::ContextualDeterministic);
        assert_eq!(
            dec.matched.command,
            DeterministicCommandKind::TypeText {
                text: "Hello, 世界!\nLine 2: 100% ✅".to_string()
            }
        );
        assert!(!dec.trace.redacted_summary.contains("世界"));
        assert!(!dec.trace.redacted_summary.contains("Hello"));
        assert!(dec.trace.redacted_summary.contains("REDACTED"));
    }

    #[test]
    fn deterministic_desktop_window_and_browser_commands_route_correctly() {
        let router = PicoDeterministicRouter::default();
        let ctx = RoutingContext::default();

        let sw = router.route_with_trace("Switch to Firefox", &ctx).unwrap();
        assert_eq!(
            sw.matched.command,
            DeterministicCommandKind::SwitchApplication {
                target: "firefox".to_string()
            }
        );

        let close = router.route_with_trace("close this window", &ctx).unwrap();
        assert_eq!(
            close.matched.command,
            DeterministicCommandKind::CloseActiveWindow
        );
        assert!(close.matched.requires_confirmation);

        let search = router
            .route_with_trace("Search on this page for OAuth2 PKCE", &ctx)
            .unwrap();
        assert_eq!(
            search.matched.command,
            DeterministicCommandKind::SearchCurrentPage {
                query: "OAuth2 PKCE".to_string()
            }
        );
        assert!(!search.trace.redacted_summary.contains("PKCE"));

        let vol = router.route_with_trace("volume up", &ctx).unwrap();
        assert_eq!(
            vol.matched.command,
            DeterministicCommandKind::MediaControl {
                action: MediaAction::VolumeUp
            }
        );
    }

    #[test]
    fn open_ended_requests_fall_through_to_decision_model() {
        let router = PicoDeterministicRouter::default();
        let ctx = RoutingContext::default();
        assert!(router
            .route_with_trace(
                "find all quarterly invoices and email them to finance",
                &ctx
            )
            .is_none());
    }

    #[test]
    fn infina_loop_and_multi_agent_aliases_route_deterministically() {
        let router = PicoDeterministicRouter::default();
        let ctx = RoutingContext::default();

        for phrase in ["send it", "enter", "press enter", "submit"] {
            let dec = router.route_with_trace(phrase, &ctx).unwrap();
            assert_eq!(dec.matched.command, DeterministicCommandKind::SendEnter);
            assert_eq!(dec.trace.command_kind, "edit.send_enter");
        }
        for phrase in ["new line", "next line"] {
            let dec = router.route_with_trace(phrase, &ctx).unwrap();
            assert_eq!(dec.matched.command, DeterministicCommandKind::NewLine);
            assert_eq!(dec.trace.command_kind, "edit.new_line");
        }

        let cases = [
            ("go to open code", "opencode"),
            ("switch to claude code", "claude-code"),
            ("focus vs code", "code"),
            ("go to apple notes", "notes"),
            ("switch to cursor", "cursor"),
            ("focus slack", "slack"),
            ("go to perplexity", "perplexity"),
            ("switch to codex", "codex"),
        ];
        for (phrase, expected) in cases {
            let dec = router.route_with_trace(phrase, &ctx).unwrap();
            assert_eq!(
                dec.matched.command,
                DeterministicCommandKind::SwitchApplication {
                    target: expected.to_string(),
                }
            );
        }

        let launch = router.route_with_trace("open vs code", &ctx).unwrap();
        assert_eq!(
            launch.matched.command,
            DeterministicCommandKind::LaunchApplication {
                target: "code".to_string(),
            }
        );
    }

    #[test]
    fn skydive_steering_controls_route_deterministically() {
        let router = PicoDeterministicRouter::default();
        let ctx = RoutingContext::default();

        let cases = [
            ("pause workflow", SteeringAction::Pause),
            ("pause agent", SteeringAction::Pause),
            ("resume workflow", SteeringAction::Resume),
            ("resume agent", SteeringAction::Resume),
            ("skip that", SteeringAction::SkipStep),
            ("skip step", SteeringAction::SkipStep),
            ("skip that step", SteeringAction::SkipStep),
            ("abort workflow", SteeringAction::AbortWorkflow),
            ("abort agent", SteeringAction::AbortWorkflow),
            ("cancel workflow", SteeringAction::AbortWorkflow),
        ];
        for (phrase, expected_action) in cases {
            let dec = router.route_with_trace(phrase, &ctx).unwrap();
            assert_eq!(
                dec.matched.command,
                DeterministicCommandKind::SteeringControl {
                    action: expected_action,
                }
            );
            assert_eq!(dec.trace.command_kind, "workflow.steering");
        }
    }
}
