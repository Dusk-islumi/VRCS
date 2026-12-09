use std::collections::{HashSet, VecDeque};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use crate::mod_ext::db::speakers::SceneMember;
use crate::models::SpeakerIdentity;
use crate::room_context::RoomContextSnapshot;
use crate::vrcx::VrcxIntegration;

pub(crate) const WORLD_AUDIO_SPEAKER_ID: &str = "vrc:world-audio";
pub(crate) const BLACKLISTED_SPEAKER_ID: &str = "vrc:blacklisted";

/// 方案 1 双路门控：记录网络分玩家语音包的最新活跃时间与近期文本，
/// 让并行采集的系统/VRChat 音频自动抑制正在发言的真实玩家，只放行纯世界地图/影片/NPC 声音。
pub(crate) struct PlayerVoiceActivityGate {
    origin: Instant,
    last_active_ms: AtomicU64,
    hold_ms: u64,
    recent_player_texts: Mutex<VecDeque<(Instant, String)>>,
}

impl Default for PlayerVoiceActivityGate {
    fn default() -> Self {
        Self::new(750)
    }
}

impl PlayerVoiceActivityGate {
    pub(crate) fn new(hold_ms: u64) -> Self {
        Self {
            origin: Instant::now(),
            last_active_ms: AtomicU64::new(0),
            hold_ms,
            recent_player_texts: Mutex::new(VecDeque::with_capacity(24)),
        }
    }

    pub(crate) fn mark_active(&self) {
        let elapsed = self.origin.elapsed().as_millis().max(1) as u64;
        self.last_active_ms.store(elapsed, Ordering::Relaxed);
    }

    pub(crate) fn is_suppressed(&self) -> bool {
        let last = self.last_active_ms.load(Ordering::Relaxed);
        if last == 0 {
            return false;
        }
        let now = self.origin.elapsed().as_millis() as u64;
        now.saturating_sub(last) <= self.hold_ms
    }

    pub(crate) fn record_player_text(&self, text: &str) {
        let norm = normalize_gate_text(text);
        if norm.is_empty() {
            return;
        }
        let now = Instant::now();
        let mut queue = self
            .recent_player_texts
            .lock()
            .expect("recent player texts lock");
        while queue
            .front()
            .is_some_and(|(ts, _)| now.saturating_duration_since(*ts) > Duration::from_secs(8))
        {
            queue.pop_front();
        }
        if queue.len() >= 24 {
            queue.pop_front();
        }
        queue.push_back((now, norm));
    }

    pub(crate) fn is_duplicate_of_recent_player(&self, text: &str) -> bool {
        let norm = normalize_gate_text(text);
        if norm.len() < 2 {
            return false;
        }
        let now = Instant::now();
        let mut queue = self
            .recent_player_texts
            .lock()
            .expect("recent player texts lock");
        while queue
            .front()
            .is_some_and(|(ts, _)| now.saturating_duration_since(*ts) > Duration::from_secs(8))
        {
            queue.pop_front();
        }
        queue.iter().any(|(_, prev)| {
            prev == &norm
                || (norm.chars().count() >= 4
                    && (prev.contains(&norm) || norm.contains(prev.as_str())))
        })
    }
}

fn normalize_gate_text(raw: &str) -> String {
    raw.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

pub(crate) fn world_audio_speaker_identity() -> SpeakerIdentity {
    SpeakerIdentity {
        id: WORLD_AUDIO_SPEAKER_ID.to_owned(),
        index: 999,
        display_name: Some("世界音频".into()),
        user_id: None,
    }
}

pub(crate) fn blacklisted_speaker_identity() -> SpeakerIdentity {
    SpeakerIdentity {
        id: BLACKLISTED_SPEAKER_ID.to_owned(),
        index: 998,
        display_name: Some("已屏蔽声纹".into()),
        user_id: None,
    }
}

pub(crate) fn capture_scene_context(
    vrcx: Option<&VrcxIntegration>,
    room: &RoomContextSnapshot,
) -> (Option<String>, Vec<SceneMember>) {
    let vrcx_room = vrcx.and_then(|v| v.room_snapshot());
    let vrcx_world = vrcx_room
        .as_ref()
        .map(|r| r.world_name.trim().to_owned())
        .filter(|w| !w.is_empty());
    let world_name = vrcx_world.or_else(|| room.world_name.clone());

    let mut members: Vec<SceneMember> = Vec::new();
    let mut seen_uids: HashSet<String> = HashSet::new();
    let mut seen_names: HashSet<String> = HashSet::new();

    if let Some(vrcx_room) = vrcx_room {
        for m in vrcx_room.members {
            let name = m.display_name.trim().to_owned();
            if name.is_empty() {
                continue;
            }
            let uid = (!m.user_id.trim().is_empty()).then(|| m.user_id.trim().to_owned());
            if let Some(ref u) = uid {
                seen_uids.insert(u.clone());
            }
            seen_names.insert(name.to_lowercase());
            members.push(SceneMember {
                display_name: name,
                user_id: uid,
                is_self: m.is_self,
                is_friend: m.is_friend,
            });
        }
    }
    for m in &room.members {
        let name = m.display_name.trim();
        if name.is_empty() {
            continue;
        }
        if let Some(ref u) = m.user_id
            && seen_uids.contains(u)
        {
            continue;
        }
        if seen_names.contains(&name.to_lowercase()) {
            continue;
        }
        if let Some(ref u) = m.user_id {
            seen_uids.insert(u.clone());
        }
        seen_names.insert(name.to_lowercase());
        members.push(SceneMember {
            display_name: name.to_owned(),
            user_id: m.user_id.clone(),
            is_self: false,
            is_friend: false,
        });
    }
    (world_name, members)
}

#[cfg(test)]
mod tests {
    use super::PlayerVoiceActivityGate;

    #[test]
    fn player_voice_activity_gate_suppresses_and_dedups_world_track() {
        let gate = PlayerVoiceActivityGate::new(200);
        assert!(!gate.is_suppressed());
        gate.mark_active();
        assert!(gate.is_suppressed());
        gate.record_player_text("Hello, world!");
        assert!(gate.is_duplicate_of_recent_player("hello world"));
        assert!(!gate.is_duplicate_of_recent_player("The movie starts now"));
    }
}
