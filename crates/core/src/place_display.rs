//! What the search list shows and what a shared text resolves to: ports web/src/geocode.ts
//! (`localDisplayName`, `searchPlaces`, `reverseGeocode`, `resolveSharedQuery`) and
//! web/src/share-target.ts.

use std::collections::HashSet;
use std::sync::LazyLock;

use regex::Regex;

use crate::place_format::{PlaceKind, js_regex, js_trim};
use crate::place_index::{PlaceHit, PlaceIndex};
use crate::snap::LatLng;

/// The most rows the search list shows, and what the index is asked for (`MAX_LOCAL_RESULTS`).
pub const MAX_PLACE_ROWS: usize = 8;

// Routes listed before an ellipsis; Times Sq serves ten.
const MAX_ROUTE_BULLETS: usize = 4;

/// The glyph a search row leads with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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

/// One row of the search list.
#[derive(Clone, Debug, PartialEq)]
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

// What a rail station is called where "subway station" is not what riders say.
fn station_kind(region: &str) -> &'static str {
    if region == "stl" {
        "MetroLink station"
    } else {
        "subway station"
    }
}

/// A hit's row text; a station lists its routes, since "Bedford Av" is both a street and a station.
pub fn local_display_name(hit: &PlaceHit, region: &str) -> String {
    if hit.kind == PlaceKind::Station {
        let routes: Vec<&str> = hit
            .category
            .as_deref()
            .map(|category| category.split('/').collect())
            .unwrap_or_default();
        let bullets = routes[..routes.len().min(MAX_ROUTE_BULLETS)].join("/");
        let shown = if routes.len() > MAX_ROUTE_BULLETS {
            format!("{bullets}…")
        } else {
            bullets
        };
        let kind = station_kind(region);
        if shown.is_empty() {
            format!("{} — {kind}", hit.name)
        } else {
            format!("{} ({shown}) — {kind}", hit.name)
        }
    } else if hit.label.starts_with(hit.name.as_str()) {
        hit.label.clone()
    } else {
        join_present(&[&hit.name, &hit.label])
    }
}

fn join_present(parts: &[&str]) -> String {
    parts
        .iter()
        .filter(|part| !part.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join(", ")
}

fn glyph_of(hit: &PlaceHit) -> RowGlyph {
    if hit.exact.is_some() {
        RowGlyph::Address
    } else if hit.kind == PlaceKind::Station {
        RowGlyph::Station
    } else if hit.kind == PlaceKind::Street {
        RowGlyph::Street
    } else {
        RowGlyph::Place
    }
}

/// The search list for a query (`searchPlaces`' display rules): at most eight rows, identical
/// texts collapsed to the best ranked, a bare street name listed once.
pub fn place_rows(index: &PlaceIndex, region: &str, text: &str, center: LatLng) -> Vec<PlaceRow> {
    let trimmed = js_trim(text);
    if trimmed.is_empty() {
        return Vec::new();
    }
    let mut rows = Vec::new();
    let mut listed: HashSet<String> = HashSet::new();
    let mut streets: HashSet<String> = HashSet::new();
    for hit in index.query(trimmed, center, MAX_PLACE_ROWS) {
        let display = local_display_name(&hit, region);
        let bare = hit.exact.is_none() && hit.kind == PlaceKind::Street;
        if listed.contains(&display) || (bare && streets.contains(&hit.name)) {
            continue;
        }
        listed.insert(display.clone());
        if bare {
            streets.insert(hit.name.clone());
        }
        rows.push(PlaceRow {
            text: display,
            glyph: glyph_of(&hit),
            lat: hit.lat,
            lng: hit.lng,
            exact: hit.exact,
        });
    }
    rows
}

/// A dropped pin's label (`reverseGeocode`): "{name}, {label}", "near {name}, {label}", or `None`
/// where nothing is near enough.
pub fn reverse_label(index: &PlaceIndex, at: LatLng) -> Option<String> {
    let hit = index.reverse(at)?;
    let name = if hit.at {
        hit.name
    } else {
        format!("near {}", hit.name)
    };
    Some(join_present(&[&name, &hit.label]))
}

// Includes scheme-less `maps.app.goo.gl/AbC123`; requiring the path keeps "St. Mark's Church" out.
static LINK: LazyLock<Regex> = LazyLock::new(|| {
    js_regex(
        r"(?:[a-zA-Z][a-zA-Z0-9+.\-]*://|[wW][wW][wW]\.)[^{S}]+|[a-zA-Z0-9\-]+(?:\.[a-zA-Z0-9\-]+)*\.[a-zA-Z]{2,}/[^{S}]*",
    )
});
static SPACES: LazyLock<Regex> = LazyLock::new(|| js_regex(r"[{S}]+"));
// Cutting a link leaves its neighbors' punctuation doubled; the first stands for the pair.
static DOUBLED: LazyLock<Regex> =
    LazyLock::new(|| js_regex(r"([,;:·—–|\-])(?:[{S}]*[,;:·—–|\-])+[{S}]*"));
static TRIM: LazyLock<Regex> = LazyLock::new(|| js_regex(r"^[{S},;:·—–|\-]+|[{S},;:·—–|\-]+$"));

fn without_links(text: &str) -> String {
    let unlinked = LINK.replace_all(text, " ");
    let spaced = SPACES.replace_all(&unlinked, " ");
    let undoubled = DOUBLED.replace_all(&spaced, "${1} ");
    TRIM.replace_all(&undoubled, "").into_owned()
}

/// The words a share carries, links cut out (`sharedDestinationText`): the text, else the
/// title, else `None` when neither has anything to search.
pub fn shared_destination_text(text: &str, title: &str) -> Option<String> {
    [without_links(text), without_links(title)]
        .into_iter()
        .find(|words| !words.is_empty())
}

/// The whole string, then each comma part in order (`sharedQueries`); not dashes, or
/// "Joe's Pizza — 5 min" matches 5 Minetta Street.
pub fn shared_queries(text: &str) -> Vec<String> {
    let whole = js_trim(text);
    let parts = whole
        .split(',')
        .map(js_trim)
        .filter(|part| !part.is_empty() && *part != whole);
    std::iter::once(whole)
        .chain(parts)
        .filter(|part| !part.is_empty())
        .map(str::to_owned)
        .collect()
}

/// What a shared text resolves to.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SharedDestination {
    /// The words the share carries, links cut out, for the destination field; `None` when there
    /// is nothing to search.
    pub text: Option<String>,
    /// The reading the rows answer: the whole text or one of its comma parts.
    pub query: Option<String>,
    /// That reading's rows.
    pub rows: Vec<PlaceRow>,
    /// The exact door at the top of a reading's rows, routed to without asking.
    pub exact: Option<PlaceRow>,
}

/// [`resolve_shared`] over any search, so a caller can put its cache in front of [`place_rows`].
pub fn resolve_shared_with(
    text: &str,
    title: &str,
    mut search: impl FnMut(&str) -> Vec<PlaceRow>,
) -> SharedDestination {
    let Some(words) = shared_destination_text(text, title) else {
        return SharedDestination::default();
    };
    let mut named: Option<(String, Vec<PlaceRow>)> = None;
    // Every reading is searched so a door wins wherever it sits ("Katz's Delicatessen, 205 E Houston St").
    for query in shared_queries(&words) {
        let rows = search(&query);
        let exact = rows
            .first()
            .filter(|top| top.exact == Some(true) && top.glyph == RowGlyph::Address)
            .cloned();
        if exact.is_some() {
            return SharedDestination {
                text: Some(words),
                query: Some(query),
                rows,
                exact,
            };
        }
        if named.is_none() && !rows.is_empty() {
            named = Some((query, rows));
        }
    }
    let (query, rows) = named.unzip();
    SharedDestination {
        text: Some(words),
        query,
        rows: rows.unwrap_or_default(),
        exact: None,
    }
}

/// A share's destination (`sharedDestinationText`, `sharedQueries`, then `resolveSharedQuery`):
/// the words to show, and the exact door when a reading's top row is one, else the rows of the
/// first reading that has any.
pub fn resolve_shared(
    index: &PlaceIndex,
    region: &str,
    text: &str,
    title: &str,
    center: LatLng,
) -> SharedDestination {
    resolve_shared_with(text, title, |query| {
        place_rows(index, region, query, center)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shared(text: &str, title: &str) -> Option<String> {
        shared_destination_text(text, title)
    }

    #[test]
    fn the_link_a_maps_app_sends_alongside_the_name_is_cut_out() {
        assert_eq!(
            shared(
                "Katz's Delicatessen, 205 E Houston St https://goo.gl/maps/xyz",
                ""
            )
            .as_deref(),
            Some("Katz's Delicatessen, 205 E Houston St")
        );
        assert_eq!(
            shared("Joe's Pizza www.joespizza.com", "").as_deref(),
            Some("Joe's Pizza")
        );
        assert_eq!(
            shared(
                "Prospect Park — https://a.example/x https://b.example/y",
                ""
            )
            .as_deref(),
            Some("Prospect Park")
        );
    }

    #[test]
    fn a_share_with_nothing_to_search_is_nothing_not_an_empty_search() {
        assert_eq!(shared("https://example.com/a-restaurant", ""), None);
        assert_eq!(shared("   ", ""), None);
        assert_eq!(shared("", ""), None);
    }

    #[test]
    fn the_title_answers_when_the_text_is_only_a_link() {
        assert_eq!(
            shared("https://katzs.example", "Katz's Delicatessen").as_deref(),
            Some("Katz's Delicatessen")
        );
        assert_eq!(
            shared("205 E Houston St", "Maps").as_deref(),
            Some("205 E Houston St")
        );
    }

    #[test]
    fn a_name_and_an_address_joined_by_a_comma_are_tried_apart_as_well_as_whole() {
        assert_eq!(
            shared_queries("Katz's Delicatessen, 205 E Houston St"),
            [
                "Katz's Delicatessen, 205 E Houston St",
                "Katz's Delicatessen",
                "205 E Houston St"
            ]
        );
        assert_eq!(
            shared_queries("205 E Houston St, New York"),
            ["205 E Houston St, New York", "205 E Houston St", "New York"]
        );
        assert_eq!(shared_queries("Joe's, Pizza")[0], "Joe's, Pizza");
        assert_eq!(shared_queries("205 E Houston St"), ["205 E Houston St"]);
        assert_eq!(shared_queries("  "), Vec::<String>::new());
    }

    #[test]
    fn a_shortened_link_with_no_scheme_is_a_link_too() {
        assert_eq!(
            shared(
                "Katz's Delicatessen, 205 E Houston St maps.app.goo.gl/AbC123",
                ""
            )
            .as_deref(),
            Some("Katz's Delicatessen, 205 E Houston St")
        );
        assert_eq!(shared("goo.gl/maps/xyz", ""), None);
        assert_eq!(
            shared("St. Mark's Church", "").as_deref(),
            Some("St. Mark's Church")
        );
        assert_eq!(
            shared("Joe's Pizza Co.", "").as_deref(),
            Some("Joe's Pizza Co.")
        );
    }

    #[test]
    fn a_link_cut_out_of_the_middle_does_not_leave_its_punctuation_behind() {
        assert_eq!(
            shared("Café naïve — https://x.example/y — 5 min walk", "").as_deref(),
            Some("Café naïve — 5 min walk")
        );
        assert_eq!(
            shared("Prospect Park, https://a.example/x, Brooklyn", "").as_deref(),
            Some("Prospect Park, Brooklyn")
        );
    }

    #[test]
    fn a_dash_is_not_a_joiner_however_much_it_looks_like_one() {
        // Splitting here would hand the index "5 min", which it answers with 5 Minetta Street.
        assert_eq!(
            shared_queries("Joe's Pizza — 5 min walk"),
            ["Joe's Pizza — 5 min walk"]
        );
    }

    #[test]
    fn a_station_lists_at_most_four_routes() {
        let hit = PlaceHit {
            kind: PlaceKind::Station,
            name: "Times Sq-42 St".to_owned(),
            label: String::new(),
            lat: 0.0,
            lng: 0.0,
            score: 1.0,
            category: Some("1/2/3/7/N/Q/R/W/S".to_owned()),
            exact: None,
        };
        assert_eq!(
            local_display_name(&hit, "nyc"),
            "Times Sq-42 St (1/2/3/7…) — subway station"
        );
        let bare = PlaceHit {
            category: None,
            ..hit
        };
        assert_eq!(
            local_display_name(&bare, "stl"),
            "Times Sq-42 St — MetroLink station"
        );
    }
}
