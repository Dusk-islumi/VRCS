use std::collections::HashSet;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::mod_ext::pipeline::WORLD_AUDIO_SPEAKER_ID;
use crate::models::SpeakerIdentity;

pub(crate) const VOICEPRINT_GRACE: Duration = Duration::from_millis(320);

fn default_true() -> bool {
    true
}

fn default_world_prefix() -> String {
    "[世界]".into()
}

/// 将世界音频 / 游戏字幕 OCR / 指定他人语音转发到 VRChat OSC Chatbox 的同传规则。
/// 持久化保存在 SQLite `osc_relay_settings` 表中，不改动 `AppConfig` schema 契约。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct OscRelaySettings {
    pub enabled: bool,
    #[serde(default = "default_true")]
    pub include_game_ocr: bool,
    #[serde(default = "default_true")]
    pub include_world_audio: bool,
    pub include_player_voices: bool,
    #[serde(default = "default_true")]
    pub filter_vrc_players_by_voiceprint: bool,
    #[serde(default = "default_true")]
    pub dual_world_audio_enabled: bool,
    #[serde(default = "default_true")]
    pub translation_only: bool,
    #[serde(default = "default_true")]
    pub allow_when_muted: bool,
    #[serde(default = "default_world_prefix")]
    pub world_prefix: String,
    #[serde(default)]
    pub allowed_profile_ids: Vec<String>,
}

impl Default for OscRelaySettings {
    fn default() -> Self {
        Self {
            enabled: false,
            include_game_ocr: true,
            include_world_audio: true,
            include_player_voices: false,
            filter_vrc_players_by_voiceprint: true,
            dual_world_audio_enabled: true,
            translation_only: true,
            allow_when_muted: true,
            world_prefix: default_world_prefix(),
            allowed_profile_ids: Vec::new(),
        }
    }
}

impl OscRelaySettings {
    pub fn sanitized(&self) -> Self {
        let mut seen = HashSet::new();
        let allowed_profile_ids = self
            .allowed_profile_ids
            .iter()
            .map(|id| id.trim())
            .filter(|id| !id.is_empty() && seen.insert((*id).to_owned()))
            .take(64)
            .map(str::to_owned)
            .collect();
        let world_prefix = self
            .world_prefix
            .trim()
            .chars()
            .filter(|ch| !ch.is_control())
            .take(20)
            .collect();
        Self {
            enabled: self.enabled,
            include_game_ocr: self.include_game_ocr,
            include_world_audio: self.include_world_audio,
            include_player_voices: self.include_player_voices,
            filter_vrc_players_by_voiceprint: self.filter_vrc_players_by_voiceprint,
            dual_world_audio_enabled: self.dual_world_audio_enabled,
            translation_only: self.translation_only,
            allow_when_muted: self.allow_when_muted,
            world_prefix,
            allowed_profile_ids,
        }
    }
}

pub(crate) fn is_world_audio_speaker(speaker: Option<&SpeakerIdentity>) -> bool {
    speaker.is_some_and(|s| s.id == WORLD_AUDIO_SPEAKER_ID)
}

fn is_auto_speaker_name(name: &str) -> bool {
    let trimmed = name.trim();
    trimmed.starts_with("发言人 #") || trimmed.starts_with("Speaker #")
}

pub(crate) fn is_identified_vrc_or_named_player(speaker: &SpeakerIdentity) -> bool {
    if speaker.id == WORLD_AUDIO_SPEAKER_ID {
        return false;
    }
    if speaker
        .user_id
        .as_deref()
        .is_some_and(|uid| !uid.trim().is_empty())
    {
        return true;
    }
    if speaker.id.starts_with("vrc:")
        || speaker.id.starts_with("player:")
        || speaker.id.starts_with("track:")
    {
        return true;
    }
    if let Some(name) = speaker
        .display_name
        .as_deref()
        .map(str::trim)
        .filter(|n| !n.is_empty())
    {
        let lower = name.to_lowercase();
        if lower.contains("世界")
            || lower.contains("旁白")
            || lower.contains("world")
            || lower.contains("npc")
            || lower.contains("bgm")
        {
            return false;
        }
        if !is_auto_speaker_name(name) {
            return true;
        }
    }
    false
}

pub(crate) fn should_enqueue_relay_subtitle(
    osc_enabled: bool,
    send_gate_open: bool,
    source: &str,
    speaker: Option<&SpeakerIdentity>,
    relay: &OscRelaySettings,
) -> bool {
    if !matches!(source, "game_ocr" | "speaker") {
        return false;
    }
    if !osc_enabled || !relay.enabled {
        return false;
    }
    if !send_gate_open && !relay.allow_when_muted {
        return false;
    }
    if source == "game_ocr" && !relay.include_game_ocr {
        return false;
    }
    if source == "speaker" {
        if is_world_audio_speaker(speaker) {
            if !relay.include_world_audio {
                return false;
            }
        } else if !relay.include_world_audio
            && !relay.include_player_voices
            && relay.allowed_profile_ids.is_empty()
        {
            return false;
        }
    }
    true
}

pub(crate) fn needs_voiceprint_grace(
    is_relay: bool,
    source: &str,
    speaker: Option<&SpeakerIdentity>,
    relay: &OscRelaySettings,
) -> bool {
    is_relay
        && source == "speaker"
        && speaker.is_none()
        && (relay.filter_vrc_players_by_voiceprint || !relay.allowed_profile_ids.is_empty())
}

pub(crate) fn relay_allows_source_speaker(
    source: &str,
    speaker: Option<&SpeakerIdentity>,
    relay: &OscRelaySettings,
) -> bool {
    if !relay.enabled {
        return false;
    }
    match source {
        "game_ocr" => relay.include_game_ocr,
        "speaker" => {
            if is_world_audio_speaker(speaker) {
                return relay.include_world_audio;
            }
            if !relay.allowed_profile_ids.is_empty() {
                return speaker.is_some_and(|s| relay.allowed_profile_ids.contains(&s.id));
            }
            if speaker.is_some_and(is_identified_vrc_or_named_player) {
                if relay.include_player_voices {
                    true
                } else if relay.filter_vrc_players_by_voiceprint {
                    false
                } else {
                    relay.include_world_audio
                }
            } else {
                relay.include_world_audio || relay.include_player_voices
            }
        }
        _ => false,
    }
}

pub(crate) fn apply_relay_prefix(
    source: &str,
    speaker: Option<&SpeakerIdentity>,
    preview_text: String,
    preview_truncated: bool,
    relay: &OscRelaySettings,
) -> (String, bool) {
    let prefix = if source == "game_ocr"
        || is_world_audio_speaker(speaker)
        || !speaker.is_some_and(is_identified_vrc_or_named_player)
    {
        relay.world_prefix.trim().to_owned()
    } else if let Some(name) = speaker
        .and_then(|s| s.display_name.as_deref())
        .map(str::trim)
        .filter(|n| !n.is_empty())
    {
        format!("[{}]", name.chars().take(16).collect::<String>())
    } else {
        String::new()
    };
    if prefix.is_empty() || preview_text.is_empty() {
        return (preview_text, preview_truncated);
    }
    let combined = format!("{prefix} {preview_text}");
    let limit = crate::chatbox::CHATBOX_LIMIT;
    if combined.chars().count() <= limit {
        return (combined, preview_truncated);
    }
    let prefix_chars = prefix.chars().count();
    let budget = limit.saturating_sub(prefix_chars + 1);
    if budget <= 1 {
        let clipped: String = combined.chars().take(limit).collect();
        return (clipped, true);
    }
    let body: String = preview_text.chars().take(budget - 1).collect();
    (format!("{prefix} {body}…"), true)
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;
    use std::time::Duration;

    use rosc::{OscPacket, OscType};
    use tokio::net::UdpSocket;

    use crate::config::OscConfig;
    use crate::models::{SpeakerIdentity, Subtitle, SubtitleTranslation};
    use crate::osc::OscChatboxDispatcher;

    use super::{
        OscRelaySettings, apply_relay_prefix, is_identified_vrc_or_named_player,
        relay_allows_source_speaker,
    };

    #[test]
    fn sanitized_dedups_profiles_and_strips_control_chars_from_prefix() {
        let raw = OscRelaySettings {
            world_prefix: "  [世界]\n\t12345678901234567890  ".into(),
            allowed_profile_ids: vec![
                " p1 ".into(),
                "".into(),
                "p1".into(),
                "p2".into(),
            ],
            ..OscRelaySettings::default()
        };
        let clean = raw.sanitized();
        assert_eq!(clean.allowed_profile_ids, vec!["p1", "p2"]);
        assert!(!clean.world_prefix.chars().any(char::is_control));
        assert!(clean.world_prefix.chars().count() <= 20);
    }

    #[test]
    fn relay_rules_and_prefix_formatting_respect_world_npc_and_named_speakers() {
        let relay = OscRelaySettings {
            enabled: true,
            include_world_audio: true,
            include_player_voices: false,
            filter_vrc_players_by_voiceprint: true,
            world_prefix: "[世界]".into(),
            ..OscRelaySettings::default()
        };
        let npc = SpeakerIdentity {
            id: "auto-1".into(),
            index: 1,
            display_name: Some("NPC Guard".into()),
            user_id: None,
        };
        let named_player = SpeakerIdentity {
            id: "prof-alice".into(),
            index: 2,
            display_name: Some("Alice".into()),
            user_id: None,
        };
        assert!(!is_identified_vrc_or_named_player(&npc));
        assert!(is_identified_vrc_or_named_player(&named_player));
        assert!(relay_allows_source_speaker("speaker", Some(&npc), &relay));
        assert!(!relay_allows_source_speaker(
            "speaker",
            Some(&named_player),
            &relay
        ));

        let (world_text, world_trunc) =
            apply_relay_prefix("game_ocr", None, "欢迎".into(), false, &relay);
        assert_eq!(world_text, "[世界] 欢迎");
        assert!(!world_trunc);

        let (named_text, _) =
            apply_relay_prefix("speaker", Some(&named_player), "你好".into(), false, &relay);
        assert_eq!(named_text, "[Alice] 你好");

        let long_body = "a".repeat(crate::chatbox::CHATBOX_LIMIT + 10);
        let (clipped, clipped_flag) =
            apply_relay_prefix("game_ocr", None, long_body, false, &relay);
        assert!(clipped_flag);
        assert!(clipped.chars().count() <= crate::chatbox::CHATBOX_LIMIT);
        assert!(clipped.ends_with('…'));
    }

    #[tokio::test]
    async fn osc_relay_sends_game_ocr_and_world_audio_even_when_muted() {
        let receiver = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let dispatcher = OscChatboxDispatcher::new(OscConfig {
            enabled: true,
            port: receiver.local_addr().unwrap().port(),
            mute_sync_enabled: true,
            preserve_original_text: true,
            translation_strategy: "preferred_only".into(),
            ..OscConfig::default()
        });
        dispatcher.update_mute_status(Some(true));
        dispatcher.update_relay(OscRelaySettings {
            enabled: true,
            include_game_ocr: true,
            include_world_audio: true,
            translation_only: true,
            allow_when_muted: true,
            world_prefix: "[世界]".into(),
            ..OscRelaySettings::default()
        });

        dispatcher.publish_subtitle(
            Subtitle {
                id: Some(201),
                conversation_id: None,
                text: "Welcome to the cinema".into(),
                language: Some("en".into()),
                started_at: None,
                ended_at: None,
                source: "game_ocr".into(),
                speaker: None,
                created_at: "2026-03-19T12:00:00Z".into(),
                translations: Vec::new(),
            },
            true,
        );
        dispatcher.translation_completed(
            201,
            SubtitleTranslation {
                text: "欢迎来到影院".into(),
                source_language: None,
                target_language: "zh-Hans".into(),
                provider: "openai".into(),
                model: Some("gpt-5.4-nano".into()),
                created_at: "2026-03-19T12:00:01Z".into(),
                source_group: None,
            },
            true,
        );

        let mut buffer = [0u8; 512];
        let (length, _) =
            tokio::time::timeout(Duration::from_secs(2), receiver.recv_from(&mut buffer))
                .await
                .expect("game_ocr relay should send even when self mic is muted")
                .unwrap();
        let (_, packet) = rosc::decoder::decode_udp(&buffer[..length]).unwrap();
        let OscPacket::Message(message) = packet else {
            panic!("expected OSC message")
        };
        assert_eq!(
            message.args[0],
            OscType::String("[世界] 欢迎来到影院".into())
        );
    }
}
