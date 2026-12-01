#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fingerprints {
    pub peer: Option<String>,
    pub room: Option<String>,
    pub contact: Option<String>,
}
