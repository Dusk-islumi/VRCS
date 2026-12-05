//! VRChat 日志里的房间位置观测。
//!
//! 这些逻辑原本写在 `core/src/vrchat_log/watcher.rs`（上游文件）里，属于 Mod 版
//! 新增的"实例位置追踪"能力。放在这里是为了让上游文件只保留两行调用，
//! 同步上游时不被这 400 多行拖累。
//!
//! 唯一依赖上游内部的是 `watcher::parse_line`（已改为 `pub(crate)`）。

use vrchat_output_log::{LogEvent, LogLine, recognize};

use crate::vrchat_log::watcher::parse_line;

/// 空字符串或非 `wrld_` 开头的位置一律忽略，且不会覆盖已有的 `instance_location`；
/// 只有 `LogEvent::InstanceLeft` 才清空它。
fn valid_vrchat_location(raw: &str) -> Option<String> {
    crate::mod_ext::room_format::parse_vrchat_location(raw).instance_key
}

enum LocationEvent {
    Traveling(String),
    Joining(String),
    EnteringRoom,
    LeftRoom,
}

#[derive(Default)]
pub(crate) struct LocationReplay {
    pub(crate) resolved_instance: bool,
    pub(crate) entered_without_location: bool,
}

fn location_event_from_line(parsed: &LogLine<'_>) -> Option<LocationEvent> {
    if let Some(event) = recognize(parsed) {
        match event {
            LogEvent::InstanceLeft => return Some(LocationEvent::LeftRoom),
            LogEvent::InstanceEntering { .. } => return Some(LocationEvent::EnteringRoom),
            LogEvent::InstanceJoining { location, .. } => {
                return valid_vrchat_location(&location).map(LocationEvent::Joining);
            }
            LogEvent::Traveling { location, .. } => {
                return valid_vrchat_location(&location).map(LocationEvent::Traveling);
            }
            _ => {}
        }
    }
    if parsed.tag != Some("Behaviour") {
        return None;
    }
    let message = parsed.message.trim();
    if message.starts_with("Joining friend:") {
        return None;
    }
    if let Some(dest) = message
        .strip_prefix("Destination fetching: ")
        .or_else(|| message.strip_prefix("Destination set: "))
    {
        return valid_vrchat_location(dest).map(LocationEvent::Traveling);
    }
    let candidate = message
        .strip_prefix("Joining or Creating Room: ")
        .or_else(|| message.strip_prefix("Joining "))?;
    valid_vrchat_location(candidate).map(LocationEvent::Joining)
}

pub(crate) fn apply_location_events(
    bytes: &[u8],
    instance_location: &mut Option<String>,
    traveling_location: &mut Option<String>,
) -> LocationReplay {
    let mut replay = LocationReplay::default();
    let Some(end) = bytes.iter().rposition(|byte| *byte == b'\n') else {
        return replay;
    };
    for line in bytes[..end].split(|byte| *byte == b'\n') {
        let Some(parsed) = parse_line(line) else {
            continue;
        };
        let Some(event) = location_event_from_line(&parsed) else {
            continue;
        };
        match event {
            LocationEvent::Traveling(loc) => {
                *traveling_location = Some(loc);
            }
            LocationEvent::Joining(loc) => {
                *instance_location = Some(loc);
                *traveling_location = None;
                replay.resolved_instance = true;
                replay.entered_without_location = false;
            }
            LocationEvent::EnteringRoom => {
                if let Some(dest) = traveling_location.take() {
                    *instance_location = Some(dest);
                    replay.resolved_instance = true;
                    replay.entered_without_location = false;
                } else if !replay.resolved_instance {
                    replay.entered_without_location = true;
                }
            }
            LocationEvent::LeftRoom => {
                *instance_location = None;
                replay.resolved_instance = true;
                replay.entered_without_location = false;
            }
        }
    }
    replay
}
