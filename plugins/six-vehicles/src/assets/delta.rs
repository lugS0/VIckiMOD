//! LOGOPAK1 copy/literal deltas. Only consume decoded resources already
//! available to the user. A digest mismatch rejects the entire asset.
use crate::textures::require;
use flate2::read::ZlibDecoder;
use sha2::{Digest, Sha256};
use std::io::{self, Read};

pub(super) const LIMIT: usize = 64 << 20;

pub(super) fn digest(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}

pub(super) fn target_size(encoded: &[u8]) -> io::Result<usize> {
    let mut buf = [0; 5];
    ZlibDecoder::new(encoded).read_exact(&mut buf)?;
    number(&mut &buf[..])
}

fn take<'a>(src: &mut &'a [u8], n: usize) -> io::Result<&'a [u8]> {
    let Some((bytes, rest)) = src.split_at_checked(n) else {
        return Err(io::ErrorKind::UnexpectedEof.into());
    };
    *src = rest;
    Ok(bytes)
}

fn number(src: &mut &[u8]) -> io::Result<usize> {
    let mut value = 0usize;
    for shift in (0..35).step_by(7) {
        let byte = take(src, 1)?[0];
        value |= usize::from(byte & 127) << shift;
        if byte < 128 {
            require(value <= 4 * LIMIT, "delta integer out of range")?;
            return Ok(value);
        }
    }
    Err(io::ErrorKind::InvalidData.into())
}

fn reconstruct(stock: &[u8], mut data: &[u8]) -> io::Result<Vec<u8>> {
    let size = number(&mut data)?;
    require((1..=LIMIT).contains(&size), "invalid target size")?;
    let instructions = number(&mut data)?;
    let mut ops = take(&mut data, instructions)?;
    let mut out = Vec::with_capacity(size);
    let mut cursor = 0i64;
    loop {
        let literal = number(&mut ops)?;
        require(literal <= size - out.len(), "literal overrun")?;
        out.extend_from_slice(take(&mut data, literal)?);
        if ops.is_empty() {
            break;
        }
        let tag = number(&mut ops)? as i64;
        let count = number(&mut ops)?;
        cursor += literal as i64 + ((tag >> 1) ^ -(tag & 1));
        require(
            cursor >= 0
                && cursor <= stock.len() as i64
                && count <= size - out.len()
                && count <= stock.len() - cursor as usize,
            "copy overrun",
        )?;
        out.extend_from_slice(&stock[cursor as usize..cursor as usize + count]);
        cursor += count as i64;
    }
    require(out.len() == size && data.is_empty(), "invalid asset length")?;
    Ok(out)
}

pub(super) fn decode(stock: &[u8], encoded: &[u8], target: &str) -> io::Result<Vec<u8>> {
    let mut d = ZlibDecoder::new(encoded);
    let mut data = Vec::new();
    d.by_ref().take(LIMIT as u64 + 1).read_to_end(&mut data)?;
    require(
        data.len() <= LIMIT && d.total_in() == encoded.len() as u64,
        "invalid compressed delta",
    )?;
    let result = reconstruct(stock, &data)?;
    require(digest(&result) == target, "replacement digest mismatch")?;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn moves_literals_and_negative_displacements() {
        let d = [5, 7, 1, 0, 2, 0, 5, 2, 0, b'!'];
        assert_eq!(reconstruct(b"abc", &d).unwrap(), b"!bcab");
        for end in 0..d.len() {
            assert!(reconstruct(b"abc", &d[..end]).is_err())
        }
        assert!(reconstruct(b"a", &d).is_err());
        assert!(reconstruct(b"", &[255; 9]).is_err());
        assert!(reconstruct(b"abc", &[1, 1, 1, 1, 2]).is_err());
    }
}
