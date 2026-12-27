use crate::{Error, Result, binary::diagnostic, require};
use ad_domain::{Samples, kernel::clip::ClipStream};
use glam::DMat4;
use std::io::Write;

const HEADER: usize = 24;

pub fn read_clip(data: &[u8]) -> Result<Samples> {
    decode(data, &[])
}

pub(super) fn decode(data: &[u8], declaration: &[u64]) -> Result<Samples> {
    let mut stream = ClipStream::default();
    match stream.read(data, declaration, &mut []) {
        Some(21) => {
            return Err(Error::new(
                "AD_CLIP_SHAPE",
                "ADC1 differs from clip or profile",
            ));
        }
        status => diagnostic(status, "ADC1")?,
    }
    let mut globals = Vec::new();
    globals
        .try_reserve_exact(stream.total())
        .map_err(|e| Error::new("AD_LIMIT", e))?;
    // Expand each initialized block while its cache lines are still hot.
    // A block boundary may split a frame, but never a transform.
    while stream.request() != 0 {
        let start = globals.len();
        globals.resize(start + stream.request(), DMat4::ZERO);
        require(
            stream.read(data, declaration, &mut globals[start..]) == Some(0),
            "AD_CORE",
            "Cannot read ADC1 transforms",
        )?;
    }
    Ok(Samples {
        bones: stream.bones,
        rate_num: stream.rate_num,
        rate_den: stream.rate_den,
        globals,
    })
}

pub fn write_clip(mut out: impl Write, c: &Samples) -> Result<()> {
    let mut header = [0; HEADER];
    let mut stream = ClipStream::default();
    match stream.write(c, &mut header) {
        Some(19) => return Err(Error::new("AD_CLIP_SHAPE", "Incomplete frame")),
        Some(20) => return Err(Error::new("AD_MATRIX", "Invalid global transform")),
        code => diagnostic(code, "ADC1")?,
    }
    let mut bytes = vec![0; stream.request()];
    out.write_all(&header)?;
    while stream.request() != 0 {
        let block = &mut bytes[..stream.request()];
        require(
            stream.write(c, block) == Some(0),
            "AD_CORE",
            "Cannot write ADC1 transforms",
        )?;
        out.write_all(block)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::DVec3;

    const RECORD: usize = 48;
    const BLOCK: usize = 1024;

    #[test]
    fn streaming_clip_handles_frame_across_block_boundary() {
        let mut bytes = Vec::new();
        let samples = Samples {
            bones: 3,
            rate_num: 30000,
            rate_den: 1001,
            globals: (0..BLOCK * 3 + 3)
                .map(|i| DMat4::from_translation(DVec3::new(i as f64, -(i as f64), 0.125)))
                .collect(),
        };
        write_clip(&mut bytes, &samples).unwrap();
        assert_eq!(bytes.len(), HEADER + samples.globals.len() * RECORD);
        assert_eq!(&bytes[..4], b"ADC1");
        assert_eq!(
            &bytes[HEADER + RECORD * BLOCK + 12..HEADER + RECORD * BLOCK + 16],
            &(BLOCK as f32).to_le_bytes()
        );
        assert_eq!(read_clip(&bytes).unwrap(), samples);
    }

    #[test]
    fn invalid_tail_writes_nothing_and_reports_the_first_error() {
        let mut bytes = Vec::new();
        let mut clip = Samples {
            bones: 2,
            rate_num: 0,
            rate_den: 1,
            globals: vec![DMat4::IDENTITY; BLOCK + 1],
        };
        assert_eq!(write_clip(&mut bytes, &clip).unwrap_err().code, "AD_RATE");
        clip.rate_num = 30;
        assert_eq!(
            write_clip(&mut bytes, &clip).unwrap_err().detail,
            "Incomplete frame"
        );
        let mut bad = DMat4::IDENTITY;
        bad.w_axis.x = f64::MAX;
        clip.globals.push(bad);
        assert_eq!(write_clip(&mut bytes, &clip).unwrap_err().code, "AD_MATRIX");
        assert!(bytes.is_empty());
    }
}
