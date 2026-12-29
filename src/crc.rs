//! CRC-64/XZ, eight bytes at a time.

const TABLES: [[u64; 256]; 8] = tables();

const fn tables() -> [[u64; 256]; 8] {
    let mut t = [[0u64; 256]; 8];
    let mut i = 0;
    while i < 256 {
        let mut crc = i as u64;
        let mut bit = 0;
        while bit < 8 {
            crc = (crc >> 1) ^ if crc & 1 == 1 { 0xC96C_5795_D787_0F42 } else { 0 };
            bit += 1;
        }
        t[0][i] = crc;
        i += 1;
    }
    let mut n = 1;
    while n < 8 {
        let mut i = 0;
        while i < 256 {
            let before = t[n - 1][i];
            t[n][i] = (before >> 8) ^ t[0][(before & 0xff) as usize];
            i += 1;
        }
        n += 1;
    }
    t
}

pub fn crc64(data: &[u8]) -> u64 {
    let mut crc = !0u64;
    let mut chunks = data.chunks_exact(8);
    for chunk in &mut chunks {
        let x = (crc ^ u64::from_le_bytes(chunk.try_into().unwrap())).to_le_bytes();
        crc = (0..8).fold(0, |sum, i| sum ^ TABLES[7 - i][x[i] as usize]);
    }
    for &byte in chunks.remainder() {
        crc = (crc >> 8) ^ TABLES[0][(crc as u8 ^ byte) as usize];
    }
    !crc
}

#[cfg(test)]
mod tests {
    use super::crc64;

    #[test]
    fn known_values() {
        assert_eq!(crc64(b""), 0);
        assert_eq!(crc64(b"123456789"), 0x995D_C9BB_DF19_39FA);
    }

    #[test]
    fn eight_at_a_time_is_the_same_as_bit_by_bit() {
        let data: Vec<u8> = (0..1000u32).map(|i| (i * i % 251) as u8).collect();
        for len in [1, 7, 8, 9, 64, 999, 1000] {
            let mut slow = !0u64;
            for &byte in &data[..len] {
                slow ^= byte as u64;
                for _ in 0..8 {
                    slow = (slow >> 1) ^ if slow & 1 == 1 { 0xC96C_5795_D787_0F42 } else { 0 };
                }
            }
            assert_eq!(crc64(&data[..len]), !slow);
        }
    }
}
