//! VRChat instance location parsing, room type classification, session title formatting,
//! and unified current-room detection across VRCX-0 and VRChat output logs.

use crate::vrchat_log::VrchatLog;
use crate::vrcx::VrcxIntegration;

pub(crate) const MAX_WORLD_SESSION_TITLE_CHARS: usize = 64;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ParsedVrchatLocation {
    pub(crate) instance_key: Option<String>,
    pub(crate) room_type: Option<&'static str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DetectedVrchatRoom {
    pub(crate) world_name: Option<String>,
    pub(crate) location: Option<String>,
    pub(crate) instance_key: Option<String>,
    pub(crate) room_type: Option<&'static str>,
    pub(crate) effective_instance_key: String,
    pub(crate) formatted_title: Option<String>,
}

/// Parses a VRChat `location` string (e.g. `wrld_xxx:12345~hidden(usr_...)~region(jp)`)
/// into a canonical instance key and localized room type label.
pub(crate) fn parse_vrchat_location(raw: &str) -> ParsedVrchatLocation {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.eq_ignore_ascii_case("offline")
        || trimmed.eq_ignore_ascii_case("private")
        || trimmed.eq_ignore_ascii_case("traveling")
    {
        return ParsedVrchatLocation::default();
    }
    let Some((world_part, inst_part)) = trimmed.split_once(':') else {
        return ParsedVrchatLocation::default();
    };
    if !world_part.starts_with("wrld_")
        || world_part.len() <= "wrld_".len()
        || inst_part.trim().is_empty()
        || trimmed.chars().any(char::is_whitespace)
    {
        return ParsedVrchatLocation::default();
    }

    let mut has_group = false;
    let mut group_access_type: Option<String> = None;
    let mut has_private = false;
    let mut has_can_request_invite = false;
    let mut has_hidden = false;
    let mut has_friends = false;

    for tag in inst_part.split('~').skip(1) {
        let lower = tag.trim().to_ascii_lowercase();
        if lower.starts_with("group(") {
            has_group = true;
        } else if let Some(rest) = lower.strip_prefix("groupaccesstype(") {
            if let Some(value) = rest.strip_suffix(')') {
                group_access_type = Some(value.trim().to_owned());
            }
        } else if lower.starts_with("private(") || lower == "private" {
            has_private = true;
        } else if lower == "canrequestinvite" || lower.starts_with("canrequestinvite(") {
            has_can_request_invite = true;
        } else if lower.starts_with("hidden(") {
            has_hidden = true;
        } else if lower.starts_with("friends(") {
            has_friends = true;
        }
    }

    let room_type = if has_group {
        match group_access_type.as_deref() {
            Some("public") => Some("群组公开"),
            Some("plus") => Some("群组+"),
            _ => Some("群组"),
        }
    } else if has_private && has_can_request_invite {
        Some("邀请+")
    } else if has_private {
        Some("邀请")
    } else if has_hidden {
        Some("好友+")
    } else if has_friends {
        Some("好友")
    } else {
        Some("公开")
    };

    ParsedVrchatLocation {
        instance_key: Some(trimmed.to_owned()),
        room_type,
    }
}

/// Formats a VRChat world session title (`"{world} - {room_type}"` or cleaned `world`),
/// capped at 64 Unicode characters. When truncation is required, only the world name is
/// truncated so the `" - {room_type}"` suffix is never cut off.
pub(crate) fn format_world_session_title(world_name: &str, room_type: Option<&str>) -> String {
    let clean_world = world_name
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if clean_world.is_empty() {
        return String::new();
    }

    let clean_room_type = room_type.map(str::trim).filter(|rt| !rt.is_empty());
    let Some(rt) = clean_room_type else {
        return clean_world
            .chars()
            .take(MAX_WORLD_SESSION_TITLE_CHARS)
            .collect::<String>()
            .trim_end()
            .to_owned();
    };

    let suffix = format!(" - {rt}");
    let suffix_chars = suffix.chars().count();
    let max_world_chars = MAX_WORLD_SESSION_TITLE_CHARS.saturating_sub(suffix_chars);
    if clean_world.chars().count() <= max_world_chars {
        format!("{clean_world}{suffix}")
    } else {
        let truncated: String = clean_world
            .chars()
            .take(max_world_chars)
            .collect::<String>()
            .trim_end()
            .to_owned();
        if truncated.is_empty() {
            rt.chars().take(MAX_WORLD_SESSION_TITLE_CHARS).collect()
        } else {
            format!("{truncated}{suffix}")
        }
    }
}

/// Resolves the current VRChat room from VRCX-0 (preferred) and VRChat output log (fallback).
/// Returns `None` when neither a valid world name nor a valid VRChat instance location is detected.
pub(crate) fn detect_current_vrchat_room(
    vrcx: &VrcxIntegration,
    vrchat_log: &VrchatLog,
) -> Option<DetectedVrchatRoom> {
    let vrcx_room = vrcx.room_snapshot();
    let vrcx_world = vrcx_room
        .as_ref()
        .map(|r| r.world_name.trim().to_owned())
        .filter(|w| !w.is_empty());
    let vrcx_location = vrcx_room
        .as_ref()
        .map(|r| r.location.trim().to_owned())
        .filter(|l| !l.is_empty());

    let log_snap = vrchat_log.snapshot();
    let log_world = log_snap
        .world_name
        .as_deref()
        .map(str::trim)
        .filter(|w| !w.is_empty())
        .map(str::to_owned);
    let log_location = log_snap
        .instance_location
        .as_deref()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_owned);

    resolve_vrchat_room(
        vrcx_world,
        vrcx_location,
        log_world,
        log_location,
        log_snap.world_session_token,
    )
}

pub(crate) fn resolve_vrchat_room(
    vrcx_world: Option<String>,
    vrcx_location: Option<String>,
    log_world: Option<String>,
    log_location: Option<String>,
    log_world_session_token: Option<u64>,
) -> Option<DetectedVrchatRoom> {
    let world_name = vrcx_world
        .map(|w| w.trim().to_owned())
        .filter(|w| !w.is_empty())
        .or_else(|| {
            log_world
                .map(|w| w.trim().to_owned())
                .filter(|w| !w.is_empty())
        });

    let vrcx_loc_clean = vrcx_location
        .map(|l| l.trim().to_owned())
        .filter(|l| !l.is_empty());
    let log_loc_clean = log_location
        .map(|l| l.trim().to_owned())
        .filter(|l| !l.is_empty());

    let parsed = vrcx_loc_clean
        .as_deref()
        .map(parse_vrchat_location)
        .filter(|p| p.instance_key.is_some())
        .or_else(|| {
            log_loc_clean
                .as_deref()
                .map(parse_vrchat_location)
                .filter(|p| p.instance_key.is_some())
        })
        .unwrap_or_default();

    let raw_location = parsed
        .instance_key
        .clone()
        .or(vrcx_loc_clean)
        .or(log_loc_clean);

    if world_name.is_none() && parsed.instance_key.is_none() {
        return None;
    }

    let effective_instance_key = if let Some(ref key) = parsed.instance_key {
        key.clone()
    } else if let Some(token) = log_world_session_token {
        format!(
            "log_session:{token}:{}",
            world_name.as_deref().unwrap_or_default()
        )
    } else {
        format!("world_name:{}", world_name.as_deref().unwrap_or_default())
    };

    let formatted_title = world_name
        .as_deref()
        .map(|w| format_world_session_title(w, parsed.room_type))
        .filter(|t| !t.is_empty());

    Some(DetectedVrchatRoom {
        world_name,
        location: raw_location,
        instance_key: parsed.instance_key,
        room_type: parsed.room_type,
        effective_instance_key,
        formatted_title,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_all_eight_vrchat_room_types_and_fallbacks() {
        let cases = [
            (
                "wrld_11111111-2222-3333-4444-555555555555:12345~region(jp)",
                Some("公开"),
            ),
            (
                "wrld_11111111-2222-3333-4444-555555555555:12345",
                Some("公开"),
            ),
            (
                "wrld_11111111-2222-3333-4444-555555555555:12345~hidden(usr_abc)~region(jp)~nonce(xyz)",
                Some("好友+"),
            ),
            (
                "wrld_11111111-2222-3333-4444-555555555555:12345~friends(usr_abc)~region(us)",
                Some("好友"),
            ),
            (
                "wrld_11111111-2222-3333-4444-555555555555:12345~private(usr_abc)~canRequestInvite~region(jp)",
                Some("邀请+"),
            ),
            (
                "wrld_11111111-2222-3333-4444-555555555555:12345~private(usr_abc)~region(eu)",
                Some("邀请"),
            ),
            (
                "wrld_11111111-2222-3333-4444-555555555555:12345~group(grp_abc)~groupAccessType(public)~region(jp)",
                Some("群组公开"),
            ),
            (
                "wrld_11111111-2222-3333-4444-555555555555:12345~group(grp_abc)~groupAccessType(plus)~region(jp)",
                Some("群组+"),
            ),
            (
                "wrld_11111111-2222-3333-4444-555555555555:12345~group(grp_abc)~groupAccessType(members)~region(jp)",
                Some("群组"),
            ),
            (
                "wrld_11111111-2222-3333-4444-555555555555:12345~group(grp_abc)~region(jp)",
                Some("群组"),
            ),
        ];

        for (raw, expected) in cases {
            let parsed = parse_vrchat_location(raw);
            assert_eq!(parsed.instance_key.as_deref(), Some(raw), "raw={raw}");
            assert_eq!(parsed.room_type, expected, "raw={raw}");
        }

        for invalid in ["", "   ", "offline", "private", "traveling", "local:12345", "wrld_:123", "wrld_abc:"] {
            let parsed = parse_vrchat_location(invalid);
            assert_eq!(parsed.instance_key, None, "invalid={invalid}");
            assert_eq!(parsed.room_type, None, "invalid={invalid}");
        }
    }

    #[test]
    fn formats_world_session_title_and_preserves_suffix_on_truncation() {
        assert_eq!(
            format_world_session_title("Heart and Mind", Some("好友+")),
            "Heart and Mind - 好友+"
        );
        assert_eq!(
            format_world_session_title("  Heart   and   Mind  ", None),
            "Heart and Mind"
        );
        assert_eq!(format_world_session_title("   ", Some("公开")), "");

        let long_world = "星".repeat(80);
        let formatted = format_world_session_title(&long_world, Some("群组公开"));
        assert!(formatted.ends_with(" - 群组公开"));
        assert!(formatted.chars().count() <= MAX_WORLD_SESSION_TITLE_CHARS);
        assert_eq!(formatted.chars().count(), MAX_WORLD_SESSION_TITLE_CHARS);

        let long_no_suffix = format_world_session_title(&long_world, None);
        assert_eq!(long_no_suffix.chars().count(), MAX_WORLD_SESSION_TITLE_CHARS);
    }

    #[test]
    fn resolve_vrchat_room_prefers_vrcx_and_falls_back_to_log() {
        assert!(resolve_vrchat_room(None, None, None, None, None).is_none());
        assert!(
            resolve_vrchat_room(None, Some("offline".into()), None, Some("private".into()), None)
                .is_none()
        );

        // VRCX takes precedence, log fills missing location if VRCX sends "private"
        let room = resolve_vrchat_room(
            Some("Heart and Mind".into()),
            Some("private".into()),
            Some("Log World".into()),
            Some("wrld_abc:42~hidden(usr_1)~region(jp)".into()),
            Some(99),
        )
        .unwrap();
        assert_eq!(room.world_name.as_deref(), Some("Heart and Mind"));
        assert_eq!(
            room.instance_key.as_deref(),
            Some("wrld_abc:42~hidden(usr_1)~region(jp)")
        );
        assert_eq!(room.room_type, Some("好友+"));
        assert_eq!(
            room.formatted_title.as_deref(),
            Some("Heart and Mind - 好友+")
        );

        // Fallback to log_world_session_token when no location exists
        let log_only = resolve_vrchat_room(
            None,
            None,
            Some("No Location World".into()),
            None,
            Some(1234),
        )
        .unwrap();
        assert_eq!(log_only.instance_key, None);
        assert_eq!(log_only.effective_instance_key, "log_session:1234:No Location World");
        assert_eq!(log_only.formatted_title.as_deref(), Some("No Location World"));
    }
}
