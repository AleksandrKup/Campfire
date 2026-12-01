use crate::media_statistics::{
    SendPressureSample, SourceRates, ViewerConnection, VoicePlayoutStatistics,
};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    pub connections: Vec<Connection>,
    pub listeners: Vec<Listener>,
    pub streams: Vec<Stream>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stream {
    pub peer: String,
    pub local: bool,
    pub source: Option<SourceRates>,
    pub pressure: Option<SendPressureSample>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Connection {
    pub peer: String,
    pub network: ViewerConnection,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listener {
    pub peer: String,
    pub reception: Vec<Reception>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reception {
    pub speaker: String,
    pub playout: VoicePlayoutStatistics,
    pub rtt_ms: Option<u32>,
}
