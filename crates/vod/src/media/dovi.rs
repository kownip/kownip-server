//! The Dolby Vision configuration record ("Dolby Vision Streams Within the ISO
//! Base Media File Format" §3.2): the payload of an ISO BMFF `dvcC`, `dvvC` or
//! `dvwC` box, and of a Matroska block addition mapping of the same type.

/// The box types that carry the record. Matroska's BlockAddIDType is the same
/// four characters as a big-endian number.
pub const DOVI_BOXES: [&[u8; 4]; 3] = [b"dvcC", b"dvvC", b"dvwC"];

/// The size of the record a muxer writes; what follows the first five bytes
/// is reserved.
pub const DOVI_RECORD_SIZE: usize = 24;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DoviConfig {
    pub version_major: u8,
    pub version_minor: u8,
    pub profile: u8,
    pub level: u8,
    /// The stream carries RPUs (the metadata that rebuilds the picture).
    pub rpu: bool,
    /// The track carries an enhancement layer.
    pub el: bool,
    /// The track carries a base layer.
    pub bl: bool,
    /// dv_bl_signal_compatibility_id: what the base layer is to a decoder that
    /// does not know Dolby Vision. 0 none, 1 HDR10, 2 SDR, 4 HLG, 6 HDR10 as
    /// on Ultra HD Blu-ray.
    pub compatibility_id: u8,
}

impl DoviConfig {
    /// Reads a record; `None` for one that is too short or empty.
    pub fn parse(record: &[u8]) -> Option<DoviConfig> {
        let &[version_major, version_minor, b2, b3, b4, ..] = record else {
            return None;
        };
        let config = DoviConfig {
            version_major,
            version_minor,
            profile: b2 >> 1,
            level: (b2 & 1) << 5 | b3 >> 3,
            rpu: b3 & 4 != 0,
            el: b3 & 2 != 0,
            bl: b3 & 1 != 0,
            compatibility_id: b4 >> 4,
        };
        (config.profile != 0 || config.level != 0).then_some(config)
    }

    /// The record as a muxer writes it.
    pub fn record(&self) -> [u8; DOVI_RECORD_SIZE] {
        let mut out = [0; DOVI_RECORD_SIZE];
        out[0] = self.version_major;
        out[1] = self.version_minor;
        out[2] = self.profile << 1 | self.level >> 5 & 1;
        out[3] =
            self.level << 3 | u8::from(self.rpu) << 2 | u8::from(self.el) << 1 | u8::from(self.bl);
        out[4] = self.compatibility_id << 4;
        out
    }

    /// The box that carries the record in a sample entry.
    pub fn box_type(&self) -> &'static [u8; 4] {
        match self.profile {
            0..=7 => b"dvcC",
            8..=10 => b"dvvC",
            _ => b"dvwC",
        }
    }

    /// Whether a decoder that ignores the RPU shows a correct picture (HDR10,
    /// HLG or SDR). Without that, the picture is right only on a Dolby Vision
    /// decoder: profile 5 is coded in IPTPQc2, which an ordinary decoder shows
    /// in purple and green.
    pub fn has_compatible_base(&self) -> bool {
        match self.profile {
            5 => false,
            // These are defined with a compatible base layer; a record that
            // leaves the id at 0 is badly written.
            4 | 7 | 8 | 9 => true,
            _ => self.compatibility_id != 0,
        }
    }

    /// The brand of profile 8's base layer, for a stream that plays as that layer
    /// and as Dolby Vision both: `db1p` HDR10, `db2g` SDR, `db4h` HLG. `None`
    /// for the other profiles, and for a record that does not say.
    pub fn cross_compatible_brand(&self) -> Option<&'static str> {
        match (self.profile, self.compatibility_id) {
            (8, 1 | 6) => Some("db1p"),
            (8, 2) => Some("db2g"),
            (8, 4) => Some("db4h"),
            _ => None,
        }
    }

    /// The transfer characteristics the compatibility id promises for the base
    /// layer, for a stream that names none itself. 0 when it promises none.
    pub fn base_transfer(&self) -> u8 {
        match (self.profile, self.compatibility_id) {
            (5, _) => 0,
            (7, _) | (_, 1 | 6) => 16,
            (_, 4) => 18,
            _ => 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The records ffmpeg's muxers write for each profile in use.
    #[test]
    fn records_read_and_write_back() {
        for (head, profile, level, el, id, base, transfer) in [
            ([1, 0, 0x0a, 0x35, 0x00], 5, 6, false, 0, false, 0),
            ([1, 0, 0x0e, 0x37, 0x60], 7, 6, true, 6, true, 16),
            ([1, 0, 0x10, 0x35, 0x10], 8, 6, false, 1, true, 16),
            ([1, 0, 0x10, 0x35, 0x20], 8, 6, false, 2, true, 0),
            ([1, 0, 0x10, 0x35, 0x40], 8, 6, false, 4, true, 18),
            ([1, 0, 0x14, 0x35, 0x00], 10, 6, false, 0, false, 0),
            ([1, 0, 0x14, 0x35, 0x10], 10, 6, false, 1, true, 16),
        ] {
            let mut record = [0u8; DOVI_RECORD_SIZE];
            record[..5].copy_from_slice(&head);
            let c = DoviConfig::parse(&record).unwrap();
            assert_eq!(
                (c.profile, c.level, c.rpu, c.el, c.bl, c.compatibility_id),
                (profile, level, true, el, true, id)
            );
            assert_eq!(c.has_compatible_base(), base, "profile {profile}.{id}");
            assert_eq!(c.base_transfer(), transfer, "profile {profile}.{id}");
            assert_eq!(c.record(), record);
        }
    }

    #[test]
    fn a_level_over_31_uses_the_split_bit() {
        let c = DoviConfig {
            profile: 8,
            level: 33,
            ..Default::default()
        };
        assert_eq!(DoviConfig::parse(&c.record()), Some(c));
    }

    #[test]
    fn a_short_or_empty_record_is_none() {
        assert_eq!(DoviConfig::parse(&[]), None);
        assert_eq!(DoviConfig::parse(&[1, 0, 0x0a, 0x35]), None);
        assert_eq!(DoviConfig::parse(&[1, 0, 0, 0, 0]), None);
    }
}
