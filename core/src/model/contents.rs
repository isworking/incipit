//! Volume contents framing.
//!
//! A volume's file map must be readable by any implementation, not just this
//! crate. The payload is therefore a plain **record stream** rather than a
//! language-specific serialization:
//!
//! ```text
//! contents := record*
//! record   := path_len:u32be path:utf8[path_len] size:u64be data:bytes[size]
//! ```
//!
//! Records are written in ascending path order (byte-wise), so equal maps
//! always produce equal bytes. The stream is then zstd-compressed to
//! `contents.zst`; decompressing yields exactly the record stream.

use std::collections::BTreeMap;

use crate::error::Error;

pub type Contents = BTreeMap<String, Vec<u8>>;

/// Encodes a file map as the canonical record stream.
pub fn encode(map: &Contents) -> Result<Vec<u8>, Error> {
    // BTreeMap iterates in ascending key order, which is the order the spec
    // requires; encoding stays deterministic without an extra sort.
    let mut out = Vec::with_capacity(map.iter().map(|(k, v)| k.len() + v.len() + 12).sum());

    for (path, data) in map {
        let path_len = u32::try_from(path.len())
            .map_err(|_| Error::Config("content path too long".into()))?;

        out.extend_from_slice(&path_len.to_be_bytes());
        out.extend_from_slice(path.as_bytes());
        out.extend_from_slice(&(data.len() as u64).to_be_bytes());
        out.extend_from_slice(data);
    }

    Ok(out)
}

/// Decodes a record stream, rejecting malformed input rather than guessing.
pub fn decode(bytes: &[u8]) -> Result<Contents, Error> {
    let mut map = Contents::new();
    let mut cursor = 0usize;

    while cursor < bytes.len() {
        let path_len = read_u32(bytes, cursor)? as usize;
        cursor += 4;

        let path_end = cursor
            .checked_add(path_len)
            .filter(|end| *end <= bytes.len())
            .ok_or_else(|| Error::Config("truncated content record (path)".into()))?;

        let path = std::str::from_utf8(&bytes[cursor..path_end])
            .map_err(|_| Error::Config("content path is not UTF-8".into()))?
            .to_owned();

        cursor = path_end;

        let size = read_u64(bytes, cursor)? as usize;
        cursor += 8;

        let data_end = cursor
            .checked_add(size)
            .filter(|end| *end <= bytes.len())
            .ok_or_else(|| Error::Config("truncated content record (data)".into()))?;

        map.insert(path, bytes[cursor..data_end].to_vec());
        cursor = data_end;
    }

    Ok(map)
}

fn read_u32(bytes: &[u8], at: usize) -> Result<u32, Error> {
    let slice = bytes
        .get(at..at + 4)
        .ok_or_else(|| Error::Config("truncated content record length".into()))?;

    Ok(u32::from_be_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn read_u64(bytes: &[u8], at: usize) -> Result<u64, Error> {
    let slice = bytes
        .get(at..at + 8)
        .ok_or_else(|| Error::Config("truncated content record size".into()))?;

    Ok(u64::from_be_bytes([
        slice[0], slice[1], slice[2], slice[3], slice[4], slice[5], slice[6], slice[7],
    ]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Contents {
        let mut map = Contents::new();
        map.insert("a.txt".into(), b"hello".to_vec());
        map.insert("dir/b.bin".into(), vec![0xDE, 0xAD]);

        map
    }

    #[test]
    fn round_trips() {
        assert_eq!(decode(&encode(&sample()).unwrap()).unwrap(), sample());
    }

    #[test]
    fn encoding_is_canonical() {
        // The exact bytes an independent implementation must produce for the
        // sample map: 5-byte path, 5-byte payload, then 9-byte path, 2 bytes.
        let encoded = encode(&sample()).unwrap();

        let expected: Vec<u8> = {
            let mut v = Vec::new();
            v.extend_from_slice(&5u32.to_be_bytes());
            v.extend_from_slice(b"a.txt");
            v.extend_from_slice(&5u64.to_be_bytes());
            v.extend_from_slice(b"hello");
            v.extend_from_slice(&9u32.to_be_bytes());
            v.extend_from_slice(b"dir/b.bin");
            v.extend_from_slice(&2u64.to_be_bytes());
            v.extend_from_slice(&[0xDE, 0xAD]);
            v
        };

        assert_eq!(encoded, expected);
    }

    #[test]
    fn order_independent_of_insertion() {
        let mut a = Contents::new();
        a.insert("z".into(), vec![1]);
        a.insert("a".into(), vec![2]);

        let mut b = Contents::new();
        b.insert("a".into(), vec![2]);
        b.insert("z".into(), vec![1]);

        assert_eq!(encode(&a).unwrap(), encode(&b).unwrap());
    }

    #[test]
    fn empty_map_is_empty_stream() {
        assert!(encode(&Contents::new()).unwrap().is_empty());
        assert!(decode(&[]).unwrap().is_empty());
    }

    #[test]
    fn rejects_truncation() {
        let encoded = encode(&sample()).unwrap();

        for cut in [1usize, 4, 6, 12, encoded.len() - 1] {
            assert!(
                decode(&encoded[..cut]).is_err(),
                "truncation at {cut} must be rejected"
            );
        }
    }

    #[test]
    fn rejects_non_utf8_path() {
        let mut bad = Vec::new();
        bad.extend_from_slice(&2u32.to_be_bytes());
        bad.extend_from_slice(&[0xFF, 0xFE]);
        bad.extend_from_slice(&0u64.to_be_bytes());

        assert!(decode(&bad).is_err());
    }
}
