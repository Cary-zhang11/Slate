pub const DEVICE_META_SIZE: usize = 64;
pub const CODEC_ID_SIZE: usize = 4;
pub const PACKET_HEADER_SIZE: usize = 12;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoCodec {
    H264,
    H265,
    Av1,
    Vp8,
    Vp9,
    Unknown(u32),
}

impl VideoCodec {
    pub fn from_id(id: u32) -> Self {
        match id {
            0x6832_3634 => Self::H264,
            0x6832_3635 => Self::H265,
            0x0061_7631 => Self::Av1,
            0x0076_7038 => Self::Vp8,
            0x0076_7039 => Self::Vp9,
            other => Self::Unknown(other),
        }
    }

    pub fn is_known(&self) -> bool {
        !matches!(self, Self::Unknown(_))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VideoStreamPrefix {
    pub codec: VideoCodec,
    pub session: VideoSessionPacket,
    pub payload_offset: usize,
}

impl VideoStreamPrefix {
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        let header_end = DEVICE_META_SIZE + CODEC_ID_SIZE + PACKET_HEADER_SIZE;
        if bytes.len() < header_end {
            return None;
        }

        let codec = VideoCodec::from_id(u32::from_be_bytes(
            bytes[DEVICE_META_SIZE..DEVICE_META_SIZE + CODEC_ID_SIZE]
                .try_into()
                .ok()?,
        ));
        let mut header = [0u8; PACKET_HEADER_SIZE];
        header.copy_from_slice(
            &bytes[DEVICE_META_SIZE + CODEC_ID_SIZE..header_end],
        );

        Some(Self {
            codec,
            session: VideoSessionPacket::parse(&header)?,
            payload_offset: header_end,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VideoSessionPacket {
    pub client_resized: bool,
    pub width: u32,
    pub height: u32,
}

impl VideoSessionPacket {
    pub fn parse(header: &[u8; 12]) -> Option<Self> {
        let first = u32::from_be_bytes([header[0], header[1], header[2], header[3]]);
        if first & 0x8000_0000 == 0 {
            return None;
        }
        Some(Self {
            client_resized: first & 0x1 != 0,
            width: u32::from_be_bytes([header[4], header[5], header[6], header[7]]),
            height: u32::from_be_bytes([header[8], header[9], header[10], header[11]]),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VideoPacketHeader {
    pub config: bool,
    pub key_frame: bool,
    pub pts: u64,
    pub size: u32,
}

impl VideoPacketHeader {
    pub fn parse(header: &[u8; 12]) -> Option<Self> {
        let first = u64::from_be_bytes([
            header[0], header[1], header[2], header[3], header[4], header[5], header[6], header[7],
        ]);
        if first & 0x8000_0000_0000_0000 != 0 {
            return None;
        }
        Some(Self {
            config: first & 0x4000_0000_0000_0000 != 0,
            key_frame: first & 0x2000_0000_0000_0000 != 0,
            pts: first & 0x1fff_ffff_ffff_ffff,
            size: u32::from_be_bytes([header[8], header[9], header[10], header[11]]),
        })
    }

    pub fn is_media(&self) -> bool {
        !self.config
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_known_codec_ids() {
        assert_eq!(VideoCodec::from_id(0x6832_3634), VideoCodec::H264);
        assert_eq!(VideoCodec::from_id(0x6832_3635), VideoCodec::H265);
        assert_eq!(VideoCodec::from_id(0x0061_7631), VideoCodec::Av1);
        assert!(matches!(VideoCodec::from_id(1), VideoCodec::Unknown(1)));
    }

    #[test]
    fn parses_media_header_flags_and_pts() {
        let mut header = [0u8; 12];
        let first = 0x2000_0000_0000_0000u64 | 1234u64;
        header[..8].copy_from_slice(&first.to_be_bytes());
        header[8..].copy_from_slice(&56u32.to_be_bytes());
        let packet = VideoPacketHeader::parse(&header).expect("media header");
        assert_eq!(packet.key_frame, true);
        assert_eq!(packet.config, false);
        assert_eq!(packet.pts, 1234);
        assert_eq!(packet.size, 56);
        assert!(packet.is_media());
    }

    #[test]
    fn parses_config_header() {
        let mut header = [0u8; 12];
        header[0] = 0x40;
        header[8..].copy_from_slice(&33u32.to_be_bytes());
        let packet = VideoPacketHeader::parse(&header).expect("config header");
        assert_eq!(packet.config, true);
        assert_eq!(packet.key_frame, false);
        assert_eq!(packet.size, 33);
    }

    #[test]
    fn rejects_session_header_as_media() {
        let header = [0x80, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1];
        assert!(VideoPacketHeader::parse(&header).is_none());
    }

    #[test]
    fn parses_session_header() {
        let mut header = [0u8; 12];
        header[0] = 0x80;
        header[4..8].copy_from_slice(&1080u32.to_be_bytes());
        header[8..12].copy_from_slice(&2340u32.to_be_bytes());
        let session = VideoSessionPacket::parse(&header).expect("session header");
        assert_eq!(session.width, 1080);
        assert_eq!(session.height, 2340);
        assert_eq!(session.client_resized, false);
    }

    #[test]
    fn rejects_media_header_as_session() {
        let header = [0x40, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1];
        assert!(VideoSessionPacket::parse(&header).is_none());
    }

    #[test]
    fn parses_live_stream_prefix() {
        let mut bytes = vec![0u8; 80];
        bytes[..8].copy_from_slice(b"NTH-AN00");
        bytes[64..68].copy_from_slice(&0x6832_3634u32.to_be_bytes());
        bytes[68] = 0x80;
        bytes[72..76].copy_from_slice(&1080u32.to_be_bytes());
        bytes[76..80].copy_from_slice(&2340u32.to_be_bytes());

        let prefix = VideoStreamPrefix::parse(&bytes).expect("stream prefix");
        assert_eq!(prefix.codec, VideoCodec::H264);
        assert_eq!(prefix.session.width, 1080);
        assert_eq!(prefix.session.height, 2340);
        assert_eq!(prefix.payload_offset, 80);
    }
}
