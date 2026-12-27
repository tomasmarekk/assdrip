//! EXT_meshopt_compression layout and in-place index packing. The host
//! owns the byte vector and calls the meshoptimizer codecs between passes.
use super::invoke;

blood_api! {
    fn ad_gltf_stream(
        mode: &[u8], filter: &[u8], count: usize, stride: usize, length: usize, ids: &mut [u32],
    ) -> u32;
}

pub enum Filter {
    Plain,
    Exponential,
    Octahedral,
    Quaternion,
    Unsupported,
}

pub enum Decoder {
    Vertices(Filter),
    Triangles,
    Sequence,
}

/// Pass empty words for preflight, then the decoded words for a short
/// index stream. Never publish any part of the buffer on failure.
pub fn process(
    mode: &str,
    filter: &str,
    count: usize,
    stride: usize,
    length: usize,
    ids: &mut [u32],
) -> Result<Decoder, &'static str> {
    match ad_gltf_stream(
        mode.as_bytes(),
        filter.as_bytes(),
        count,
        stride,
        length,
        ids,
    ) {
        Some(1) => Ok(Decoder::Vertices(Filter::Plain)),
        Some(2) => Ok(Decoder::Vertices(Filter::Exponential)),
        Some(3) => Ok(Decoder::Vertices(Filter::Octahedral)),
        Some(4) => Ok(Decoder::Vertices(Filter::Quaternion)),
        Some(5) => Ok(Decoder::Vertices(Filter::Unsupported)),
        Some(6) => Ok(Decoder::Triangles),
        Some(7) => Ok(Decoder::Sequence),
        Some(8) => Err("Invalid meshopt output length"),
        Some(9) => Err("Invalid meshopt vertex stride"),
        Some(10) => Err("Invalid meshopt indices"),
        Some(11) => Err("Invalid meshopt triangle count"),
        Some(12) => Err("Meshopt index overflow"),
        Some(13) => Err("Unknown meshopt mode"),
        _ => Err("Invalid meshopt stream"),
    }
}

/// Three spare bytes allow the decoder to write n words directly into
/// 4*n+3 bytes regardless of the starting address. Return their byte offset.
pub fn index_words(bytes: &mut [u8]) -> Result<(usize, &mut [u32]), &'static str> {
    const {
        assert!(cfg!(target_endian = "little") && align_of::<u32>() == 4);
    }
    // SAFETY: all u8 and u32 bit patterns are valid, the bytes are
    // initialized and uniquely borrowed. align_to_mut provides an aligned
    // disjoint middle slice. Ownership and the allocation layout stay u8.
    let (prefix, words, suffix) = unsafe { bytes.align_to_mut::<u32>() };
    if prefix.len() + suffix.len() != 3 {
        return Err("Invalid meshopt indices");
    }
    Ok((prefix.len(), words))
}

#[test]
fn short_indices_pack_at_every_start_alignment() {
    for skip in 0..4 {
        let mut bytes = [0xcc; 18];
        let (start, words) = index_words(&mut bytes[skip..skip + 15]).unwrap();
        assert_eq!(words.len(), 3);
        words.copy_from_slice(&[65535, 0x1234, 0xabcd]);
        process("TRIANGLES", "NONE", 3, 2, 6, words).unwrap();
        let at = skip + start;
        assert_eq!(&bytes[at..at + 6], &[255, 255, 52, 18, 205, 171]);
        assert!(bytes[..at].iter().all(|&b| b == 0xcc));
        assert!(bytes[at + 12..].iter().all(|&b| b == 0xcc));
    }
    assert!(index_words(&mut [0; 14]).is_err());
}
