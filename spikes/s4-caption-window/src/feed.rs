use serde::Serialize;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter};

const SCRIPT: &[(&str, &str)] = &[
    (
        "Okay so for the Q3 roadmap we need to finalize the onboarding flow before the release freeze",
        "Được rồi, với roadmap Q3 chúng ta cần chốt luồng onboarding trước đợt đóng băng phát hành",
    ),
    (
        "Bên mình đã test xong phần thanh toán nhưng còn lỗi timeout khi mạng yếu",
        "Our side has finished testing payments but there is still a timeout bug on weak networks",
    ),
    (
        "Can you share the latency numbers from last week's benchmark with the whole team",
        "Bạn có thể chia sẻ số liệu độ trễ từ benchmark tuần trước với cả team không",
    ),
    (
        "Mình nghĩ nên dời deadline sang thứ Sáu để QA có thêm hai ngày regression",
        "I think we should move the deadline to Friday so QA gets two more days of regression",
    ),
];

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Caption<'a> {
    seq: u64,
    emitted_at_ms: f64,
    source: &'a str,
    translation: &'a str,
    is_final: bool,
}

fn prefix_words(s: &str, n: usize) -> &str {
    match s.match_indices(' ').nth(n.saturating_sub(1)) {
        Some((i, _)) if n > 0 => &s[..i],
        _ if n == 0 => "",
        _ => s,
    }
}

pub fn spawn(app: AppHandle, period: Duration) {
    std::thread::spawn(move || {
        let mut seq = 0u64;
        let mut next = Instant::now();
        for (source, translation) in SCRIPT.iter().cycle() {
            let src_words = source.split(' ').count();
            let tr_words = translation.split(' ').count();
            for shown in 1..=src_words {
                let is_final = shown == src_words;
                let tr_shown = if is_final {
                    tr_words
                } else {
                    shown * tr_words / src_words
                };
                seq += 1;
                let emitted_at_ms = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_secs_f64() * 1000.0)
                    .unwrap_or(0.0);
                let caption = Caption {
                    seq,
                    emitted_at_ms,
                    source: prefix_words(source, shown),
                    translation: prefix_words(translation, tr_shown),
                    is_final,
                };
                if app.emit_to("captions", "caption", caption).is_err() {
                    return;
                }
                next += period;
                let now = Instant::now();
                if next > now {
                    std::thread::sleep(next - now);
                } else {
                    next = now;
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::prefix_words;

    #[test]
    fn prefix_words_cuts_on_word_boundaries() {
        assert_eq!(prefix_words("xin chào mọi người", 0), "");
        assert_eq!(prefix_words("xin chào mọi người", 2), "xin chào");
        assert_eq!(prefix_words("xin chào mọi người", 4), "xin chào mọi người");
        assert_eq!(prefix_words("xin chào", 9), "xin chào");
    }
}
