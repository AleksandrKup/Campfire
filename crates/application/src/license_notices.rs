//! Read model for the bundled third-party license catalog.

use serde::Deserialize;

#[derive(Deserialize)]
pub struct Catalog {
    pub packages: Vec<Package>,
    texts: Vec<Document>,
    reference_licenses: Vec<ReferenceLicense>,
}

impl Catalog {
    pub fn text(&self, notice: &Notice) -> Option<&str> {
        self.texts
            .iter()
            .find(|document| document.sha256 == notice.sha256)
            .map(|document| document.text.as_str())
    }

    pub fn reference(&self, identifier: &str) -> Option<&ReferenceLicense> {
        self.reference_licenses
            .iter()
            .find(|license| license.identifier == identifier)
    }
}

#[derive(Deserialize)]
pub struct Package {
    pub name: String,
    pub version: String,
    pub license_expression: Option<String>,
    pub declared_authors: Vec<String>,
    pub authors_url: Option<String>,
    pub source_url: Option<String>,
    pub notices: Vec<Notice>,
    pub reference_license_ids: Vec<String>,
}

#[derive(Deserialize)]
pub struct Notice {
    pub path: String,
    pub kind: Origin,
    pub origin_url: Option<String>,
    sha256: String,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    Packaged,
    Upstream,
}

#[derive(Deserialize)]
struct Document {
    sha256: String,
    text: String,
}

#[derive(Deserialize)]
pub struct ReferenceLicense {
    pub identifier: String,
    pub origin_url: String,
    pub text: String,
}
