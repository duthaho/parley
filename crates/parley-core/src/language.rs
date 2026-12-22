//! Per-segment LID: provider metadata first, then bounded local VI/EN detection.
use lingua::{Language, LanguageDetector, LanguageDetectorBuilder};
use parley_provider_api::{LanguageIdSupport, LanguageTag, SttToken};
use std::collections::BTreeMap;

pub struct LanguageId {
    detector: Option<LanguageDetector>,
}
pub struct Identified {
    pub language: Option<LanguageTag>,
    pub confidence: Option<f32>,
    pub origin: Option<String>,
}
fn base(tag: &LanguageTag) -> &str {
    tag.as_str().split('-').next().unwrap_or(tag.as_str())
}
pub fn same_language(a: &LanguageTag, b: &LanguageTag) -> bool {
    base(a).eq_ignore_ascii_case(base(b))
}
impl LanguageId {
    pub fn new(hints: &[LanguageTag]) -> Self {
        let supported = hints
            .iter()
            .all(|h| base(h).eq_ignore_ascii_case("en") || base(h).eq_ignore_ascii_case("vi"));
        let candidates: Vec<_> = [Language::English, Language::Vietnamese]
            .into_iter()
            .filter(|l| {
                hints.is_empty()
                    || hints
                        .iter()
                        .any(|h| base(h).eq_ignore_ascii_case(&l.iso_code_639_1().to_string()))
            })
            .collect();
        Self {
            detector: if !supported || candidates.is_empty() {
                None
            } else {
                Some(LanguageDetectorBuilder::from_languages(&candidates).build())
            },
        }
    }
    pub fn identify(
        &self,
        text: &str,
        support: &LanguageIdSupport,
        language: Option<LanguageTag>,
        confidence: Option<f32>,
        tokens: Option<&[SttToken]>,
    ) -> Identified {
        let confidence = confidence.filter(|c| c.is_finite() && (0.0..=1.0).contains(c));
        if !matches!(support, LanguageIdSupport::None) {
            if let Some(language) = language {
                return Identified {
                    language: Some(language),
                    confidence,
                    origin: Some("provider".into()),
                };
            }
            if matches!(support, LanguageIdSupport::PerToken) {
                let mut votes = BTreeMap::<String, usize>::new();
                for token in tokens.unwrap_or_default() {
                    if let Some(l) = &token.language {
                        *votes.entry(l.as_str().into()).or_default() +=
                            token.text.chars().filter(|c| c.is_alphanumeric()).count();
                    }
                }
                if let Some((lang, _)) = votes
                    .into_iter()
                    .filter(|(_, n)| *n > 0)
                    .max_by_key(|(_, n)| *n)
                {
                    return Identified {
                        language: LanguageTag::parse(&lang).ok(),
                        confidence: None,
                        origin: Some("provider".into()),
                    };
                }
            }
        }
        if let Some(detector) = &self.detector
            && let Some(language) = detector.detect_language_of(text)
        {
            return Identified {
                language: LanguageTag::parse(&language.iso_code_639_1().to_string().to_lowercase())
                    .ok(),
                confidence: Some(detector.compute_language_confidence(text, language) as f32),
                origin: Some("fallback".into()),
            };
        }
        Identified {
            language: None,
            confidence: None,
            origin: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn tag(s: &str) -> LanguageTag {
        LanguageTag::parse(s).unwrap()
    }
    #[test]
    fn fallback_code_switching_segments_exceeds_95_percent() {
        let detector = LanguageId::new(&[tag("vi"), tag("en")]);
        // Regression text set, not the held-out acoustic benchmark.
        let cases = [
            ("vi", "Chúng ta cần hoàn thành bản báo cáo trong tuần này."),
            (
                "en",
                "We should finish the report before the meeting tomorrow.",
            ),
            ("vi", "Tôi sẽ gửi tài liệu cho mọi người sau cuộc họp."),
            ("en", "Please send the updated document to the entire team."),
            ("vi", "Khách hàng đã xác nhận yêu cầu mới của dự án."),
            ("en", "The customer confirmed the new project requirements."),
            ("vi", "Nhóm phát triển đang kiểm tra chất lượng âm thanh."),
            ("en", "The development team is checking the audio quality."),
            ("vi", "Cảm ơn mọi người đã tham gia buổi thảo luận hôm nay."),
            ("en", "Thank you everyone for joining the discussion today."),
            ("vi", "Chúng tôi sẽ triển khai tính năng này vào ngày mai."),
            ("en", "We will release this feature tomorrow morning."),
            ("vi", "Bạn có thể giải thích rõ hơn về vấn đề này không?"),
            ("en", "Could you explain this issue in more detail?"),
            ("vi", "Thời gian phản hồi của hệ thống đã được cải thiện."),
            ("en", "The response time of the system has improved."),
            ("vi", "Cuộc họp tiếp theo sẽ diễn ra vào thứ hai."),
            ("en", "Our next meeting will take place on Monday."),
            ("vi", "Tôi cần thêm thời gian để hoàn thành công việc."),
            ("en", "I need more time to complete this task."),
        ];
        let correct = cases
            .iter()
            .filter(|(expected, text)| {
                let result = detector.identify(text, &LanguageIdSupport::None, None, None, None);
                assert_eq!(result.origin.as_deref(), Some("fallback"));
                result
                    .language
                    .as_ref()
                    .is_some_and(|l| l.as_str() == *expected)
            })
            .count();
        assert!(
            correct * 100 >= cases.len() * 95,
            "{correct}/{}",
            cases.len()
        );
    }
    #[test]
    fn provider_and_token_votes_override_fallback_and_invalid_confidence_is_dropped() {
        let detector = LanguageId::new(&[tag("en"), tag("vi")]);
        let result = detector.identify(
            "English words",
            &LanguageIdSupport::PerSegment,
            Some(tag("vi")),
            Some(f32::NAN),
            None,
        );
        assert_eq!(result.language, Some(tag("vi")));
        assert_eq!(result.origin.as_deref(), Some("provider"));
        assert_eq!(result.confidence, None);
        let tokens = vec![
            SttToken {
                text: "Cuộc họp ngày mai".into(),
                start_ms: 0,
                end_ms: 20,
                language: Some(tag("vi")),
                confidence: None,
            },
            SttToken {
                text: "API".into(),
                start_ms: 20,
                end_ms: 40,
                language: Some(tag("en")),
                confidence: None,
            },
        ];
        let result = detector.identify(
            "ignored",
            &LanguageIdSupport::PerToken,
            None,
            None,
            Some(&tokens),
        );
        assert_eq!(result.language, Some(tag("vi")));
        assert!(same_language(&tag("en-US"), &tag("en")));
    }
    #[test]
    fn single_candidate_empty_text_and_unsupported_languages_do_not_panic() {
        for hints in [vec![tag("vi")], vec![tag("fr")], vec![]] {
            let detector = LanguageId::new(&hints);
            assert!(
                detector
                    .identify("", &LanguageIdSupport::None, None, None, None)
                    .language
                    .is_none()
            );
        }
    }
}
