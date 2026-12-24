//! RAGE 9 hashing utilities (`joaat_ci`, `joaat_cs`, `murmur3_x64_64_ci`).

/// Case-insensitive Jenkins one-at-a-time hash over Latin-1 bytes
/// (`> 0xFF` mapped to `b'?'`, matching `leonida_mods.py` and `world_names.py`).
pub fn joaat_ci(name: &str) -> u32 {
    let mut h: u32 = 0;
    for ch in name.chars() {
        let lower = ch.to_lowercase().next().unwrap_or(ch);
        let b = if (lower as u32) <= 0xFF {
            lower as u8
        } else {
            b'?'
        };
        h = h.wrapping_add(u32::from(b));
        h = h.wrapping_add(h << 10);
        h ^= h >> 6;
    }
    h = h.wrapping_add(h << 3);
    h ^= h >> 11;
    h.wrapping_add(h << 15)
}

/// Case-sensitive Jenkins one-at-a-time hash (`JSAV` save keys & `0x7a` schema fields).
pub fn joaat_cs(bytes: &[u8]) -> u32 {
    let mut h: u32 = 0;
    for &b in bytes {
        h = h.wrapping_add(u32::from(b));
        h = h.wrapping_add(h << 10);
        h ^= h >> 6;
    }
    h = h.wrapping_add(h << 3);
    h ^= h >> 11;
    h.wrapping_add(h << 15)
}

/// Low 64 bits of MurmurHash3 x64 128-bit over lower-cased Latin-1 bytes
/// (`CMloArchetypeDef` 64-bit confirmation key).
pub fn murmur3_x64_64_ci(name: &str) -> u64 {
    let mut bytes = Vec::with_capacity(name.len());
    for ch in name.chars() {
        let lower = ch.to_lowercase().next().unwrap_or(ch);
        bytes.push(if (lower as u32) <= 0xFF {
            lower as u8
        } else {
            b'?'
        });
    }
    murmur3_x64_64_bytes(&bytes, 0)
}

fn fmix64(mut k: u64) -> u64 {
    k ^= k >> 33;
    k = k.wrapping_mul(0xFF51_AFD7_ED55_8CCD);
    k ^= k >> 33;
    k = k.wrapping_mul(0xC4CE_B9FE_1A85_EC53);
    k ^ (k >> 33)
}

fn murmur3_x64_64_bytes(data: &[u8], seed: u64) -> u64 {
    const C1: u64 = 0x87C3_7B91_1142_53D5;
    const C2: u64 = 0x4CF5_AD43_2745_937F;

    let mut h1 = seed;
    let mut h2 = seed;
    let nblocks = data.len() / 16;

    for i in 0..nblocks {
        let off = i * 16;
        let mut k1 = u64::from_le_bytes(data[off..off + 8].try_into().unwrap());
        let mut k2 = u64::from_le_bytes(data[off + 8..off + 16].try_into().unwrap());

        k1 = k1.wrapping_mul(C1).rotate_left(31).wrapping_mul(C2);
        h1 ^= k1;
        h1 = h1
            .rotate_left(27)
            .wrapping_add(h2)
            .wrapping_mul(5)
            .wrapping_add(0x52DC_E729);

        k2 = k2.wrapping_mul(C2).rotate_left(33).wrapping_mul(C1);
        h2 ^= k2;
        h2 = h2
            .rotate_left(31)
            .wrapping_add(h1)
            .wrapping_mul(5)
            .wrapping_add(0x3849_5AB5);
    }

    let tail = &data[nblocks * 16..];
    let mut k1 = 0u64;
    let mut k2 = 0u64;

    for (idx, &b) in tail.iter().enumerate() {
        if idx < 8 {
            k1 |= u64::from(b) << (idx * 8);
        } else {
            k2 |= u64::from(b) << ((idx - 8) * 8);
        }
    }
    if tail.len() > 8 {
        k2 = k2.wrapping_mul(C2).rotate_left(33).wrapping_mul(C1);
        h2 ^= k2;
    }
    if !tail.is_empty() {
        k1 = k1.wrapping_mul(C1).rotate_left(31).wrapping_mul(C2);
        h1 ^= k1;
    }

    let len = data.len() as u64;
    h1 ^= len;
    h2 ^= len;
    h1 = h1.wrapping_add(h2);
    h2 = h2.wrapping_add(h1);
    h1 = fmix64(h1);
    h2 = fmix64(h2);
    h1.wrapping_add(h2)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_rage_joaat_hashes() {
        assert_eq!(joaat_ci("player_story000_00"), 0xE472_B687);
        assert_eq!(joaat_ci("PLAYER_STORY000_00"), 0xE472_B687);
        assert_eq!(joaat_ci("cs_mandy"), 0xD7C0_CDFF);
        assert_eq!(joaat_ci("limbo"), 0xE69E_4C84);
    }

    #[test]
    fn case_sensitive_vs_insensitive_differs() {
        assert_ne!(
            joaat_cs(b"CBaseArchetypeDef"),
            joaat_ci("CBaseArchetypeDef")
        );
        assert_eq!(joaat_cs(b"player_story000_00"), 0xE472_B687);
    }

    #[test]
    fn murmur3_is_case_insensitive_and_deterministic() {
        let a = murmur3_x64_64_ci("BK04_SKY_1_GFA_BESPOKE");
        let b = murmur3_x64_64_ci("bk04_sky_1_gfa_bespoke");
        assert_eq!(a, b);
        assert_ne!(a, 0);
    }
}
