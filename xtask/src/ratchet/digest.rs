//! SHA-256 (FIPS 180-4), for the outcome key ([`super::reuse`]): a key that gates reusing a
//! check's outcomes must resist a collision made on purpose, which the 64-bit FNV-1a of the tree
//! fingerprints does not (ADR-20261204-1241). No crate may be added (ADR-0001), so it is written
//! here and pinned by the standard's test vectors.

/// The first 32 bits of the fractional parts of the cube roots of the first 64 primes.
const ROUND_CONSTANTS: [u32; 64] = [
    0x428A_2F98,
    0x7137_4491,
    0xB5C0_FBCF,
    0xE9B5_DBA5,
    0x3956_C25B,
    0x59F1_11F1,
    0x923F_82A4,
    0xAB1C_5ED5,
    0xD807_AA98,
    0x1283_5B01,
    0x2431_85BE,
    0x550C_7DC3,
    0x72BE_5D74,
    0x80DE_B1FE,
    0x9BDC_06A7,
    0xC19B_F174,
    0xE49B_69C1,
    0xEFBE_4786,
    0x0FC1_9DC6,
    0x240C_A1CC,
    0x2DE9_2C6F,
    0x4A74_84AA,
    0x5CB0_A9DC,
    0x76F9_88DA,
    0x983E_5152,
    0xA831_C66D,
    0xB003_27C8,
    0xBF59_7FC7,
    0xC6E0_0BF3,
    0xD5A7_9147,
    0x06CA_6351,
    0x1429_2967,
    0x27B7_0A85,
    0x2E1B_2138,
    0x4D2C_6DFC,
    0x5338_0D13,
    0x650A_7354,
    0x766A_0ABB,
    0x81C2_C92E,
    0x9272_2C85,
    0xA2BF_E8A1,
    0xA81A_664B,
    0xC24B_8B70,
    0xC76C_51A3,
    0xD192_E819,
    0xD699_0624,
    0xF40E_3585,
    0x106A_A070,
    0x19A4_C116,
    0x1E37_6C08,
    0x2748_774C,
    0x34B0_BCB5,
    0x391C_0CB3,
    0x4ED8_AA4A,
    0x5B9C_CA4F,
    0x682E_6FF3,
    0x748F_82EE,
    0x78A5_636F,
    0x84C8_7814,
    0x8CC7_0208,
    0x90BE_FFFA,
    0xA450_6CEB,
    0xBEF9_A3F7,
    0xC671_78F2,
];

/// The first 32 bits of the fractional parts of the square roots of the first 8 primes.
const INITIAL_STATE: [u32; 8] = [
    0x6A09_E667,
    0xBB67_AE85,
    0x3C6E_F372,
    0xA54F_F53A,
    0x510E_527F,
    0x9B05_688C,
    0x1F83_D9AB,
    0x5BE0_CD19,
];

/// Bytes in a block.
const BLOCK_BYTES: usize = 64;

/// The SHA-256 digest of `message`, as 64 lowercase hexadecimal digits.
#[must_use]
pub(crate) fn sha256_hex(message: &[u8]) -> String {
    let mut hex = String::with_capacity(64);
    for byte in sha256(message) {
        for nibble in [byte >> 4, byte & 0xF] {
            hex.push(char::from_digit(u32::from(nibble), 16).expect("a nibble is a hex digit"));
        }
    }
    assert_eq!(hex.len(), 64, "a digest is 32 bytes");
    hex
}

/// The SHA-256 digest of `message`.
#[must_use]
fn sha256(message: &[u8]) -> [u8; 32] {
    let length = u64::try_from(message.len()).ok().and_then(|bytes| bytes.checked_mul(8));
    let bits = length.expect("a message shorter than 2^61 bytes");
    // The message, a 1 bit, zeros, and the length: a multiple of the block size.
    let zeros =
        (BLOCK_BYTES * 2 - 9 - message.len().rem_euclid(BLOCK_BYTES)).rem_euclid(BLOCK_BYTES);
    let mut padded = Vec::with_capacity(message.len() + 9 + zeros);
    padded.extend_from_slice(message);
    padded.push(0x80);
    padded.resize(padded.len() + zeros, 0);
    padded.extend_from_slice(&bits.to_be_bytes());
    let (blocks, rest) = padded.as_chunks::<BLOCK_BYTES>();
    assert!(rest.is_empty(), "the padding fills the last block");
    let mut state = INITIAL_STATE;
    for block in blocks {
        compress(&mut state, block);
    }
    let mut digest = [0_u8; 32];
    let (words, left) = digest.as_chunks_mut::<4>();
    assert!(left.is_empty(), "a digest is eight words");
    for (bytes, word) in words.iter_mut().zip(state) {
        *bytes = word.to_be_bytes();
    }
    digest
}

/// Mixes one 64-byte `block` into `state`.
fn compress(state: &mut [u32; 8], block: &[u8; BLOCK_BYTES]) {
    let (words, rest) = block.as_chunks::<4>();
    assert!(rest.is_empty(), "a block is sixteen words");
    let mut schedule: Vec<u32> = words.iter().map(|bytes| u32::from_be_bytes(*bytes)).collect();
    for round in 16..64 {
        let word = |back: usize| schedule.get(round - back).copied().expect("an earlier word");
        let (early, late) = (word(15), word(2));
        let sigma0 = early.rotate_right(7) ^ early.rotate_right(18) ^ (early >> 3);
        let sigma1 = late.rotate_right(17) ^ late.rotate_right(19) ^ (late >> 10);
        let next = word(16).wrapping_add(sigma0).wrapping_add(word(7)).wrapping_add(sigma1);
        schedule.push(next);
    }
    assert_eq!(schedule.len(), ROUND_CONSTANTS.len(), "one word per round");
    let mut working = *state;
    for (constant, word) in ROUND_CONSTANTS.iter().zip(&schedule) {
        let [work_a, work_b, work_c, work_d, work_e, work_f, work_g, work_h] = working;
        let sum1 = work_e.rotate_right(6) ^ work_e.rotate_right(11) ^ work_e.rotate_right(25);
        let choose = (work_e & work_f) ^ (!work_e & work_g);
        let first = work_h
            .wrapping_add(sum1)
            .wrapping_add(choose)
            .wrapping_add(*constant)
            .wrapping_add(*word);
        let sum0 = work_a.rotate_right(2) ^ work_a.rotate_right(13) ^ work_a.rotate_right(22);
        let majority = (work_a & work_b) ^ (work_a & work_c) ^ (work_b & work_c);
        let second = sum0.wrapping_add(majority);
        working = [
            first.wrapping_add(second),
            work_a,
            work_b,
            work_c,
            work_d.wrapping_add(first),
            work_e,
            work_f,
            work_g,
        ];
    }
    for (slot, add) in state.iter_mut().zip(working) {
        *slot = slot.wrapping_add(add);
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::sha256_hex;

    // Goal: the digests of FIPS 180-4's examples, one block, two blocks and many, and of the
    // lengths around a block's padding edge, which must all differ.
    #[test]
    fn sha256_matches_the_standard_vectors() {
        let vectors = [
            ("", "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"),
            ("abc", "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"),
            (
                "abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq",
                "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1",
            ),
        ];
        for (message, digest) in vectors {
            assert_eq!(sha256_hex(message.as_bytes()), digest, "{message:?}");
        }
        let million = vec![b'a'; 1_000_000];
        let expected = "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0";
        assert_eq!(sha256_hex(&million), expected, "a million `a`");
        let edges: Vec<String> = (54..=66).map(|length| sha256_hex(&vec![0; length])).collect();
        let distinct: BTreeSet<&String> = edges.iter().collect();
        assert_eq!(distinct.len(), edges.len(), "each length has its own digest");
    }
}
