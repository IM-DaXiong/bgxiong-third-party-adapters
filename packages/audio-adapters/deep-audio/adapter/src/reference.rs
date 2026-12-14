#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeepAudioVoiceTarget {
    SentenceReference { sentence_uuid: String },
    TrainedRvcModel { model_uuid: String },
}
