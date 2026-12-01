//! Scaffolding (`sheds`, New York only): each shed standing on the set time's day as a line on
//! the sidewalk it covers, with a point at each end the map rounds off.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use scenic_core::{ShedHistory, shed_day_of, shed_strokes_geojson};

use super::Overlays;
use super::clock::local_clock;
use crate::error::ScenicError;

/// What the sheds keep between calls: each region's parsed shed file and the last day's GeoJSON.
#[derive(Default)]
pub(super) struct ShedState {
    histories: Mutex<HashMap<String, Option<Arc<ShedHistory>>>>,
    features: Mutex<Option<DayFeatures>>,
}

// The region and shed day features were made for, and the features.
type DayFeatures = (String, i64, Option<Vec<u8>>);

impl ShedState {
    /// Drops every parsed shed file and the day's features.
    pub(super) fn forget(&self) {
        self.histories
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
        *self.features.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }
}

impl Overlays {
    /// A region's shed file (`sheds/<region>/sheds.tsv`) parsed, or `None` where the deploy has
    /// none; read once per feed pointer.
    pub(super) fn shed_history(
        &self,
        region: &str,
    ) -> Result<Option<Arc<ShedHistory>>, ScenicError> {
        let version = self.forget_moved_feeds();
        let kept = self
            .sheds
            .histories
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(region)
            .cloned();
        if let Some(kept) = kept {
            Ok(kept)
        } else {
            let history = match self.files.read(format!("sheds/{region}/sheds.tsv"))? {
                Some(bytes) => Some(Arc::new(ShedHistory::parse(&String::from_utf8_lossy(
                    &bytes,
                ))?)),
                None => None,
            };
            let mut histories = self
                .sheds
                .histories
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if self.feeds_current(version) {
                histories.insert(region.to_owned(), history.clone());
            }
            Ok(history)
        }
    }

    /// The sheds standing in a region on the set time's local day, as FeatureCollection bytes;
    /// `None` when none stands, or the graph or shed file is missing or from another build.
    pub(super) fn sheds_features(&self, region: &str) -> Result<Option<Vec<u8>>, ScenicError> {
        let Some(info) = self.regions.iter().find(|info| info.id == region) else {
            return Ok(None);
        };
        let version = self.forget_moved_feeds();
        let day = shed_day_of(&local_clock(&info.time_zone, self.epoch_ms()));
        let kept = self
            .sheds
            .features
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .filter(|(kept_region, kept_day, _)| kept_region == region && *kept_day == day)
            .map(|(_, _, features)| features.clone());
        if let Some(features) = kept {
            Ok(features)
        } else if let (Some(graph), Some(history)) =
            (self.graph(region)?, self.shed_history(region)?)
        {
            let features = shed_strokes_geojson(&graph, &history, day)
                .map(|collection| serde_json::to_vec(&collection))
                .transpose()
                .map_err(|error| ScenicError::Decode {
                    reason: error.to_string(),
                })?;
            let mut kept = self
                .sheds
                .features
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if self.feeds_current(version) {
                *kept = Some((region.to_owned(), day, features.clone()));
            }
            Ok(features)
        } else {
            Ok(None)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::super::Overlays;
    use super::super::tests::{Files, regions};
    use crate::store::tests::{self as store, BASE, Fixture, HOUR};

    #[test]
    fn no_sheds_without_the_graph_and_the_shed_file() {
        let files = Arc::new(Files {
            found: Vec::new(),
            reads: Default::default(),
        });
        let overlays = Overlays::new(files, regions(), Vec::new());
        overlays.set_time(1_781_550_000_000);
        assert_eq!(
            overlays.features("sheds".to_owned(), "nyc".to_owned()),
            Ok(None)
        );
        // San Francisco offers no scaffolding.
        assert_eq!(
            overlays.features("sheds".to_owned(), "sf".to_owned()),
            Ok(None)
        );
    }

    #[test]
    fn a_new_feed_pointer_reads_the_shed_file_again() {
        let fixture = Fixture::new("sheds-feeds", &[], &[("sheds/nyc", "s1")]);
        let overlays =
            Overlays::over_store(Arc::clone(&fixture.store), store::regions(), Vec::new());
        let url = |hash: &str| format!("{BASE}d/{hash}/sheds/nyc/sheds.tsv");
        assert!(matches!(overlays.shed_history("nyc"), Ok(None)));
        assert!(matches!(overlays.shed_history("nyc"), Ok(None)));
        assert_eq!(fixture.fake.count_of(&url("s1")), 1);

        fixture.fake.serve(
            &store::feeds_url(),
            200,
            &store::feed_pointer(&[("sheds/nyc", "s2")]),
        );
        fixture.store.refresh(fixture.advance(HOUR));
        assert!(matches!(overlays.shed_history("nyc"), Ok(None)));
        assert_eq!(fixture.fake.count_of(&url("s2")), 1);
    }
}
