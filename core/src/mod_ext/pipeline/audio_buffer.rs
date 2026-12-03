use std::collections::VecDeque;

/// Ring-capped audio buffer capturing the active utterance and up to 4 committed
/// utterances awaiting asynchronous final transcript/voiceprint post-processing.
pub(crate) struct UtteranceAudioBuffer {
    sample_rate: u32,
    utterance_audio: Vec<f32>,
    utterance_audio_limit: usize,
    committed_audio: VecDeque<Vec<f32>>,
}

impl UtteranceAudioBuffer {
    pub(crate) fn new(sample_rate: u32) -> Self {
        Self {
            sample_rate,
            utterance_audio: Vec::new(),
            utterance_audio_limit: (sample_rate as usize).saturating_mul(8),
            committed_audio: VecDeque::new(),
        }
    }

    pub(crate) fn push(&mut self, samples: &[f32]) {
        if samples.is_empty() || self.utterance_audio_limit == 0 {
            return;
        }
        self.utterance_audio.extend_from_slice(samples);
        if self.utterance_audio.len() > self.utterance_audio_limit {
            let excess = self.utterance_audio.len() - self.utterance_audio_limit;
            self.utterance_audio.drain(..excess);
        }
    }

    pub(crate) fn commit(&mut self, has_segment: bool) {
        if !has_segment {
            self.utterance_audio.clear();
            return;
        }
        if self.utterance_audio.is_empty() {
            return;
        }
        let buf = std::mem::take(&mut self.utterance_audio);
        if self.committed_audio.len() >= 4 {
            self.committed_audio.pop_front();
        }
        self.committed_audio.push_back(buf);
    }

    pub(crate) fn clear_active(&mut self) {
        self.utterance_audio.clear();
    }

    pub(crate) fn take(&mut self) -> Option<(Vec<f32>, u32)> {
        if let Some(buf) = self.committed_audio.pop_front()
            && !buf.is_empty()
        {
            return Some((buf, self.sample_rate));
        }
        if !self.utterance_audio.is_empty() {
            return Some((std::mem::take(&mut self.utterance_audio), self.sample_rate));
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::UtteranceAudioBuffer;

    #[test]
    fn trims_active_buffer_to_eight_seconds_and_ignores_zero_sample_rate() {
        let mut zero = UtteranceAudioBuffer::new(0);
        zero.push(&[0.5, 0.25]);
        assert!(zero.take().is_none());

        let mut buf = UtteranceAudioBuffer::new(10);
        let samples: Vec<f32> = (0..100).map(|i| i as f32).collect();
        buf.push(&samples);
        let (taken, sr) = buf.take().expect("trimmed audio");
        assert_eq!(sr, 10);
        assert_eq!(taken.len(), 80);
        assert_eq!(taken[0], 20.0);
        assert_eq!(taken[79], 99.0);
    }

    #[test]
    fn commit_caps_fifo_at_four_and_take_prefers_committed_before_active() {
        let mut buf = UtteranceAudioBuffer::new(16_000);
        for i in 1..=5 {
            buf.push(&[i as f32]);
            buf.commit(true);
        }
        buf.push(&[99.0]);
        // Commit(false) clears active without touching committed queue.
        buf.commit(false);
        buf.push(&[100.0]);

        // Oldest (1.0) was evicted when 5th commit pushed; FIFO order is 2, 3, 4, 5, then active 100.
        let mut taken = Vec::new();
        while let Some((samples, sr)) = buf.take() {
            assert_eq!(sr, 16_000);
            taken.push(samples[0]);
        }
        assert_eq!(taken, vec![2.0, 3.0, 4.0, 5.0, 100.0]);
        assert!(buf.take().is_none());
    }

    #[test]
    fn clear_active_discards_trailing_silence_without_touching_committed_queue() {
        let mut buf = UtteranceAudioBuffer::new(16_000);
        // Queue a committed utterance first
        buf.push(&[0.5, 0.6]);
        buf.commit(true);
        // Simulate ServerVad hangover trailing silence pushed into active buffer
        buf.push(&[0.0, 0.0, 0.0]);
        buf.clear_active();
        // Push next real utterance
        buf.push(&[0.9]);

        // Committed utterance stays intact, trailing silence was discarded, next utterance is clean
        assert_eq!(buf.take(), Some((vec![0.5, 0.6], 16_000)));
        assert_eq!(buf.take(), Some((vec![0.9], 16_000)));
        assert!(buf.take().is_none());
    }
}
