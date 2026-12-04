use super::*;

#[test]
fn stale_voice_completion_does_not_end_current_processing() {
    let mut state = VoiceState {
        generation: 8,
        phase: VoicePhase::Processing {
            generation: 8,
            mode: VoiceMode::Draft,
            partial_text: String::new(),
            held_ms: 0,
        },
        abort: None,
    };
    assert!(!state.finish(7));
    assert!(state.is_processing());
    assert!(state.finish(8));
    assert!(!state.is_active());
}

#[test]
fn dictation_completion_retains_its_target_and_rejects_stale_results() {
    let mut state = VoiceState {
        generation: 3,
        phase: VoicePhase::Processing {
            generation: 3,
            mode: VoiceMode::Dictation,
            partial_text: "partial".into(),
            held_ms: 900,
        },
        abort: None,
    };
    assert!(state.is_dictation());
    assert!(state.is_ptt());
    assert!(!state.auto_send());
    assert!(state.finish_meta(2).is_none());
    assert_eq!(
        state.finish_meta(3),
        Some((VoiceMode::Dictation, 900, "partial".into()))
    );
    assert!(state.finish_meta(3).is_none());
}

#[test]
fn joins_chunk_transcripts_without_repeating_the_overlap() {
    let mut english = "The quick brown fox".to_string();
    let delta = append_transcript_delta(&mut english, "brown fox jumps");
    assert_eq!(delta, " jumps");
    assert_eq!(english, "The quick brown fox jumps");

    let mut chinese = "请打开设置页面".to_string();
    let delta = append_transcript_delta(&mut chinese, "设置页面并向下滚动");
    assert_eq!(delta, "并向下滚动");
    assert_eq!(chinese, "请打开设置页面并向下滚动");
}

#[test]
fn final_dictation_only_returns_text_not_already_inserted() {
    assert_eq!(
        uninserted_transcript("The quick brown fox", "The quick brown fox jumps"),
        Some(" jumps")
    );
    assert_eq!(uninserted_transcript("already inserted", "changed transcript"), None);
}
