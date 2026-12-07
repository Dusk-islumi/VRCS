//! VRChat instance location parsing, room type classification, session title formatting,
//! and unified current-room detection across VRCX-0 and VRChat output logs.

use crate::vrchat_log::VrchatLog;
use crate::vrcx::VrcxIntegration;

pub(crate) const MAX_WORLD_SESSION_TITLE_CHARS: usize = 64;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ParsedVrchatLocation {
    pub(crate) instance_key: Option<String>,
    pub(crate) room_type: Option<&'static str>,
    pub(crate) region: Option<String>,
    pub(crate) room_number: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DetectedVrchatRoom {
    pub(crate) world_name: Option<String>,
    pub(crate) location: Option<String>,
    pub(crate) instance_key: Option<String>,
    pub(crate) room_type: Option<&'static str>,
    pub(crate) region: Option<String>,
    pub(crate) room_number: Option<String>,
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
    let mut region: Option<String> = None;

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
        } else if let Some(rest) = lower.strip_prefix("region(") {
            region = rest
                .strip_suffix(')')
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(|value| value.to_ascii_uppercase());
        }
    }

    let room_number = inst_part
        .split('~')
        .next()
        .map(str::trim)
        .filter(|value| !value.is_empty() && value.len() <= 16 && value.chars().all(|ch| ch.is_ascii_alphanumeric()))
        .map(str::to_owned);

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
        region,
        room_number,
    }
}

/// Formats a VRChat world display string from user-configured ordered parts
/// (`world`, `room_type`, `region`, `room_number`).
/// When `parts == ["world", "room_type"]`, preserves `"{world} - {room_type}"`.
pub(crate) fn format_world_title_parts(
    world_name: Option<&str>,
    room_type: Option<&str>,
    region: Option<&str>,
    room_number: Option<&str>,
    parts: &[String],
) -> String {
    let clean_world = world_name
        .map(|w| w.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|w| !w.is_empty());
    if parts.len() == 2 && parts[0] == "world" && parts[1] == "room_type" {
        return clean_world
            .as_deref()
            .map(|w| format_world_session_title(w, room_type))
            .unwrap_or_default();
    }

    let clean_rt = room_type.map(str::trim).filter(|s| !s.is_empty());
    let clean_region = region
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_ascii_uppercase());
    let clean_num = room_number
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| {
            if s.starts_with('#') {
                s.to_owned()
            } else {
                format!("#{s}")
            }
        });

    let mut non_world_len = 0usize;
    let mut active_count = 0usize;
    let mut has_world = false;
    for part in parts {
        match part.as_str() {
            "world" if clean_world.is_some() => {
                has_world = true;
                active_count += 1;
            }
            "room_type" if clean_rt.is_some() => {
                non_world_len += clean_rt.unwrap_or_default().chars().count();
                active_count += 1;
            }
            "region" if clean_region.is_some() => {
                non_world_len += clean_region.as_deref().unwrap_or_default().chars().count();
                active_count += 1;
            }
            "room_number" if clean_num.is_some() => {
                non_world_len += clean_num.as_deref().unwrap_or_default().chars().count();
                active_count += 1;
            }
            _ => {}
        }
    }
    if active_count == 0 {
        return clean_world
            .unwrap_or_default()
            .chars()
            .take(MAX_WORLD_SESSION_TITLE_CHARS)
            .collect::<String>()
            .trim_end()
            .to_owned();
    }

    let sep_len = active_count.saturating_sub(1) * 3; // " - "
    let world_budget = if has_world {
        MAX_WORLD_SESSION_TITLE_CHARS.saturating_sub(non_world_len + sep_len).max(8)
    } else {
        0
    };
    let truncated_world = clean_world.map(|w| {
        if w.chars().count() <= world_budget {
            w
        } else {
            w.chars()
                .take(world_budget)
                .collect::<String>()
                .trim_end()
                .to_owned()
        }
    });

    let mut pieces: Vec<String> = Vec::new();
    for part in parts {
        let item = match part.as_str() {
            "world" => truncated_world.clone(),
            "room_type" => clean_rt.map(str::to_owned),
            "region" => clean_region.clone(),
            "room_number" => clean_num.clone(),
            _ => None,
        };
        if let Some(val) = item.filter(|s| !s.is_empty()) && !pieces.contains(&val) {
            pieces.push(val);
        }
    }
    pieces
        .join(" - ")
        .chars()
        .take(MAX_WORLD_SESSION_TITLE_CHARS)
        .collect::<String>()
        .trim_end()
        .to_owned()
}

/// Formats a VRChat world session title (`"{world} - {room_type}"` or cleaned `world`),
/// capped at 64 Unicode characters. When truncation is required, only the world name is
/// truncated so the `" - {room_type}"` suffix is never cut off.
pub(crate) fn format_world_session_title(world_name: &str, room_type: Option<&str>) -> String {
    let clean_world = world_name.split_whitespace().collect::<Vec<_>>().join(" ");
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
        region: parsed.region,
        room_number: parsed.room_number,
        effective_instance_key,
        formatted_title,
    })
}

fn normalized_world_name(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| value.to_lowercase())
}

pub(crate) fn same_world_name(a: Option<&str>, b: Option<&str>) -> bool {
    match (normalized_world_name(a), normalized_world_name(b)) {
        (Some(left), Some(right)) => left == right,
        _ => false,
    }
}

fn canonical_instance_key(raw: Option<&str>) -> Option<&str> {
    let trimmed = raw.map(str::trim).filter(|value| !value.is_empty())?;
    parse_vrchat_location(trimmed)
        .instance_key
        .is_some()
        .then_some(trimmed)
}

/// Normalizes a canonical VRChat instance location for room-equality comparison:
/// lowercases the `wrld_xxx:instance_id` head, strips `~region(...)` hints, and lowercases,
/// trims, sorts, and deduplicates all remaining identity/permission tags (including `nonce(...)`).
/// The raw location string is still kept intact for storage and display.
pub(crate) fn normalized_instance_identity(raw: &str) -> Option<String> {
    let canonical = parse_vrchat_location(raw).instance_key?;
    let mut parts = canonical.split('~');
    let head = parts.next()?.trim().to_ascii_lowercase();
    let mut tags: Vec<String> = parts
        .map(|tag| tag.trim().to_ascii_lowercase())
        .filter(|tag| !tag.is_empty() && !tag.starts_with("region("))
        .collect();
    tags.sort();
    tags.dedup();
    if tags.is_empty() {
        Some(head)
    } else {
        Some(format!("{head}~{}", tags.join("~")))
    }
}

fn log_session_token(raw: Option<&str>) -> Option<&str> {
    let rest = raw?.trim().strip_prefix("log_session:")?;
    let token = rest.split(':').next().unwrap_or("").trim();
    (!token.is_empty()).then_some(token)
}

/// Strength rank of a room instance key:
/// canonical `wrld_...` (3) > `log_session:<token>:...` (2) > `world_name:...` (1) > none (0).
pub(crate) fn room_key_strength(raw: Option<&str>) -> u8 {
    let Some(trimmed) = raw.map(str::trim).filter(|value| !value.is_empty()) else {
        return 0;
    };
    if canonical_instance_key(Some(trimmed)).is_some() {
        3
    } else if log_session_token(Some(trimmed)).is_some() {
        2
    } else {
        1
    }
}

/// Source-loss-immune comparison between persisted conversation room metadata and an incoming
/// detected VRChat room:
/// - Both have canonical `wrld_...` keys -> strictly compare canonical keys.
/// - Only one side has a canonical `wrld_...` key (e.g. VRCX disconnected and fell back to log,
///   or log location arrived late) -> compare world names (trimmed, case-insensitive) so a source
///   drop never splits an ongoing session.
/// - Neither has a canonical `wrld_...` key -> compare `log_session:` tokens when both have one;
///   otherwise fall back to comparing world names.
pub(crate) fn is_same_vrchat_room(
    stored_key: Option<&str>,
    stored_world: Option<&str>,
    incoming: &DetectedVrchatRoom,
) -> bool {
    let stored_key_clean = stored_key.map(str::trim).filter(|value| !value.is_empty());
    let stored_world_clean = stored_world
        .map(str::trim)
        .filter(|value| !value.is_empty());
    if stored_key_clean.is_none() && stored_world_clean.is_none() {
        return false;
    }

    let stored_canonical = stored_key_clean.and_then(normalized_instance_identity);
    let incoming_canonical = incoming
        .instance_key
        .as_deref()
        .and_then(normalized_instance_identity);

    match (stored_canonical, incoming_canonical) {
        (Some(left), Some(right)) => left == right,
        (Some(_), None) | (None, Some(_)) => {
            same_world_name(stored_world_clean, incoming.world_name.as_deref())
        }
        (None, None) => {
            let stored_token = log_session_token(stored_key_clean);
            let incoming_token = log_session_token(Some(&incoming.effective_instance_key));
            match (stored_token, incoming_token) {
                (Some(left), Some(right)) => left == right,
                // When both sides lack a canonical key and a `log_session` token,
                // degrade to comparing world names so the session is treated as the same room.
                _ => same_world_name(stored_world_clean, incoming.world_name.as_deref()),
            }
        }
    }
}

/// Compares two optional detected VRChat rooms using the same source-loss-immune semantics.
pub(crate) fn is_same_detected_room(
    previous: Option<&DetectedVrchatRoom>,
    next: Option<&DetectedVrchatRoom>,
) -> bool {
    match (previous, next) {
        (None, None) => true,
        (Some(prev), Some(curr)) => is_same_vrchat_room(
            Some(&prev.effective_instance_key),
            prev.world_name.as_deref(),
            curr,
        ),
        _ => false,
    }
}

/// Returns `true` when `next` carries strictly richer metadata (stronger key, newly available
/// world name, or newly available room type) than `previous` for the same room.
pub(crate) fn room_has_richer_metadata(
    previous: Option<&DetectedVrchatRoom>,
    next: Option<&DetectedVrchatRoom>,
) -> bool {
    let (Some(prev), Some(curr)) = (previous, next) else {
        return false;
    };
    room_key_strength(Some(&curr.effective_instance_key))
        > room_key_strength(Some(&prev.effective_instance_key))
        || (curr.world_name.is_some()
            && !same_world_name(prev.world_name.as_deref(), curr.world_name.as_deref()))
        || (prev.room_type.is_none() && curr.room_type.is_some())
        || (prev.region.is_none() && curr.region.is_some())
        || (prev.room_number.is_none() && curr.room_number.is_some())
}

/// Merges two snapshots of the same VRChat room, keeping the stronger canonical key, room type,
/// and world name so temporary VRCX disconnects do not degrade tracked room identity.
pub(crate) fn merge_same_detected_room(
    previous: &DetectedVrchatRoom,
    next: &DetectedVrchatRoom,
) -> DetectedVrchatRoom {
    let keep_prev_key = room_key_strength(Some(&previous.effective_instance_key))
        > room_key_strength(Some(&next.effective_instance_key));
    let world_name = next
        .world_name
        .clone()
        .or_else(|| previous.world_name.clone());
    let instance_key = next
        .instance_key
        .clone()
        .or_else(|| previous.instance_key.clone());
    let location = next.location.clone().or_else(|| previous.location.clone());
    let room_type = next.room_type.or(previous.room_type);
    let region = next.region.clone().or_else(|| previous.region.clone());
    let room_number = next
        .room_number
        .clone()
        .or_else(|| previous.room_number.clone());
    let effective_instance_key = if keep_prev_key {
        previous.effective_instance_key.clone()
    } else {
        next.effective_instance_key.clone()
    };
    let formatted_title = world_name
        .as_deref()
        .map(|world| format_world_session_title(world, room_type))
        .filter(|title| !title.is_empty());
    DetectedVrchatRoom {
        world_name,
        location,
        instance_key,
        room_type,
        region,
        room_number,
        effective_instance_key,
        formatted_title,
    }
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

        for invalid in [
            "",
            "   ",
            "offline",
            "private",
            "traveling",
            "local:12345",
            "wrld_:123",
            "wrld_abc:",
        ] {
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
        assert_eq!(
            long_no_suffix.chars().count(),
            MAX_WORLD_SESSION_TITLE_CHARS
        );
    }

    #[test]
    fn resolve_vrchat_room_prefers_vrcx_and_falls_back_to_log() {
        assert!(resolve_vrchat_room(None, None, None, None, None).is_none());
        assert!(
            resolve_vrchat_room(
                None,
                Some("offline".into()),
                None,
                Some("private".into()),
                None
            )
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
        assert_eq!(
            log_only.effective_instance_key,
            "log_session:1234:No Location World"
        );
        assert_eq!(
            log_only.formatted_title.as_deref(),
            Some("No Location World")
        );
    }

    #[test]
    fn same_room_comparison_is_immune_to_vrcx_disconnect_and_late_location() {
        let vrcx_room = resolve_vrchat_room(
            Some("Heart and Mind".into()),
            Some("wrld_abc:1001~hidden(usr_1)~region(jp)".into()),
            None,
            None,
            None,
        )
        .unwrap();
        let log_fallback =
            resolve_vrchat_room(None, None, Some("  heart and mind ".into()), None, Some(42))
                .unwrap();
        let name_only =
            resolve_vrchat_room(None, None, Some("Heart and Mind".into()), None, None).unwrap();
        let other_instance_same_world = resolve_vrchat_room(
            Some("Heart and Mind".into()),
            Some("wrld_abc:2002~region(jp)".into()),
            None,
            None,
            None,
        )
        .unwrap();
        let log_rejoin =
            resolve_vrchat_room(None, None, Some("Heart and Mind".into()), None, Some(99)).unwrap();

        // VRCX -> log fallback (same world) must NOT split
        assert!(is_same_vrchat_room(
            Some(&vrcx_room.effective_instance_key),
            vrcx_room.world_name.as_deref(),
            &log_fallback,
        ));
        // Log-only -> VRCX canonical location (late location arrival) must NOT split
        assert!(is_same_vrchat_room(
            Some(&log_fallback.effective_instance_key),
            log_fallback.world_name.as_deref(),
            &vrcx_room,
        ));
        assert!(is_same_vrchat_room(
            Some(&name_only.effective_instance_key),
            name_only.world_name.as_deref(),
            &vrcx_room,
        ));
        // Two distinct canonical wrld_ instances of the same world MUST rotate
        assert!(!is_same_vrchat_room(
            Some(&vrcx_room.effective_instance_key),
            vrcx_room.world_name.as_deref(),
            &other_instance_same_world,
        ));
        // Two distinct log_session tokens without canonical location MUST rotate
        assert!(!is_same_vrchat_room(
            Some(&log_fallback.effective_instance_key),
            log_fallback.world_name.as_deref(),
            &log_rejoin,
        ));
        // Empty stored room meta is never considered same room
        assert!(!is_same_vrchat_room(None, None, &vrcx_room));
    }

    #[test]
    fn p1_2_canonical_instance_equality_ignores_region_tag_order_and_case() {
        let with_region_jp = resolve_vrchat_room(
            Some("Heart and Mind".into()),
            Some("wrld_abc:1001~hidden(usr_1)~region(jp)".into()),
            None,
            None,
            None,
        )
        .unwrap();
        let without_region = resolve_vrchat_room(
            None,
            None,
            Some("Heart and Mind".into()),
            Some("wrld_abc:1001~hidden(usr_1)".into()),
            None,
        )
        .unwrap();
        let reordered_upper = resolve_vrchat_room(
            Some("Heart and Mind".into()),
            Some("wrld_abc:1001~region(us)~HIDDEN(usr_1)".into()),
            None,
            None,
            None,
        )
        .unwrap();

        assert!(is_same_vrchat_room(
            Some(&with_region_jp.effective_instance_key),
            with_region_jp.world_name.as_deref(),
            &without_region,
        ));
        assert!(is_same_vrchat_room(
            Some(&without_region.effective_instance_key),
            without_region.world_name.as_deref(),
            &reordered_upper,
        ));
        assert!(is_same_detected_room(
            Some(&with_region_jp),
            Some(&reordered_upper),
        ));

        let group_a = resolve_vrchat_room(
            Some("Club".into()),
            Some("wrld_grp:42~group(grp_1)~groupAccessType(public)~region(jp)".into()),
            None,
            None,
            None,
        )
        .unwrap();
        let group_b = resolve_vrchat_room(
            Some("Club".into()),
            Some("wrld_grp:42~groupAccessType(PUBLIC)~group(grp_1)".into()),
            None,
            None,
            None,
        )
        .unwrap();
        assert!(is_same_detected_room(Some(&group_a), Some(&group_b)));

        // Different nonce or different instance_id must still be distinct rooms!
        let nonce_a = resolve_vrchat_room(
            Some("Private Room".into()),
            Some("wrld_abc:1001~private(usr_1)~nonce(aaa)~region(jp)".into()),
            None,
            None,
            None,
        )
        .unwrap();
        let nonce_b = resolve_vrchat_room(
            Some("Private Room".into()),
            Some("wrld_abc:1001~private(usr_1)~nonce(bbb)~region(jp)".into()),
            None,
            None,
            None,
        )
        .unwrap();
        let diff_inst = resolve_vrchat_room(
            Some("Heart and Mind".into()),
            Some("wrld_abc:2002~hidden(usr_1)".into()),
            None,
            None,
            None,
        )
        .unwrap();
        assert!(!is_same_detected_room(Some(&nonce_a), Some(&nonce_b)));
        assert!(!is_same_detected_room(
            Some(&with_region_jp),
            Some(&diff_inst)
        ));
    }
}
