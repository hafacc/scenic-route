//! Where the app finds the map's data: the deploy's unit map.

use scenic_core as engine;

use crate::error::ScenicError;

/// The URLs to read the unit map from, in order; use the first that answers.
#[uniffi::export]
pub fn data_index_urls() -> Vec<String> {
    engine::data_index_urls()
}

/// The data generation this core reads.
#[uniffi::export]
pub fn data_generation() -> u32 {
    engine::DATA_GENERATION
}

/// A deploy's unit map, read from the first of [`data_index_urls`] that answers.
#[derive(Debug, uniffi::Object)]
pub struct DataIndex(engine::DataIndex);

#[uniffi::export]
impl DataIndex {
    /// Reads the unit map's JSON.
    #[uniffi::constructor]
    pub fn new(json: Vec<u8>) -> Result<Self, ScenicError> {
        Ok(Self(engine::DataIndex::parse(&json)?))
    }

    /// A data file's URL; `None` when this deploy has no such file.
    pub fn url(&self, path: String) -> Option<String> {
        self.0.url(&path)
    }

    /// Where the file is kept, `d/<hash>/<path>`, under the app's cache folder; `None` as for `url`.
    pub fn hashed_path(&self, path: String) -> Option<String> {
        self.0.hashed_path(&path)
    }
}
