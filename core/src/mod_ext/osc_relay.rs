//! Backward-compatible re-export shim for unified VRChat output routing rules.
//! Implementation lives in `crate::mod_ext::output_router`.

#[allow(unused_imports)]
pub use crate::mod_ext::output_router::{
    MAX_OSC_HOLD_SECONDS, OscRelaySettings, OscSourceChannel, OscSourceHoldSeconds,
    UnitextRoutingSettings, default_priority_order,
};
#[allow(unused_imports)]
pub(crate) use crate::mod_ext::output_router::{
    ChatboxArbiter, PriorityRankLut, RELAY_TRANSLATION_TIMEOUT, VOICEPRINT_GRACE,
    apply_relay_prefix, classify_osc_channel, is_identified_vrc_or_named_player,
    is_world_audio_speaker, needs_voiceprint_grace, relay_allows_source_speaker,
    should_enqueue_relay_subtitle, unitext_allows_source_speaker,
};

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
            allowed_profile_ids: vec![" p1 ".into(), "".into(), "p1".into(), "p2".into()],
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

    #[test]
    fn sanitized_normalizes_priority_order_and_clamps_hold_seconds() {
        use super::{MAX_OSC_HOLD_SECONDS, OscSourceChannel, OscSourceHoldSeconds};
        let raw = OscRelaySettings {
            allow_when_muted: false,
            priority_order: vec![
                OscSourceChannel::World,
                OscSourceChannel::World,
                OscSourceChannel::Microphone,
            ],
            hold_seconds: OscSourceHoldSeconds {
                manual: 99,
                osc_inbound: 12,
                microphone: 4,
                world: 0,
                player: 45,
            },
            ..OscRelaySettings::default()
        };
        let clean = raw.sanitized();
        assert!(clean.allow_when_muted);
        assert_eq!(
            clean.priority_order,
            vec![
                OscSourceChannel::World,
                OscSourceChannel::Microphone,
                OscSourceChannel::Manual,
                OscSourceChannel::OscInbound,
                OscSourceChannel::Player,
            ]
        );
        assert_eq!(clean.hold_seconds.manual, MAX_OSC_HOLD_SECONDS);
        assert_eq!(clean.hold_seconds.osc_inbound, 12);
        assert_eq!(clean.hold_seconds.microphone, 4);
        assert_eq!(clean.hold_seconds.world, 0);
        assert_eq!(clean.hold_seconds.player, MAX_OSC_HOLD_SECONDS);
    }

    #[tokio::test]
    async fn mute_sync_blocks_own_mic_only_and_allows_relay_even_if_legacy_flag_false() {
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
            include_player_voices: true,
            translation_only: true,
            skip_untranslated_relay: true,
            allow_when_muted: false,
            ..OscRelaySettings::default()
        });

        // Own mic must be blocked when VRChat is muted.
        dispatcher.publish_subtitle(
            Subtitle {
                id: Some(300),
                conversation_id: None,
                text: "My muted mic".into(),
                language: Some("en".into()),
                started_at: None,
                ended_at: None,
                source: "microphone".into(),
                speaker: None,
                created_at: "2026-03-19T12:00:00Z".into(),
                translations: Vec::new(),
            },
            false,
        );
        // Untranslated native teammate should be skipped when skip_untranslated_relay = true.
        dispatcher.publish_subtitle(
            Subtitle {
                id: Some(301),
                conversation_id: None,
                text: "咱们走吧".into(),
                language: Some("zh-Hans".into()),
                started_at: None,
                ended_at: None,
                source: "speaker".into(),
                speaker: Some(SpeakerIdentity {
                    id: "vrc:teammate".into(),
                    index: 1,
                    display_name: Some("小明".into()),
                    user_id: Some("usr_1".into()),
                }),
                created_at: "2026-03-19T12:00:00Z".into(),
                translations: Vec::new(),
            },
            false,
        );
        // Foreign teammate with translation must still go through while self mic is muted.
        dispatcher.publish_subtitle(
            Subtitle {
                id: Some(302),
                conversation_id: None,
                text: "Let's go".into(),
                language: Some("en".into()),
                started_at: None,
                ended_at: None,
                source: "speaker".into(),
                speaker: Some(SpeakerIdentity {
                    id: "vrc:alice".into(),
                    index: 2,
                    display_name: Some("Alice".into()),
                    user_id: Some("usr_2".into()),
                }),
                created_at: "2026-03-19T12:00:00Z".into(),
                translations: Vec::new(),
            },
            true,
        );
        dispatcher.translation_completed(
            302,
            SubtitleTranslation {
                text: "我们走吧".into(),
                source_language: Some("en".into()),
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
                .expect("foreign player relay should pass while muted")
                .unwrap();
        let (_, packet) = rosc::decoder::decode_udp(&buffer[..length]).unwrap();
        let OscPacket::Message(message) = packet else {
            panic!("expected OSC message")
        };
        assert_eq!(message.args[0], OscType::String("[Alice] 我们走吧".into()));
    }
}
