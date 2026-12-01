//! Real street chunks against the web's decoder: `tests/data/streets/<x>-<y>.json` is what
//! `web/src/streets/chunk.ts` decoded from the `.bin` beside it.

use std::fs;
use std::path::Path;

use scenic_core::decode_street_chunk;
use serde_json::Value;

#[test]
fn chunks_decode_as_the_web_decodes_them() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/streets");
    for name in ["1019-1569", "1204-1540"] {
        let segments =
            decode_street_chunk(&fs::read(dir.join(format!("{name}.bin"))).expect("a chunk"))
                .expect("decodes");
        let expected: Value =
            serde_json::from_slice(&fs::read(dir.join(format!("{name}.json"))).expect("JSON"))
                .expect("parses");
        let expected = expected.as_array().expect("segments");
        assert_eq!(segments.len(), expected.len(), "{name}");
        for (segment, theirs) in segments.iter().zip(expected) {
            let floats = |key: &str| -> Vec<f64> {
                theirs[key]
                    .as_array()
                    .expect("an array")
                    .iter()
                    .map(|value| value.as_f64().expect("a number"))
                    .collect()
            };
            assert_eq!(segment.lngs, floats("lngs"), "{name}");
            assert_eq!(segment.lats, floats("lats"), "{name}");
            let densities: Vec<u8> = floats("densities")
                .into_iter()
                .map(|value| value as u8)
                .collect();
            assert_eq!(segment.densities, densities, "{name}");
            assert_eq!(
                segment.offset_meters,
                theirs["offsetMeters"].as_f64().expect("meters")
            );
            assert_eq!(
                segment.stranded,
                theirs["stranded"].as_bool().expect("a flag")
            );
        }
    }
}
