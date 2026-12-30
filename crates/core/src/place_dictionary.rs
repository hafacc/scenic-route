//! The place index's front-coded token dictionary, read as a trie so fuzzy lookup shares
//! edit-distance rows per prefix: ports web/src/search/dictionary.ts.

use crate::place_format::{DICT_BLOCK, RESTART_BYTES};

/// LEB128 reads that never fail: past the end reads as zero, as the decoder has checked the file.
pub(crate) fn read_varint(bytes: &[u8], offset: &mut usize) -> u64 {
    let mut value: u64 = 0;
    let mut scale: u64 = 1;
    loop {
        let byte = bytes.get(*offset).copied().unwrap_or(0);
        *offset += 1;
        value = value.wrapping_add(u64::from(byte & 0x7f).wrapping_mul(scale));
        scale = scale.wrapping_mul(128);
        if byte & 0x80 == 0 {
            return value;
        }
    }
}

/// The zigzag varint's signed value.
pub(crate) fn unzigzag(value: u64) -> i64 {
    if value.is_multiple_of(2) {
        (value / 2) as i64
    } else {
        -((value / 2) as i64) - 1
    }
}

/// Just the index's dictionary regions, so this module doesn't depend on the query code.
#[derive(Clone, Copy)]
pub(crate) struct TokenDictionary<'a> {
    pub bytes: &'a [u8],
    pub restart_start: usize,
    pub token_count: usize,
    pub dict_start: usize,
    pub postings_start: usize,
}

/// A walk over the dictionary's entries; `lcp` is what the entry shares with its predecessor.
pub(crate) struct DictCursor {
    pub token: Vec<u8>,
    pub length: usize,
    pub lcp: usize,
    // Where the bytes this entry does not share with the one before it are.
    tail_start: usize,
    entry: usize,
    pub posting: usize,
    index: usize,
    pub posting_count: usize,
    posting_bytes: usize,
}

impl<'a> TokenDictionary<'a> {
    fn restart(&self, at: usize) -> usize {
        let start = self.restart_start + at;
        self.bytes.get(start..start + 4).map_or(0, |word| {
            u32::from_le_bytes([word[0], word[1], word[2], word[3]]) as usize
        })
    }

    /// A cursor before the first entry of `block`.
    pub fn cursor_at(&self, block: usize) -> DictCursor {
        let restart = block * RESTART_BYTES;
        DictCursor {
            token: vec![0; 64],
            length: 0,
            lcp: 0,
            tail_start: 0,
            entry: self.dict_start + self.restart(restart),
            posting: self.postings_start + self.restart(restart + 4),
            index: block * DICT_BLOCK,
            posting_count: 0,
            posting_bytes: 0,
        }
    }

    /// Moves to the next entry, false at the end; does not assemble the token.
    pub fn step(&self, cursor: &mut DictCursor) -> bool {
        if cursor.index >= self.token_count {
            return false;
        }
        cursor.posting += cursor.posting_bytes;
        let mut reading = cursor.entry;
        let lcp = read_varint(self.bytes, &mut reading) as usize;
        let tail = read_varint(self.bytes, &mut reading) as usize;
        cursor.lcp = lcp;
        cursor.length = lcp + tail;
        cursor.tail_start = reading;
        reading += tail;
        cursor.posting_count = read_varint(self.bytes, &mut reading) as usize;
        cursor.posting_bytes = read_varint(self.bytes, &mut reading) as usize;
        cursor.entry = reading;
        cursor.index += 1;
        true
    }

    /// Writes the entry's tail into the cursor's token; the shared prefix is already there.
    pub fn token(&self, cursor: &mut DictCursor) {
        if cursor.length > cursor.token.len() {
            cursor.token.resize(cursor.length + 64, 0);
        }
        for at in cursor.lcp..cursor.length {
            cursor.token[at] = self
                .bytes
                .get(cursor.tail_start + at - cursor.lcp)
                .copied()
                .unwrap_or(0);
        }
    }

    /// A block's first token, whose tail is the whole token.
    pub fn block_token(&self, block: usize) -> &'a [u8] {
        let mut entry = self.dict_start + self.restart(block * RESTART_BYTES);
        read_varint(self.bytes, &mut entry);
        let tail = read_varint(self.bytes, &mut entry) as usize;
        self.bytes
            .get(entry..entry.saturating_add(tail))
            .unwrap_or_default()
    }
}

/// Below four letters nearly every word is one edit from another ("the": "she", "tea", "th").
pub(crate) const FUZZY_MIN_LENGTH: usize = 4;
/// Two edits of a five-letter word is most of it; two of "delicatessen" is still that word.
pub(crate) const FUZZY_FAR_LENGTH: usize = 7;

/// The edits a word of `length` bytes may be corrected by; zero means don't look.
pub(crate) fn max_edit_distance(length: usize) -> usize {
    if length < FUZZY_MIN_LENGTH {
        0
    } else if length < FUZZY_FAR_LENGTH {
        1
    } else {
        2
    }
}

/// A token some prefix of which is within the allowed edits of the query.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct FuzzyMatch {
    pub postings: usize,
    pub posting_count: usize,
    /// Edits against the token's first `matched_length` bytes; zero when it carries the word as a prefix.
    pub distance: usize,
    /// At least one.
    pub matched_length: usize,
    pub token_length: usize,
}

/// Tokens whose some prefix is within `max_distance` edits of `query`, as the query may be unfinished.
/// Edits are byte insert, delete, substitute or adjacent swap; bytes hold CJK to exact spelling.
pub(crate) fn fuzzy_matches(
    dictionary: &TokenDictionary<'_>,
    query: &[u8],
    max_distance: usize,
) -> Vec<FuzzyMatch> {
    let query_length = query.len();
    let max_distance = max_distance as i32;
    // Distances clamp here: the table only has to tell within from not.
    let unreachable = max_distance + 1;

    // Row `depth` is the query against the token's first `depth` bytes; shared prefixes are measured once.
    let mut rows: Vec<Vec<i32>> = vec![
        (0..=query_length)
            .map(|cell| (cell as i32).min(unreachable))
            .collect(),
    ];

    let mut matches = Vec::new();
    let mut cursor = dictionary.cursor_at(0);
    let mut depth = 0;
    // Prefix lengths where the walk gave up or succeeded; entries still sharing them skip or match unread.
    let mut doomed: Option<usize> = None;
    let mut accepted: Option<usize> = None;
    let mut accepted_distance = 0;

    while dictionary.step(&mut cursor) {
        if let Some(length) = accepted {
            if cursor.lcp >= length {
                matches.push(FuzzyMatch {
                    postings: cursor.posting,
                    posting_count: cursor.posting_count,
                    distance: accepted_distance,
                    matched_length: length,
                    token_length: cursor.length,
                });
                continue;
            }
            accepted = None;
        } else if let Some(length) = doomed {
            if cursor.lcp >= length {
                continue;
            }
            doomed = None;
        }
        // Block starts store lcp 0, so the rows are rebuilt there; at most one token in sixteen.
        depth = depth.min(cursor.lcp);
        dictionary.token(&mut cursor);

        let mut distance = None;
        let mut hopeless = false;
        while depth < cursor.length {
            let token_byte = cursor.token[depth];
            let before_byte = depth.checked_sub(1).map(|before| cursor.token[before]);
            depth += 1;
            if rows.len() == depth {
                rows.push(vec![0; query_length + 1]);
            }
            let (earlier, later) = rows.split_at_mut(depth);
            let previous = &earlier[depth - 1];
            let swapped = depth.checked_sub(2).map(|row| &earlier[row]);
            let row = &mut later[0];
            // Only cells within `max_distance` of the diagonal matter: cell j of row i is ≥ |i − j|.
            let low = 1.max(depth as i64 - i64::from(max_distance)) as usize;
            let high = query_length.min(depth + max_distance as usize);
            row[0] = (depth as i32).min(unreachable);
            // Guard cells beside the band, which later rows read and an earlier token may have left dirty.
            if low >= 2 {
                row[low - 1] = unreachable;
            }
            if high < query_length {
                row[high + 1] = unreachable;
            }
            let mut best = row[0];
            for cell in low..=high {
                let mut value = (previous[cell] + 1)
                    .min(row[cell - 1] + 1)
                    .min(previous[cell - 1] + i32::from(query[cell - 1] != token_byte));
                if let Some(swapped) = swapped
                    && cell >= 2
                    && Some(query[cell - 1]) == before_byte
                    && query[cell - 2] == token_byte
                {
                    value = value.min(swapped[cell - 2] + 1);
                }
                row[cell] = value.min(unreachable);
                best = best.min(row[cell]);
            }
            // The query is spent within distance, so this token and everything under it match.
            if low <= query_length && high == query_length && row[query_length] <= max_distance {
                distance = Some(row[query_length] as usize);
                break;
            }
            // Rows only grow, so nothing carrying these bytes can come back.
            if best > max_distance {
                hopeless = true;
                break;
            }
        }

        if let Some(distance) = distance {
            accepted = Some(depth);
            accepted_distance = distance;
            matches.push(FuzzyMatch {
                postings: cursor.posting,
                posting_count: cursor.posting_count,
                distance,
                matched_length: depth,
                token_length: cursor.length,
            });
        } else if hopeless {
            doomed = Some(depth);
        }
    }
    matches
}

/// The walk's rule for one pair; the two must agree, or a matched word would score as unmatched.
pub(crate) fn reaches_within_edits(query: &[u8], token: &[u8], max_distance: usize) -> bool {
    let max_distance = max_distance as i32;
    let unreachable = max_distance + 1;
    let width = query.len() + 1;
    let mut rows = [vec![0; width], vec![0; width], vec![0; width]];
    for (cell, value) in rows[0].iter_mut().enumerate() {
        *value = (cell as i32).min(unreachable);
    }
    if rows[0][query.len()] <= max_distance {
        return true;
    }
    for depth in 1..=token.len() {
        let [first, second, third] = &mut rows;
        let (row, previous, swapped) = match depth % 3 {
            0 => (first, &*third, &*second),
            1 => (second, &*first, &*third),
            _ => (third, &*second, &*first),
        };
        row[0] = (depth as i32).min(unreachable);
        let mut best = row[0];
        for cell in 1..=query.len() {
            let mut value = (previous[cell] + 1)
                .min(row[cell - 1] + 1)
                .min(previous[cell - 1] + i32::from(query[cell - 1] != token[depth - 1]));
            if depth >= 2
                && cell >= 2
                && query[cell - 1] == token[depth - 2]
                && query[cell - 2] == token[depth - 1]
            {
                value = value.min(swapped[cell - 2] + 1);
            }
            row[cell] = value.min(unreachable);
            best = best.min(row[cell]);
        }
        if row[query.len()] <= max_distance {
            return true;
        }
        if best > max_distance {
            return false;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, HashMap};

    use super::*;
    use crate::place_index::SearchIndex;
    use crate::place_test_files::{SearchDoc, build, place, random};

    fn dictionary_of(tokens: &[String]) -> SearchIndex {
        let docs: Vec<SearchDoc> = tokens
            .iter()
            .enumerate()
            .map(|(at, token)| SearchDoc {
                tokens: vec![token.clone()],
                lat: 40.73 + at as f64 * 1e-4,
                ..place(token)
            })
            .collect();
        build(&docs)
    }

    // The walk reports only where a token's postings are, so that is how a match is named.
    fn tokens_by_postings(index: &SearchIndex) -> HashMap<usize, String> {
        let dictionary = index.dictionary();
        let mut cursor = dictionary.cursor_at(0);
        let mut by_postings = HashMap::new();
        while dictionary.step(&mut cursor) {
            dictionary.token(&mut cursor);
            by_postings.insert(
                cursor.posting,
                String::from_utf8_lossy(&cursor.token[..cursor.length]).into_owned(),
            );
        }
        by_postings
    }

    // Restricted edit distance (no stretch edited twice), written the slow obvious way.
    fn edit_distance(left: &[u8], right: &[u8]) -> usize {
        let mut table = vec![vec![0; right.len() + 1]; left.len() + 1];
        for (row, cells) in table.iter_mut().enumerate() {
            cells[0] = row;
        }
        for (column, cell) in table[0].iter_mut().enumerate() {
            *cell = column;
        }
        for row in 1..=left.len() {
            for column in 1..=right.len() {
                let same = usize::from(left[row - 1] != right[column - 1]);
                let mut best = (table[row - 1][column] + 1)
                    .min(table[row][column - 1] + 1)
                    .min(table[row - 1][column - 1] + same);
                if row >= 2
                    && column >= 2
                    && left[row - 1] == right[column - 2]
                    && left[row - 2] == right[column - 1]
                {
                    best = best.min(table[row - 2][column - 2] + 1);
                }
                table[row][column] = best;
            }
        }
        table[left.len()][right.len()]
    }

    // At least one letter: a query shorter than the distance is within it of every word.
    fn brute_force(query: &[u8], token: &str, max_distance: usize) -> Option<(usize, usize)> {
        let bytes = token.as_bytes();
        (1..=bytes.len()).find_map(|length| {
            let distance = edit_distance(query, &bytes[..length]);
            (distance <= max_distance).then_some((length, distance))
        })
    }

    fn expect_same_as_brute_force(
        index: &SearchIndex,
        tokens: &[String],
        query: &str,
        max_distance: usize,
    ) {
        let bytes = query.as_bytes();
        let by_postings = tokens_by_postings(index);
        let walked: BTreeMap<String, (usize, usize)> =
            fuzzy_matches(&index.dictionary(), bytes, max_distance)
                .into_iter()
                .map(|found| {
                    (
                        by_postings[&found.postings].clone(),
                        (found.matched_length, found.distance),
                    )
                })
                .collect();
        let expected: BTreeMap<String, (usize, usize)> = tokens
            .iter()
            .filter_map(|token| {
                brute_force(bytes, token, max_distance).map(|found| (token.clone(), found))
            })
            .collect();
        assert_eq!(walked, expected, "{query} within {max_distance}");
    }

    fn sorted(tokens: impl IntoIterator<Item = String>) -> Vec<String> {
        let mut tokens: Vec<String> = tokens.into_iter().collect();
        tokens.sort();
        tokens.dedup();
        tokens
    }

    fn mutate(token: &str, next: &mut impl FnMut() -> f64) -> String {
        let token: Vec<char> = token.chars().collect();
        if token.len() < 2 {
            return token.iter().collect();
        }
        let at = (next() * (token.len() - 1) as f64) as usize;
        let kind = (next() * 4.0) as usize;
        let (head, tail) = (&token[..at], &token[at..]);
        let head: String = head.iter().collect();
        match kind {
            0 => format!("{head}x{}", tail[1..].iter().collect::<String>()),
            1 => format!("{head}{}", tail[1..].iter().collect::<String>()),
            2 => format!("{head}x{}", tail.iter().collect::<String>()),
            _ => format!(
                "{head}{}{}{}",
                tail[1],
                tail[0],
                tail[2..].iter().collect::<String>()
            ),
        }
    }

    #[test]
    fn the_walk_finds_exactly_the_words_a_brute_force_count_of_edits_finds() {
        let mut next = random(20_260_825);
        // A small alphabet makes shared prefixes and near misses dense, exercising the pruning.
        let alphabet: Vec<char> = "abcd".chars().collect();
        let letters = |length: usize, next: &mut dyn FnMut() -> f64| -> String {
            (0..length)
                .map(|_| alphabet[(next() * alphabet.len() as f64) as usize])
                .collect()
        };
        let tokens = sorted(
            (0..600)
                .map(|_| {
                    let length = 1 + (next() * 8.0) as usize;
                    letters(length, &mut next)
                })
                .collect::<Vec<_>>(),
        );
        let index = dictionary_of(&tokens);

        for _ in 0..120 {
            // Half are typos of real words; half random, to reach cases a typo never produces.
            let length = 1 + (next() * 8.0) as usize;
            let query = if next() < 0.5 {
                letters(length, &mut next)
            } else {
                let token = &tokens[(next() * tokens.len() as f64) as usize];
                mutate(token, &mut next)
            };
            for max_distance in [1, 2] {
                expect_same_as_brute_force(&index, &tokens, &query, max_distance);
            }
        }
    }

    #[test]
    fn a_run_taken_on_one_accepted_prefix_crosses_the_front_coded_blocks_whole() {
        // Sixty tokens span four blocks, where lcp resets to zero.
        let tokens = sorted(
            (0..60)
                .map(|at| format!("theater{at:03}"))
                .chain(["zulu".to_owned()]),
        );
        let index = dictionary_of(&tokens);
        let matches = fuzzy_matches(&index.dictionary(), b"theatr", 1);
        assert_eq!(matches.len(), 60);
        assert!(matches.iter().all(|found| found.distance == 1));
        expect_same_as_brute_force(&index, &tokens, "theatr", 1);
    }

    #[test]
    fn real_words_are_reached_by_the_ways_a_real_word_is_typed_wrong() {
        let tokens = sorted(
            [
                "delicatessen",
                "delicatessens",
                "pizza",
                "pizzeria",
                "brooklyn",
                "theater",
                "theatre",
                "williamsburg",
            ]
            .map(str::to_owned),
        );
        let index = dictionary_of(&tokens);
        let by_postings = tokens_by_postings(&index);
        let found = |query: &str| -> Vec<String> {
            sorted(
                fuzzy_matches(
                    &index.dictionary(),
                    query.as_bytes(),
                    max_edit_distance(query.len()),
                )
                .into_iter()
                .map(|found| by_postings[&found.postings].clone()),
            )
        };
        assert_eq!(found("delicatesen"), ["delicatessen", "delicatessens"]);
        assert_eq!(found("brooklny"), ["brooklyn"]);
        assert_eq!(found("theatr"), ["theater", "theatre"]);
        assert_eq!(found("izza"), ["pizza"]);
        assert_eq!(max_edit_distance(3), 0);
    }

    #[test]
    fn the_walk_reports_the_fewest_letters_of_a_word_that_the_query_reaches() {
        let tokens = sorted(["pizza", "pizzas", "pizzeria"].map(str::to_owned));
        let index = dictionary_of(&tokens);
        let by_postings = tokens_by_postings(&index);
        let matches: BTreeMap<String, FuzzyMatch> = fuzzy_matches(&index.dictionary(), b"pizzz", 1)
            .into_iter()
            .map(|found| (by_postings[&found.postings].clone(), found))
            .collect();
        // One accepted prefix takes the whole run, but each is reported at its own length.
        assert_eq!(matches.keys().cloned().collect::<Vec<_>>(), tokens);
        for token in &tokens {
            assert_eq!(matches[token].matched_length, 4);
            assert_eq!(matches[token].distance, 1);
            assert_eq!(matches[token].token_length, token.len());
        }
        expect_same_as_brute_force(&index, &tokens, "pizzz", 1);
    }

    #[test]
    fn a_letter_written_in_two_bytes_is_measured_in_the_bytes_it_is_written_in() {
        // Past normalization the walk counts bytes; a half-decoded character must never match.
        let tokens = sorted(["cafe", "cafes", "café", "καφε", "καφές"].map(str::to_owned));
        let index = dictionary_of(&tokens);
        for query in ["cafe", "cafés", "καφε", "kaφe"] {
            for max_distance in [1, 2] {
                expect_same_as_brute_force(&index, &tokens, query, max_distance);
            }
        }
    }
}
