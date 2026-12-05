/// 跟踪同一轮流式识别中已提前定稿发布的完整前缀句子，避免长语音在草稿框越滚越大、反复抖动。
#[derive(Default)]
pub(crate) struct StreamingUtteranceState {
    pub(crate) emitted_chunks: Vec<String>,
    pub(crate) emitted_subtitle_ids: Vec<i64>,
    pub(crate) first_conversation_id: Option<String>,
}

impl StreamingUtteranceState {
    pub(crate) fn partial_id(&self, base_id: &str) -> String {
        if self.emitted_chunks.is_empty() {
            base_id.to_owned()
        } else {
            format!("{base_id}#t{}", self.emitted_chunks.len())
        }
    }
}

fn visual_sentence_len(s: &str) -> usize {
    s.chars()
        .map(|c| {
            if ('\u{3000}'..='\u{9fff}').contains(&c) || ('\u{f900}'..='\u{ffef}').contains(&c) {
                2
            } else {
                1
            }
        })
        .sum()
}

/// 扫描句末强标点，返回 `(句子文本, 该句末尾在原串中的字节位置, 是否以强标点结尾)`。
fn scan_strong_sentences(trimmed: &str) -> Vec<(&str, usize, bool)> {
    const ABBREVS: &[&str] = &[
        "mr.", "mrs.", "ms.", "dr.", "prof.", "sr.", "jr.", "st.", "vs.", "etc.", "e.g.", "i.e.",
        "u.s.", "u.k.", "no.", "fig.",
    ];
    let chars: Vec<(usize, char)> = trimmed.char_indices().collect();
    let mut parts: Vec<(&str, usize, bool)> = Vec::new();
    let mut start_byte = 0usize;
    let mut i = 0usize;
    while i < chars.len() {
        let (_, ch) = chars[i];
        let is_cjk_end = matches!(ch, '。' | '？' | '！');
        let is_ascii_end = matches!(ch, '.' | '?' | '!');
        if is_cjk_end || is_ascii_end {
            let mut end_i = i;
            let mut dot_run = usize::from(ch == '.');
            while end_i + 1 < chars.len()
                && matches!(
                    chars[end_i + 1].1,
                    '.' | '?'
                        | '!'
                        | '。'
                        | '？'
                        | '！'
                        | '"'
                        | '\''
                        | '”'
                        | '’'
                        | '」'
                        | '』'
                        | ')'
                )
            {
                if chars[end_i + 1].1 == '.' {
                    dot_run += 1;
                }
                end_i += 1;
            }
            let next_char = chars.get(end_i + 1).map(|(_, c)| *c);
            let prev_char = i.checked_sub(1).and_then(|p| chars.get(p)).map(|(_, c)| *c);

            let is_decimal = ch == '.'
                && prev_char.is_some_and(|c| c.is_ascii_digit())
                && next_char.is_some_and(|c| c.is_ascii_digit());
            let is_ellipsis = dot_run >= 2 && ch == '.';
            let needs_boundary = is_ascii_end && next_char.is_some_and(|c| !c.is_whitespace());
            let end_byte = chars.get(end_i + 1).map_or(trimmed.len(), |(b, _)| *b);
            let segment = trimmed[start_byte..end_byte].trim();
            let last_token = segment
                .split_whitespace()
                .last()
                .unwrap_or("")
                .to_ascii_lowercase();
            let is_abbrev = ch == '.'
                && (ABBREVS.contains(&last_token.as_str())
                    || (last_token.len() == 2
                        && last_token.ends_with('.')
                        && last_token.as_bytes()[0].is_ascii_alphabetic()));

            if !is_decimal && !is_ellipsis && !needs_boundary && !is_abbrev {
                if !segment.is_empty() {
                    parts.push((segment, end_byte, true));
                }
                let mut next_i = end_i + 1;
                while next_i < chars.len() && chars[next_i].1.is_whitespace() {
                    next_i += 1;
                }
                start_byte = chars.get(next_i).map_or(trimmed.len(), |(b, _)| *b);
                i = next_i;
                continue;
            }
            i = end_i + 1;
            continue;
        }
        i += 1;
    }
    if start_byte < trimmed.len() {
        let tail = trimmed[start_byte..].trim();
        if !tail.is_empty() {
            parts.push((tail, trimmed.len(), false));
        }
    }
    parts
}

/// 在自然分句边界（逗号/分号/英文从句连词）切分超长无句号口语连说（例如 220+ 字符的一整段），
/// 返回切分字节位置。
fn find_clause_split_point(
    text: &str,
    min_left_visual: usize,
    min_right_visual: usize,
) -> Option<usize> {
    let total = visual_sentence_len(text);
    if total < min_left_visual + min_right_visual {
        return None;
    }
    let target = total / 2;
    let mut best: Option<(usize, usize, usize)> = None; // (priority, distance_to_mid, split_byte)
    let mut vis = 0usize;
    let chars: Vec<(usize, char)> = text.char_indices().collect();

    for idx in 0..chars.len() {
        let (byte_pos, ch) = chars[idx];
        let w =
            if ('\u{3000}'..='\u{9fff}').contains(&ch) || ('\u{f900}'..='\u{ffef}').contains(&ch) {
                2
            } else {
                1
            };
        vis += w;
        let next_byte = chars.get(idx + 1).map_or(text.len(), |(b, _)| *b);
        let right_vis = total.saturating_sub(vis);
        if vis < min_left_visual || right_vis < min_right_visual {
            continue;
        }
        // Priority 0: 强分句标点（中文逗号/分号，或英文逗号/分号后接空格）
        let is_punct_clause = matches!(ch, '，' | '；' | '、')
            || (matches!(ch, ',' | ';')
                && chars.get(idx + 1).is_some_and(|(_, nc)| nc.is_whitespace()));
        if is_punct_clause {
            let dist = vis.abs_diff(target);
            if best.is_none_or(|(p, d, _)| (0, dist) < (p, d)) {
                best = Some((0, dist, next_byte));
            }
            continue;
        }
        // Priority 1: 英文自然连词前切分（" because ", " but ", " so ", " and then ", " which "）
        if ch == ' ' {
            let rest = &text[byte_pos..];
            let lower = rest.to_ascii_lowercase();
            if [
                " because ",
                " and then ",
                " but ",
                " so ",
                " which ",
                " while ",
                " although ",
            ]
            .iter()
            .any(|kw| lower.starts_with(kw))
            {
                let dist = vis.abs_diff(target);
                if best.is_none_or(|(p, d, _)| (1, dist) < (p, d)) {
                    best = Some((1, dist, byte_pos));
                }
            }
        }
    }
    best.map(|(_, _, split_byte)| split_byte)
}

fn split_overlong_clause(sentence: &str) -> Vec<String> {
    let trimmed = sentence.trim();
    if visual_sentence_len(trimmed) < 140 {
        return vec![trimmed.to_owned()];
    }
    let Some(split_byte) = find_clause_split_point(trimmed, 55, 35) else {
        return vec![trimmed.to_owned()];
    };
    let left = trimmed[..split_byte].trim();
    let right = trimmed[split_byte..].trim();
    if left.is_empty() || right.is_empty() {
        return vec![trimmed.to_owned()];
    }
    let mut out = vec![left.to_owned()];
    out.extend(split_overlong_clause(right));
    out
}

/// 鲁棒地从流式累积文本中剥离已经提前定稿发布的前缀句子。
/// 通过尾部字母数字锚点定位，即使 ASR 后续修正了前一句的大小写或逗号，也绝不会重复发句。
pub(crate) fn strip_emitted_prefix<'a>(full_text: &'a str, emitted: &[String]) -> &'a str {
    if emitted.is_empty() {
        return full_text.trim();
    }
    let mut cursor = 0usize;
    for chunk in emitted {
        let rem = full_text[cursor..].trim_start();
        let leading_ws = full_text[cursor..].len() - rem.len();
        cursor += leading_ws;
        if rem.is_empty() {
            return "";
        }
        let target_alnum: Vec<char> = chunk
            .chars()
            .filter(|c| c.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect();
        if target_alnum.is_empty() {
            continue;
        }
        let mut rem_alnum: Vec<(usize, char)> = Vec::new();
        for (b, ch) in rem.char_indices() {
            if ch.is_alphanumeric() {
                let end_b = b + ch.len_utf8();
                for lc in ch.to_lowercase() {
                    rem_alnum.push((end_b, lc));
                }
            }
        }
        if rem_alnum.len() < target_alnum.len().saturating_sub(4) {
            return "";
        }
        // 在预期长度 ±25%（至少 ±12 字符）窗口内寻找 chunk 末尾锚点（最多取最后 10 个字母/汉字）
        let anchor_len = target_alnum.len().min(10);
        let anchor = &target_alnum[target_alnum.len() - anchor_len..];
        let target_len = target_alnum.len();
        let tol = (target_len / 4).max(12);
        let lo = target_len.saturating_sub(tol).max(anchor_len);
        let hi = (target_len + tol).min(rem_alnum.len());

        let mut best_end_idx: Option<(usize, usize)> = None; // (dist_from_target, end_idx_1based)
        if lo <= hi {
            for end_idx in lo..=hi {
                let start_idx = end_idx - anchor_len;
                if rem_alnum[start_idx..end_idx]
                    .iter()
                    .zip(anchor.iter())
                    .all(|((_, rc), tc)| rc == tc)
                {
                    let dist = end_idx.abs_diff(target_len);
                    if best_end_idx.is_none_or(|(d, _)| dist < d) {
                        best_end_idx = Some((dist, end_idx));
                    }
                }
            }
        }
        let chosen_end_idx = best_end_idx
            .map(|(_, idx)| idx)
            .unwrap_or_else(|| target_len.min(rem_alnum.len()));
        let mut byte_adv = rem_alnum[chosen_end_idx - 1].0;
        // 跳过紧跟在句尾词后面的标点与空白
        for (b, ch) in rem[byte_adv..].char_indices() {
            if matches!(
                ch,
                '.' | '?'
                    | '!'
                    | ','
                    | ';'
                    | '。'
                    | '？'
                    | '！'
                    | '，'
                    | '；'
                    | '、'
                    | '"'
                    | '\''
                    | '”'
                    | '’'
                    | '」'
                    | '』'
                    | ')'
                    | '-'
            ) || ch.is_whitespace()
            {
                byte_adv += ch.len_utf8();
                let _ = b;
            } else {
                break;
            }
        }
        cursor += byte_adv;
    }
    full_text[cursor..].trim_start()
}

/// 从当前活跃草稿中提取“已经稳定说完、可以立刻定稿成独立气泡”的前缀句子，
/// 以及保留在草稿框里的当前未说完尾巴。
pub(crate) fn extract_incremental_sentences(remaining: &str) -> (Vec<String>, String) {
    let trimmed = remaining.trim();
    if trimmed.is_empty() {
        return (Vec::new(), String::new());
    }
    let scanned = scan_strong_sentences(trimmed);
    let mut committed: Vec<String> = Vec::new();

    if scanned.len() >= 2 {
        // 只要某个强标点结尾的句子后面还有 >= 16 视觉字符的新内容（说明 ASR 已推进到下一句），
        // 且累积句视觉长度 >= 22，立即将其定稿！
        let mut idx = 0usize;
        let mut pending_prefix = String::new();
        while idx + 1 < scanned.len() {
            let (seg, end_byte, has_punct) = scanned[idx];
            if !has_punct {
                break;
            }
            let tail_after = trimmed[end_byte..].trim();
            if visual_sentence_len(tail_after) < 16 {
                break;
            }
            if !pending_prefix.is_empty() {
                let ascii_join = pending_prefix.chars().last().is_some_and(|c| c.is_ascii())
                    && seg.chars().next().is_some_and(|c| c.is_ascii());
                if ascii_join {
                    pending_prefix.push(' ');
                }
            }
            pending_prefix.push_str(seg);
            idx += 1;
            if visual_sentence_len(&pending_prefix) >= 22 {
                committed.extend(split_overlong_clause(&pending_prefix));
                pending_prefix.clear();
            }
        }
        if !committed.is_empty() {
            let tail_start_idx = idx;
            let rest = if !pending_prefix.is_empty() {
                let mut joined = pending_prefix;
                for (seg, _, _) in &scanned[tail_start_idx..] {
                    let ascii_join = joined.chars().last().is_some_and(|c| c.is_ascii())
                        && seg.chars().next().is_some_and(|c| c.is_ascii());
                    if ascii_join {
                        joined.push(' ');
                    }
                    joined.push_str(seg);
                }
                joined
            } else {
                let prev_end = scanned[tail_start_idx - 1].1;
                trimmed[prev_end..].trim().to_owned()
            };
            return (committed, rest);
        }
    }

    // 无句号但持续连说超过 155 视觉字符：在自然分句逗号/连词处提前定稿前半句，防止草稿越滚越大
    if visual_sentence_len(trimmed) >= 155
        && let Some(split_byte) = find_clause_split_point(trimmed, 70, 35)
    {
        let left = trimmed[..split_byte].trim();
        let right = trimmed[split_byte..].trim();
        if !left.is_empty() && visual_sentence_len(right) >= 30 {
            return (vec![left.to_owned()], right.to_owned());
        }
    }

    (Vec::new(), trimmed.to_owned())
}

/// 将过长的多句连说文本按句末强标点/长分句拆分为多条独立短句，提升实时字幕可读性与 1:1 译文对齐度。
/// 自动规避缩写（Mr./Dr./e.g./U.S.）、小数（3.14）和省略号（...）。
/// CJK 字符按双倍视觉宽度计，确保中/日文长段也能在合理长度拆句。
pub(crate) fn split_long_multi_sentence_text(raw: &str) -> Vec<String> {
    let trimmed = raw.trim();
    if visual_sentence_len(trimmed) < 56 {
        return vec![trimmed.to_owned()];
    }
    let scanned = scan_strong_sentences(trimmed);
    let raw_parts: Vec<String> = scanned.into_iter().map(|(s, _, _)| s.to_owned()).collect();

    if raw_parts.len() <= 1 {
        return split_overlong_clause(trimmed);
    }

    // 合并过短的碎片（视觉宽度 < 14，例如英文 "Right?" 或中文 "好吧。"）到相邻句子，避免碎片化气泡
    let mut merged: Vec<String> = Vec::with_capacity(raw_parts.len());
    for part in raw_parts {
        if let Some(last) = merged.last_mut()
            && (visual_sentence_len(&part) < 14 || visual_sentence_len(last) < 14)
        {
            let sep = if last.chars().last().is_some_and(|c| c.is_ascii())
                && part.chars().next().is_some_and(|c| c.is_ascii())
            {
                " "
            } else {
                ""
            };
            last.push_str(sep);
            last.push_str(&part);
        } else {
            merged.push(part);
        }
    }
    let final_parts: Vec<String> = merged
        .into_iter()
        .flat_map(|s| split_overlong_clause(&s))
        .collect();
    if final_parts.len() <= 1 {
        vec![trimmed.to_owned()]
    } else {
        final_parts
    }
}

#[cfg(test)]
mod tests {
    use super::split_long_multi_sentence_text;

    #[test]
    fn splits_long_multi_sentence_transcripts_and_preserves_abbreviations() {
        let helldivers = "how all three factions are quite different and each and every one of us can have something we like about them. For example, I used to be a huge bot diver, right? But as of recently, I started using the Maxigan on the squids just because I don't know, it just feels so good, you know?";
        let parts = split_long_multi_sentence_text(helldivers);
        assert_eq!(
            parts,
            vec![
                "how all three factions are quite different and each and every one of us can have something we like about them.",
                "For example, I used to be a huge bot diver, right?",
                "But as of recently, I started using the Maxigan on the squids just because I don't know, it just feels so good, you know?",
            ]
        );

        // Short sentences stay combined
        assert_eq!(
            split_long_multi_sentence_text("Hello! How are you today?"),
            vec!["Hello! How are you today?"]
        );

        // Abbreviations, decimals, and ellipses are preserved
        let abbrev = "Dr. Smith flew to the U.S. at 3.5 km altitude on Tuesday morning... It was calm. Then he met Mr. Tanaka in Tokyo for dinner!";
        let abbrev_parts = split_long_multi_sentence_text(abbrev);
        assert_eq!(
            abbrev_parts,
            vec![
                "Dr. Smith flew to the U.S. at 3.5 km altitude on Tuesday morning... It was calm.",
                "Then he met Mr. Tanaka in Tokyo for dinner!",
            ]
        );

        // Long CJK multi-sentence splits cleanly
        let cjk = "今天我们在游戏里打了一整晚的虫族任务，队友配合非常默契。但是到了最后撤离点的时候突然刷出三只泰坦！大家一边跑一边狂笑，差点就没赶上飞船。";
        let cjk_parts = split_long_multi_sentence_text(cjk);
        assert_eq!(
            cjk_parts,
            vec![
                "今天我们在游戏里打了一整晚的虫族任务，队友配合非常默契。",
                "但是到了最后撤离点的时候突然刷出三只泰坦！",
                "大家一边跑一边狂笑，差点就没赶上飞船。",
            ]
        );

        // Overlong 229-char run-on sentence without internal periods splits cleanly at a clause comma
        let runon = "I, I wish they would lean more into that and really think about the narrative and stuff because when the writers and the story really cooks, like again with the Void arc, the Void of Liberty, that's, that was really, really cool.";
        let runon_parts = split_long_multi_sentence_text(runon);
        assert_eq!(runon_parts.len(), 2);
        assert!(runon_parts[0].len() >= 60 && runon_parts[1].len() >= 40);
    }
}
