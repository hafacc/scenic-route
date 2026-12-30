//! Little-endian reads with bounds checks, for the headers and side tables of every format.

use crate::error::DecodeError;

/// A checked little-endian reader over one file's bytes.
#[derive(Clone, Copy)]
pub(crate) struct Reader<'a> {
    pub bytes: &'a [u8],
    what: &'static str,
}

impl<'a> Reader<'a> {
    pub fn new(bytes: &'a [u8], what: &'static str) -> Self {
        Self { bytes, what }
    }

    pub fn slice(&self, at: usize, length: usize) -> Result<&'a [u8], DecodeError> {
        at.checked_add(length)
            .and_then(|end| self.bytes.get(at..end))
            .ok_or(DecodeError::Truncated { what: self.what })
    }

    fn array<const N: usize>(&self, at: usize) -> Result<[u8; N], DecodeError> {
        let mut out = [0; N];
        out.copy_from_slice(self.slice(at, N)?);
        Ok(out)
    }

    pub fn u8(&self, at: usize) -> Result<u8, DecodeError> {
        Ok(self.array::<1>(at)?[0])
    }

    pub fn u16(&self, at: usize) -> Result<u16, DecodeError> {
        self.array(at).map(u16::from_le_bytes)
    }

    pub fn u32(&self, at: usize) -> Result<u32, DecodeError> {
        self.array(at).map(u32::from_le_bytes)
    }

    pub fn usize(&self, at: usize) -> Result<usize, DecodeError> {
        self.u32(at).map(|value| value as usize)
    }

    pub fn f64(&self, at: usize) -> Result<f64, DecodeError> {
        self.array(at).map(f64::from_le_bytes)
    }

    pub fn magic(&self, at: usize, expected: &'static str) -> Result<(), DecodeError> {
        if self.bytes.get(at..at + 4) == Some(expected.as_bytes()) {
            Ok(())
        } else {
            Err(DecodeError::BadMagic { expected })
        }
    }

    /// Plain LEB128, as `readUnsignedVarint` in web/src/tiles/varint.ts.
    pub fn unsigned_varint(&self, cursor: &mut usize) -> Result<u64, DecodeError> {
        let mut value: u64 = 0;
        let mut scale: u64 = 1;
        loop {
            let byte = self.u8(*cursor)?;
            *cursor += 1;
            value = value.wrapping_add(u64::from(byte & 0x7f).wrapping_mul(scale));
            scale = scale.wrapping_mul(128);
            if byte & 0x80 == 0 {
                return Ok(value);
            }
        }
    }

    /// UTF-8 strings from a u32 count, (count + 1) u32 offsets and the blob after them.
    pub fn string_table(&self, at: usize) -> Result<Vec<String>, DecodeError> {
        let truncated = || DecodeError::Truncated { what: self.what };
        let count = self.usize(at)?;
        // A 32-bit usize (wasm32) overflows on a corrupt count.
        let offsets_at = at.checked_add(4).ok_or_else(truncated)?;
        let blob_at = count
            .checked_add(1)
            .and_then(|offsets| offsets.checked_mul(4))
            .and_then(|length| offsets_at.checked_add(length))
            .ok_or_else(truncated)?;
        (0..count)
            .map(|index| {
                let start = self.usize(offsets_at + index * 4)?;
                let end = self.usize(offsets_at + (index + 1) * 4)?;
                let text_at = blob_at.checked_add(start).ok_or_else(truncated)?;
                let text = self.slice(text_at, end.saturating_sub(start))?;
                Ok(String::from_utf8_lossy(text).into_owned())
            })
            .collect()
    }
}

/// A fixed-width little-endian number a column holds.
pub(crate) trait Scalar: Copy {
    const SIZE: usize;
    fn read(bytes: &[u8]) -> Self;
}

macro_rules! scalar {
    ($kind:ty, $size:literal) => {
        impl Scalar for $kind {
            const SIZE: usize = $size;
            #[inline(always)]
            fn read(bytes: &[u8]) -> Self {
                let mut out = [0; $size];
                out.copy_from_slice(&bytes[..$size]);
                <$kind>::from_le_bytes(out)
            }
        }
    };
}

scalar!(u8, 1);
scalar!(u16, 2);
scalar!(u32, 4);
scalar!(i32, 4);
scalar!(f32, 4);

/// One column of a file the caller handed over, read in place at any alignment.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Column<T> {
    offset: usize,
    length: usize,
    kind: std::marker::PhantomData<T>,
}

impl<T: Scalar> Column<T> {
    pub fn new(offset: usize, length: usize) -> Self {
        Self {
            offset,
            length,
            kind: std::marker::PhantomData,
        }
    }

    #[inline(always)]
    pub fn get(&self, bytes: &[u8], index: usize) -> T {
        let at = self.offset + index * T::SIZE;
        T::read(&bytes[at..at + T::SIZE])
    }

    pub fn len(&self) -> usize {
        self.length
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(count: u32, offsets: &[u32], blob: &[u8]) -> Vec<u8> {
        let mut bytes = count.to_le_bytes().to_vec();
        for offset in offsets {
            bytes.extend(offset.to_le_bytes());
        }
        bytes.extend(blob);
        bytes
    }

    #[test]
    fn a_string_table_reads_its_strings() {
        let bytes = table(2, &[0, 2, 5], b"abcde");
        let reader = Reader::new(&bytes, "table");
        assert_eq!(
            reader.string_table(0),
            Ok(vec!["ab".to_owned(), "cde".to_owned()])
        );
    }

    #[test]
    fn a_count_or_offset_past_the_bytes_is_truncated_not_a_panic() {
        let truncated = Err(DecodeError::Truncated { what: "table" });
        let huge_count = table(u32::MAX, &[0, 1], b"a");
        assert_eq!(Reader::new(&huge_count, "table").string_table(0), truncated);
        let huge_offset = table(1, &[u32::MAX - 1, u32::MAX], b"a");
        assert_eq!(
            Reader::new(&huge_offset, "table").string_table(0),
            truncated
        );
    }
}
