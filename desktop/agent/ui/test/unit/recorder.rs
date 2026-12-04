use super::*;

#[test]
fn resamples_above_and_below_target_rate() {
    let high = vec![0.5; 48_000];
    let low = vec![0.5; 8_000];
    assert_eq!(resample_to_16k(&high, 48_000).unwrap().len(), 16_000);
    assert_eq!(resample_to_16k(&low, 8_000).unwrap().len(), 16_000);
}

#[test]
fn rejects_empty_and_limits_output() {
    assert!(resample_to_16k(&[], 48_000).is_err());
    let oversized = vec![0i16; MAX_OUTPUT_SAMPLES + 1];
    assert!(encode_wav(&oversized).is_err());
}

#[test]
fn writes_pcm_wav() {
    let wav = encode_wav(&[0, i16::MAX, i16::MIN]).unwrap();
    let reader = hound::WavReader::new(Cursor::new(wav)).unwrap();
    assert_eq!(reader.spec().sample_rate, TARGET_RATE);
    assert_eq!(reader.spec().channels, 1);
    assert_eq!(reader.duration(), 3);
}

#[test]
fn chunks_at_sustained_silence_and_keeps_a_tail() {
    let mut samples = vec![0.2; TARGET_RATE as usize * 2];
    samples.extend(vec![0.0; TARGET_RATE as usize]);
    let (end, next) = dictation_chunk_boundary(&samples, TARGET_RATE, 0).unwrap();
    assert_eq!(end, next);
    assert!(end >= TARGET_RATE as usize * 2);
    assert!(end <= TARGET_RATE as usize * 2 + TARGET_RATE as usize / 5);
}

#[test]
fn bounds_continuous_speech_chunks_with_a_small_overlap() {
    let samples = vec![0.2; TARGET_RATE as usize * 13];
    let (end, next) = dictation_chunk_boundary(&samples, TARGET_RATE, 0).unwrap();
    assert_eq!(end, TARGET_RATE as usize * 12);
    assert_eq!(
        end - next,
        TARGET_RATE as usize * DICTATION_FORCED_OVERLAP_MS / 1000
    );
}

#[test]
fn final_tail_is_split_after_the_last_completed_chunk() {
    let mut speech = vec![0.2; TARGET_RATE as usize * 4];
    speech.extend(vec![0.0; TARGET_RATE as usize]);
    let wav = encode_wav(
        &speech
            .iter()
            .map(|sample| (*sample * i16::MAX as f32) as i16)
            .collect::<Vec<_>>(),
    )
    .unwrap();
    let chunks = split_wav_from_source_sample(&wav, TARGET_RATE, TARGET_RATE as usize * 2)
        .unwrap();
    assert_eq!(chunks.len(), 1);
    let reader = hound::WavReader::new(Cursor::new(&chunks[0])).unwrap();
    assert!(reader.duration() < TARGET_RATE * 3);
    assert!(reader.duration() > TARGET_RATE);
}
