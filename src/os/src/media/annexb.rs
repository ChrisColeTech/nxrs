//! H.264 Annex B access units as the web's decoder needs them (`webcodec.rs`): which NAL units a unit carries.
//! A WebCodecs chunk is one coded picture, so units with parameter sets only are held for the next picture, and a
//! chunk is `key` when it carries an IDR slice. Built on every target so its tests run on the host.

/// The NAL unit types of an Annex B byte stream, in order (start codes of 3 or 4 bytes).
pub fn nal_types(au: &[u8]) -> Vec<u8> {
    let mut v = vec![];
    let mut i = 0;
    while i + 3 <= au.len() {
        if au[i] == 0 && au[i + 1] == 0 && au[i + 2] == 1 {
            if let Some(&h) = au.get(i + 3) {
                v.push(h & 31);
            }
            i += 3;
        } else {
            i += 1;
        }
    }
    v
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
