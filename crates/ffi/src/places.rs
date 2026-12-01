//! Place search for the search fields, dropped pins and shared texts: one region's index, read
//! through the store.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, PoisonError};

use scenic_core as engine;

use crate::error::ScenicError;
use crate::records::LatLng;
use crate::store::{ProgressListener, Store};

// Only searches are cached; naming a point is cheaper to redo than to keep.
const MAX_CACHED_ANSWERS: usize = 200;

/// The glyph a search row leads with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum RowGlyph {
    /// A house number: a house.
    Address,
    /// A station: a train, in subway blue.
    Station,
    /// A street: a signpost.
    Street,
    /// Anything else: a place pin.
    Place,
}

impl From<engine::RowGlyph> for RowGlyph {
    fn from(glyph: engine::RowGlyph) -> Self {
        match glyph {
            engine::RowGlyph::Address => Self::Address,
            engine::RowGlyph::Station => Self::Station,
            engine::RowGlyph::Street => Self::Street,
            engine::RowGlyph::Place => Self::Place,
        }
    }
}

/// One row of the search list.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct PlaceRow {
    /// The one line the row shows, and the label a picked row gives its pin.
    pub text: String,
    /// The glyph before it.
    pub glyph: RowGlyph,
    /// Degrees north.
    pub lat: f64,
    /// Degrees east.
    pub lng: f64,
    /// Whether the door found is the number typed; `None` for anything but a house number.
    pub exact: Option<bool>,
}

impl From<engine::PlaceRow> for PlaceRow {
    fn from(row: engine::PlaceRow) -> Self {
        Self {
            text: row.text,
            glyph: row.glyph.into(),
            lat: row.lat,
            lng: row.lng,
            exact: row.exact,
        }
    }
}

/// What a shared text resolves to.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct SharedDestination {
    /// The words for the destination field, links cut out; `None` when there is nothing to search.
    pub text: Option<String>,
    /// The reading the rows answer: the whole text or one of its comma parts.
    pub query: Option<String>,
    /// That reading's rows, for the search view when there is no exact door.
    pub rows: Vec<PlaceRow>,
    /// The typed door, when it tops a reading's rows: route to it without asking.
    pub exact: Option<PlaceRow>,
}

// The last answers, oldest first out; a repeat does not move an answer up, as on the web.
#[derive(Default)]
struct Answers {
    order: VecDeque<String>,
    rows: HashMap<String, Vec<engine::PlaceRow>>,
}

/// One region's place search: the search list's rows, dropped pins' names and shared texts.
///
/// Open it off the main thread (NYC decodes in about a tenth of a second on a Mac) once a region
/// is current, and keep it while the region stays current. Queries are synchronous and take
/// milliseconds; the last 200 answers are kept, keyed by text and the center rounded to 0.01°.
#[derive(uniffi::Object)]
pub struct PlaceSearch {
    region: String,
    index: engine::PlaceIndex,
    answers: Mutex<Answers>,
}

impl PlaceSearch {
    fn cached_rows(&self, text: &str, center: engine::LatLng) -> Vec<engine::PlaceRow> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Vec::new();
        }
        // Ranking depends on the center, so it's in the key, rounded to ~1 km so panning keeps the cache.
        let key = format!("{trimmed}@{:.2},{:.2}", center.lat, center.lng);
        let mut answers = self.answers.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(rows) = answers.rows.get(&key) {
            rows.clone()
        } else {
            let rows = engine::place_rows(&self.index, &self.region, text, center);
            if answers.rows.len() >= MAX_CACHED_ANSWERS
                && let Some(oldest) = answers.order.pop_front()
            {
                answers.rows.remove(&oldest);
            }
            answers.order.push_back(key.clone());
            answers.rows.insert(key, rows.clone());
            rows
        }
    }
}

#[uniffi::export]
impl PlaceSearch {
    /// Reads `region`'s two index files (`search/<region>.bin.gz`, `addresses/<region>.bin.gz`)
    /// through the store, fetching them if absent, and decodes them.
    #[uniffi::constructor]
    pub fn open(
        store: Arc<Store>,
        region: String,
        progress: Option<Arc<dyn ProgressListener>>,
    ) -> Result<Arc<Self>, ScenicError> {
        let read = |path: String| -> Result<Vec<u8>, ScenicError> {
            let Some(file) = store.file(path.clone(), progress.clone())? else {
                return Err(ScenicError::Fetch {
                    path,
                    reason: "the data has no such file".to_owned(),
                });
            };
            std::fs::read(&file).map_err(|error| ScenicError::Read {
                path: file,
                reason: error.to_string(),
            })
        };
        let search = read(format!("search/{region}.bin.gz"))?;
        let addresses = read(format!("addresses/{region}.bin.gz"))?;
        Ok(Arc::new(Self {
            index: engine::PlaceIndex::decode(&search, &addresses)?,
            region,
            answers: Mutex::default(),
        }))
    }

    /// The search list for what was typed, ranked from `center` (the map's center while it is
    /// inside the region, else the region's center); empty for fewer than two letters or digits.
    pub fn rows(&self, text: String, center: LatLng) -> Vec<PlaceRow> {
        self.cached_rows(&text, center.into())
            .into_iter()
            .map(PlaceRow::from)
            .collect()
    }

    /// A dropped pin's name: "{door}, {borough}", "{place}, …", "near {street}, …", or `None`
    /// where nothing is near enough, and the pin stays "Dropped pin".
    pub fn reverse_label(&self, at: LatLng) -> Option<String> {
        engine::reverse_label(&self.index, at.into())
    }

    /// What a shared text (Android's `EXTRA_TEXT`, with `EXTRA_SUBJECT` as the title) resolves to:
    /// the words for the destination field, and the exact door to route to without asking, else
    /// the rows of the first reading that has any.
    pub fn resolve_shared(
        &self,
        text: String,
        title: Option<String>,
        center: LatLng,
    ) -> SharedDestination {
        let center = center.into();
        let found =
            engine::resolve_shared_with(&text, title.as_deref().unwrap_or_default(), |query| {
                self.cached_rows(query, center)
            });
        SharedDestination {
            text: found.text,
            query: found.query,
            rows: found.rows.into_iter().map(PlaceRow::from).collect(),
            exact: found.exact.map(PlaceRow::from),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::public_store::PublicStore;

    #[test]
    fn a_region_without_an_index_is_an_error_naming_the_file() {
        let Some(public) = PublicStore::open("atlantis", Vec::new()) else {
            eprintln!("atlantis: skipped, no web/public");
            return;
        };
        let Err(error) = PlaceSearch::open(public.store.clone(), "atlantis".to_owned(), None)
        else {
            panic!("opened a region with no files");
        };
        assert_eq!(
            error,
            ScenicError::Fetch {
                path: "search/atlantis.bin.gz".to_owned(),
                reason: "the data has no such file".to_owned(),
            }
        );
    }

    #[test]
    fn st_louis_answers_its_search_fields_pins_and_shares() {
        let Some(public) = PublicStore::open("stl-search", Vec::new()) else {
            eprintln!("stl: skipped, no web/public");
            return;
        };
        let Ok(search) = PlaceSearch::open(public.store.clone(), "stl".to_owned(), None) else {
            eprintln!("stl: skipped, no search files");
            return;
        };
        let center = LatLng {
            lat: 38.6424,
            lng: -90.258,
        };
        let rows = search.rows("Forest Park DeBaliviere".to_owned(), center);
        assert_eq!(
            rows.first()
                .map(|row| (row.glyph, row.text.starts_with("Forest Park DeBaliviere"))),
            Some((RowGlyph::Station, true))
        );
        assert!(rows[0].text.ends_with("— MetroLink station"));
        // The cache answers a repeat with the same rows.
        assert_eq!(
            search.rows(" Forest Park DeBaliviere ".to_owned(), center),
            rows
        );
        assert!(search.rows("F".to_owned(), center).is_empty());

        let named = search.reverse_label(LatLng {
            lat: 38.645,
            lng: -90.261,
        });
        assert!(named.is_some_and(|label| !label.is_empty()));

        let shared = search.resolve_shared(
            "Somewhere, 4651 Maryland Ave https://maps.app.goo.gl/AbC123".to_owned(),
            None,
            center,
        );
        assert_eq!(shared.text.as_deref(), Some("Somewhere, 4651 Maryland Ave"));
        assert_eq!(shared.query.as_deref(), Some("4651 Maryland Ave"));
        assert!(
            shared
                .exact
                .is_some_and(|row| row.text.starts_with("4651 Maryland Avenue"))
        );
    }
}
