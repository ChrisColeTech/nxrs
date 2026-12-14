//! H.264 Annex B access units as the web's decoder (`webcodec.rs`) and Apple's (`macos.rs`) need them: which NAL
//! units a unit carries. A WebCodecs chunk is one coded picture, so units with parameter sets only are held for the
//! next picture, and a chunk is `key` when it carries an IDR slice. Built on every target so its tests run on the host.

/// The NAL units of an Annex B byte stream, without their start codes (and the zeros before the next one).
pub fn units(au: &[u8]) -> Vec<&[u8]> {
    let mut starts = vec![];
    let mut i = 0;
    while i + 3 <= au.len() {
        if au[i..i + 3] == [0, 0, 1] {
            starts.push(i + 3);
            i += 3;
        } else {
            i += 1;
        }
    }
    let ends = starts.iter().skip(1).map(|s| s - 3).chain([au.len()]);
    starts
        .iter()
        .zip(ends)
        .map(|(&s, e)| {
            let zeros = au[s..e].iter().rev().take_while(|&&b| b == 0).count();
            &au[s..e - zeros]
        })
        .filter(|u| !u.is_empty())
        .collect()
}

/// The NAL unit types of an Annex B byte stream, in order (start codes of 3 or 4 bytes).
pub fn nal_types(au: &[u8]) -> Vec<u8> {
    units(au).iter().map(|u| u[0] & 31).collect()
}

/// Whether the unit carries a coded slice (NAL types 1 to 5): a picture.
pub fn has_slice(au: &[u8]) -> bool {
    nal_types(au).iter().any(|t| (1..=5).contains(t))
}

/// Whether the unit carries an IDR slice (type 5): a WebCodecs `key` chunk.
pub fn is_idr(au: &[u8]) -> bool {
    nal_types(au).contains(&5)
}

/// Whether the unit carries a sequence parameter set (type 7).
pub fn has_sps(au: &[u8]) -> bool {
    nal_types(au).contains(&7)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPS: &[u8] = &[0, 0, 0, 1, 0x67, 0x64, 0, 0x1f];
    const PPS: &[u8] = &[0, 0, 0, 1, 0x68, 0xee];
    const IDR: &[u8] = &[0, 0, 1, 0x65, 0x88, 0x80];
    const P: &[u8] = &[0, 0, 0, 1, 0x41, 0x9a];

    #[test]
    fn annexb_units_are_cut_at_both_start_codes() {
        let au = [SPS, PPS, IDR, &[0, 0]].concat();
        assert_eq!(units(&au), vec![&SPS[4..], &PPS[4..], &IDR[3..]]);
    }

    #[test]
    fn annexb_parameter_sets_alone_are_not_a_picture() {
        let ps = [SPS, PPS].concat();
        assert_eq!(nal_types(&ps), vec![7, 8]);
        assert!(!has_slice(&ps));
        assert!(has_sps(&ps));
    }

    #[test]
    fn annexb_an_idr_unit_is_key_and_a_p_unit_is_not() {
        let key = [SPS, PPS, IDR].concat();
        assert!(has_slice(&key) && is_idr(&key));
        assert!(has_slice(P) && !is_idr(P) && !has_sps(P));
        // an access unit delimiter alone (type 9)
        assert_eq!(nal_types(&[0, 0, 0, 1, 9, 0xf0]), vec![9]);
        assert!(!has_slice(&[0, 0, 0, 1, 9, 0xf0]));
    }
}
