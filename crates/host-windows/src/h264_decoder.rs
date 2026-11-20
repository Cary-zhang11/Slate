use std::mem::ManuallyDrop;
use std::ptr::{self, null_mut};
use std::slice;

use windows::core::{Error, GUID};
use windows::Win32::Media::MediaFoundation::{
    IMFActivate, IMFMediaType, IMFSample, IMFTransform, MFT_OUTPUT_DATA_BUFFER,
    MFT_REGISTER_TYPE_INFO, MFCreateMediaType, MFCreateMemoryBuffer, MFCreateSample, MFStartup,
    MFTEnumEx, MFT_CATEGORY_VIDEO_DECODER, MFT_ENUM_FLAG_SYNCMFT, MFVideoFormat_H264,
    MFVideoFormat_NV12, MF_MT_AVG_BITRATE, MF_MT_DEFAULT_STRIDE, MF_MT_FRAME_RATE,
    MF_MT_FRAME_SIZE, MF_MT_MAJOR_TYPE, MF_MT_MPEG_SEQUENCE_HEADER, MF_MT_SUBTYPE,
    MFMediaType_Video, MFSTARTUP_NOSOCKET, MF_VERSION,
};
use windows::Win32::System::Com::CoTaskMemFree;

#[derive(Debug, Clone)]
pub struct DecodedFrame {
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub nv12: Vec<u8>,
}

impl DecodedFrame {
    pub fn to_bgra(&self) -> Vec<u8> {
        let width = self.width as usize;
        let height = self.height as usize;
        let stride = self.stride as usize;
        let mut rgba = vec![0u8; width * height * 4];

        for y in 0..height {
            let y_row = &self.nv12[y * stride..y * stride + width];
            let uv_row = &self.nv12[stride * height + (y / 2) * stride..];
            for x in 0..width {
                let y_value = y_row[x] as f32;
                let u = uv_row[(x / 2) * 2] as f32 - 128.0;
                let v = uv_row[(x / 2) * 2 + 1] as f32 - 128.0;
                let r = (y_value + 1.402 * v).clamp(0.0, 255.0) as u8;
                let g = (y_value - 0.344_136 * u - 0.714_136 * v).clamp(0.0, 255.0) as u8;
                let b = (y_value + 1.772 * u).clamp(0.0, 255.0) as u8;
                let index = ((height - 1 - y) * width + x) * 4;
                rgba[index] = b;
                rgba[index + 1] = g;
                rgba[index + 2] = r;
                rgba[index + 3] = 255;
            }
        }

        rgba
    }
}

pub struct H264Decoder {
    transform: IMFTransform,
    width: u32,
    height: u32,
    stride: u32,
    configured: bool,
}

impl H264Decoder {
    pub fn new(width: u32, height: u32, sequence_header: &[u8]) -> Result<Self, String> {
        if width == 0 || height == 0 || width % 2 != 0 || height % 2 != 0 {
            return Err("H.264 decoder dimensions must be positive and even".to_string());
        }
        if sequence_header.is_empty() {
            return Err("H.264 sequence header is empty".to_string());
        }

        unsafe {
            MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET)
                .map_err(|error| format!("MFStartup failed: {error}"))?;

            let transform = create_decoder_mft()?;
            let input = create_video_media_type(
                &MFVideoFormat_H264,
                width,
                height,
                Some(sequence_header),
            )?;
            transform
                .SetInputType(0, &input, 0)
                .map_err(|error| format!("SetInputType failed: {error}"))?;

            let output = create_video_media_type(
                &MFVideoFormat_NV12,
                width,
                height,
                None,
            )?;
            transform
                .SetOutputType(0, &output, 0)
                .map_err(|error| format!("SetOutputType failed: {error}"))?;

            let current = transform
                .GetOutputCurrentType(0)
                .map_err(|error| format!("GetOutputCurrentType failed: {error}"))?;
            let mut stride = current.GetUINT32(&MF_MT_DEFAULT_STRIDE).unwrap_or(0);
            if stride == 0 {
                stride = width;
            }

            Ok(Self {
                transform,
                width,
                height,
                stride,
                configured: true,
            })
        }
    }

    pub fn decode(&mut self, packet: &[u8]) -> Result<Option<DecodedFrame>, String> {
        if !self.configured {
            return Err("H.264 decoder is not configured".to_string());
        }
        if packet.is_empty() {
            return Ok(None);
        }

        unsafe {
            let input = create_sample(packet)?;
            self.transform
                .ProcessInput(0, &input, 0)
                .map_err(|error| format!("ProcessInput failed: {error}"))?;

            let mut latest = None;
            loop {
                match self.read_output()? {
                    Some(frame) => latest = Some(frame),
                    None => break,
                }
            }
            Ok(latest)
        }
    }

    unsafe fn read_output(&mut self) -> Result<Option<DecodedFrame>, String> {
        self.read_output_inner(0)
    }

    unsafe fn read_output_inner(&mut self, retry: u8) -> Result<Option<DecodedFrame>, String> {
        let info = self
            .transform
            .GetOutputStreamInfo(0)
            .map_err(|error| format!("GetOutputStreamInfo failed: {error}"))?;
        let min_size = self.stride * self.height + self.stride * ((self.height + 1) / 2);
        let sample = MFCreateSample().map_err(|error| format!("MFCreateSample failed: {error}"))?;
        let buffer = MFCreateMemoryBuffer(info.cbSize.max(min_size))
            .map_err(|error| format!("MFCreateMemoryBuffer failed: {error}"))?;
        sample
            .AddBuffer(&buffer)
            .map_err(|error| format!("AddBuffer failed: {error}"))?;

        let mut output = MFT_OUTPUT_DATA_BUFFER {
            dwStreamID: 0,
            pSample: ManuallyDrop::new(Some(sample)),
            dwStatus: 0,
            pEvents: ManuallyDrop::new(None),
        };
        let mut status = 0u32;
        let result = self
            .transform
            .ProcessOutput(0, slice::from_mut(&mut output), &mut status);

        let sample = ManuallyDrop::take(&mut output.pSample);
        let events = ManuallyDrop::take(&mut output.pEvents);
        drop(events);

        match result {
            Ok(()) => {
                let Some(sample) = sample else {
                    return Ok(None);
                };
                let buffer = sample
                    .ConvertToContiguousBuffer()
                    .map_err(|error| format!("ConvertToContiguousBuffer failed: {error}"))?;
                let length = buffer
                    .GetCurrentLength()
                    .map_err(|error| format!("GetCurrentLength failed: {error}"))? as usize;
                let mut ptr = null_mut();
                buffer
                    .Lock(&mut ptr, None, None)
                    .map_err(|error| format!("Lock failed: {error}"))?;
                let nv12 = slice::from_raw_parts(ptr, length).to_vec();
                buffer
                    .Unlock()
                    .map_err(|error| format!("Unlock failed: {error}"))?;
                Ok(Some(DecodedFrame {
                    width: self.width,
                    height: self.height,
                    stride: self.stride,
                    nv12,
                }))
            }
            Err(error) if is_need_more_input(&error) => Ok(None),
            Err(error)
                if error.code()
                    == windows::Win32::Media::MediaFoundation::MF_E_TRANSFORM_STREAM_CHANGE =>
            {
                if retry >= 2 {
                    return Err(format!("ProcessOutput stream change repeated: {error}"));
                }
                let current = self
                    .transform
                    .GetOutputCurrentType(0)
                    .map_err(|error| format!("GetOutputCurrentType after change failed: {error}"))?;
                let next_stride = current.GetUINT32(&MF_MT_DEFAULT_STRIDE).unwrap_or(0);
                if next_stride > 0 {
                    self.stride = next_stride;
                }
                self.read_output_inner(retry + 1)
            }
            Err(error) => Err(format!("ProcessOutput failed: {error}")),
        }
    }
}

unsafe fn create_decoder_mft() -> Result<IMFTransform, String> {
    let input = MFT_REGISTER_TYPE_INFO {
        guidMajorType: MFMediaType_Video,
        guidSubtype: MFVideoFormat_H264,
    };
    let output = MFT_REGISTER_TYPE_INFO {
        guidMajorType: MFMediaType_Video,
        guidSubtype: MFVideoFormat_NV12,
    };
    let mut activates: *mut Option<IMFActivate> = null_mut();
    let mut count = 0u32;
    MFTEnumEx(
        MFT_CATEGORY_VIDEO_DECODER,
        MFT_ENUM_FLAG_SYNCMFT,
        Some(&input),
        Some(&output),
        &mut activates,
        &mut count,
    )
    .map_err(|error| format!("MFTEnumEx failed: {error}"))?;
    if activates.is_null() || count == 0 {
        return Err("no H.264 to NV12 decoder MFT found".to_string());
    }

    let activate = ptr::read(activates).ok_or_else(|| "decoder activate is null".to_string())?;
    CoTaskMemFree(Some(activates.cast()));
    let transform = activate
        .ActivateObject::<IMFTransform>()
        .map_err(|error| format!("ActivateObject failed: {error}"))?;
    Ok(transform)
}

unsafe fn create_video_media_type(
    subtype: *const GUID,
    width: u32,
    height: u32,
    sequence_header: Option<&[u8]>,
) -> Result<IMFMediaType, String> {
    let media_type =
        MFCreateMediaType().map_err(|error| format!("MFCreateMediaType failed: {error}"))?;
    media_type
        .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
        .map_err(|error| format!("SetGUID major type failed: {error}"))?;
    media_type
        .SetGUID(&MF_MT_SUBTYPE, subtype)
        .map_err(|error| format!("SetGUID subtype failed: {error}"))?;
    media_type
        .SetUINT32(&MF_MT_AVG_BITRATE, 8_000_000)
        .map_err(|error| format!("SetUINT32 bitrate failed: {error}"))?;
    media_type
        .SetUINT64(&MF_MT_FRAME_SIZE, ((width as u64) << 32) | height as u64)
        .map_err(|error| format!("SetUINT64 frame size failed: {error}"))?;
    media_type
        .SetUINT64(&MF_MT_FRAME_RATE, (30u64 << 32) | 1)
        .map_err(|error| format!("SetUINT64 frame rate failed: {error}"))?;
    media_type
        .SetUINT32(&MF_MT_DEFAULT_STRIDE, width)
        .map_err(|error| format!("SetUINT32 stride failed: {error}"))?;
    if let Some(header) = sequence_header {
        media_type
            .SetBlob(&MF_MT_MPEG_SEQUENCE_HEADER, header)
            .map_err(|error| format!("SetBlob sequence header failed: {error}"))?;
    }
    Ok(media_type)
}

unsafe fn create_sample(bytes: &[u8]) -> Result<IMFSample, String> {
    let buffer = MFCreateMemoryBuffer(bytes.len() as u32)
        .map_err(|error| format!("MFCreateMemoryBuffer failed: {error}"))?;
    let mut ptr = null_mut();
    buffer
        .Lock(&mut ptr, None, None)
        .map_err(|error| format!("Lock failed: {error}"))?;
    ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len());
    buffer
        .Unlock()
        .map_err(|error| format!("Unlock failed: {error}"))?;
    buffer
        .SetCurrentLength(bytes.len() as u32)
        .map_err(|error| format!("SetCurrentLength failed: {error}"))?;
    let sample = MFCreateSample().map_err(|error| format!("MFCreateSample failed: {error}"))?;
    sample
        .AddBuffer(&buffer)
        .map_err(|error| format!("AddBuffer failed: {error}"))?;
    Ok(sample)
}

fn is_need_more_input(error: &Error) -> bool {
    error.code() == windows::Win32::Media::MediaFoundation::MF_E_TRANSFORM_NEED_MORE_INPUT
}
