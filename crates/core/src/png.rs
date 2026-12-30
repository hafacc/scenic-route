//! Uncompressed PNG, the cheapest image MapLibre decodes on every platform.

const SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n'];

// The stored-block size miniz_oxide writes at level 0, kept so the bytes match what flate2 made.
const STORED_BLOCK: usize = 31_745;

// zlib's header for deflate with a 32 KiB window at the fastest level.
const ZLIB_HEADER: [u8; 2] = [0x78, 0x01];

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    out.extend_from_slice(&crc32fast::hash(&out[start..]).to_be_bytes());
}

/// Encodes straight (not premultiplied) RGBA rows as a PNG with stored, uncompressed blocks.
pub fn encode_png(width: usize, height: usize, rgba: &[u8]) -> Vec<u8> {
    assert_eq!(
        rgba.len(),
        width * height * 4,
        "RGBA bytes for {width}x{height}"
    );
    let row_bytes = width * 4;
    let raw_len = height * (row_bytes + 1);
    // The last block is short, and empty when the rows fill the others exactly, as miniz's is.
    let blocks = raw_len / STORED_BLOCK + 1;
    let idat_len = ZLIB_HEADER.len() + blocks * 5 + raw_len + 4;
    let mut out = Vec::with_capacity(SIGNATURE.len() + 25 + 12 + idat_len + 12);
    out.extend_from_slice(&SIGNATURE);

    let mut header = [0; 13];
    header[..4].copy_from_slice(&(width as u32).to_be_bytes());
    header[4..8].copy_from_slice(&(height as u32).to_be_bytes());
    // 8 bits per channel, RGBA, deflate, adaptive filtering, no interlace
    header[8..].copy_from_slice(&[8, 6, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &header);

    out.extend_from_slice(&(idat_len as u32).to_be_bytes());
    let idat_start = out.len();
    out.extend_from_slice(b"IDAT");
    out.extend_from_slice(&ZLIB_HEADER);
    let mut adler = simd_adler32::Adler32::new();
    // Each row behind its filter byte, type 0: the row as it is.
    let mut pieces = rgba
        .chunks_exact(row_bytes)
        .flat_map(|row| [&[0u8][..], row]);
    let mut piece: &[u8] = &[];
    let mut remaining = raw_len;
    for block in 0..blocks {
        let length = remaining.min(STORED_BLOCK);
        remaining -= length;
        out.push(u8::from(block + 1 == blocks));
        out.extend_from_slice(&(length as u16).to_le_bytes());
        out.extend_from_slice(&(!(length as u16)).to_le_bytes());
        let block_start = out.len();
        let mut left = length;
        while left > 0 {
            if piece.is_empty() {
                piece = pieces.next().expect("the rows fill every block");
            }
            let taken = left.min(piece.len());
            out.extend_from_slice(&piece[..taken]);
            piece = &piece[taken..];
            left -= taken;
        }
        adler.write(&out[block_start..]);
    }
    out.extend_from_slice(&adler.finish().to_be_bytes());
    let crc = crc32fast::hash(&out[idat_start..]);
    out.extend_from_slice(&crc.to_be_bytes());

    chunk(&mut out, b"IEND", &[]);
    out
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use flate2::Compression;
    use flate2::write::ZlibEncoder;

    use super::*;

    // The encoder this replaced, through flate2 at level 0.
    fn encode_with_flate2(width: usize, height: usize, rgba: &[u8]) -> Vec<u8> {
        let mut header = Vec::with_capacity(13);
        header.extend_from_slice(&(width as u32).to_be_bytes());
        header.extend_from_slice(&(height as u32).to_be_bytes());
        header.extend_from_slice(&[8, 6, 0, 0, 0]);
        let mut zlib = ZlibEncoder::new(Vec::new(), Compression::none());
        for row in rgba.chunks_exact(width * 4) {
            zlib.write_all(&[0]).expect("a Vec");
            zlib.write_all(row).expect("a Vec");
        }
        let data = zlib.finish().expect("a Vec");
        let mut out = Vec::new();
        out.extend_from_slice(&SIGNATURE);
        chunk(&mut out, b"IHDR", &header);
        chunk(&mut out, b"IDAT", &data);
        chunk(&mut out, b"IEND", &[]);
        out
    }

    #[test]
    fn the_bytes_are_flate2s() {
        // Tiles at each ratio, a small odd one, one row, and raw sizes of exactly one and two
        // stored blocks (5 and 10 rows of 1587 pixels).
        for (width, height) in [
            (256, 256),
            (512, 512),
            (768, 768),
            (100, 37),
            (1, 1),
            (20_000, 1),
            (1587, 5),
            (1587, 10),
        ] {
            let rgba: Vec<u8> = (0..width * height * 4)
                .map(|index| (index * 7 % 251) as u8)
                .collect();
            assert!(
                encode_png(width, height, &rgba) == encode_with_flate2(width, height, &rgba),
                "{width}x{height}"
            );
        }
    }

    #[test]
    #[ignore = "times a 512 px tile; run with --release"]
    fn time_a_tile() {
        let rgba: Vec<u8> = (0..512 * 512 * 4)
            .map(|index| (index * 7 % 251) as u8)
            .collect();
        for (name, encode) in [
            (
                "encode_png",
                encode_png as fn(usize, usize, &[u8]) -> Vec<u8>,
            ),
            ("flate2", encode_with_flate2),
        ] {
            let mut best = f64::MAX;
            for _ in 0..50 {
                let started = std::time::Instant::now();
                std::hint::black_box(encode(512, 512, &rgba));
                best = best.min(started.elapsed().as_secs_f64() * 1e3);
            }
            println!("TIME {name}: {best:.3} ms");
        }
    }
}
