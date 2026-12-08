use crate::gpu_video::{attach_mf_device, GpuNv12Frame};
use crate::presenter::Nv12Color;
use std::mem::ManuallyDrop;
use std::ptr::{self, null_mut};
use std::slice;

use windows::core::{Error, GUID};
use windows::Win32::Graphics::Direct3D11::ID3D11Device;
use windows::Win32::Media::MediaFoundation::{
    IMFActivate, IMFDXGIDeviceManager, IMFMediaBuffer, IMFMediaType, IMFSample, IMFTransform,
    MFCreateMediaType, MFCreateMemoryBuffer, MFCreateSample, MFMediaType_Video,
    MFNominalRange_0_255, MFNominalRange_16_235, MFShutdown, MFStartup, MFTEnumEx,
    MFVideoChromaSubsampling_MPEG2, MFVideoChromaSubsampling_ProgressiveChroma, MFVideoFormat_H264,
    MFVideoFormat_NV12, MFVideoTransFunc_22, MFVideoTransFunc_709, MFVideoTransFunc_Log_316,
    MFVideoTransFunc_sRGB, MFVideoTransferMatrix_BT601, MFVideoTransferMatrix_BT709,
    MFSTARTUP_NOSOCKET, MFT_CATEGORY_VIDEO_DECODER, MFT_ENUM_FLAG_SYNCMFT,
    MFT_MESSAGE_COMMAND_FLUSH, MFT_MESSAGE_NOTIFY_BEGIN_STREAMING,
    MFT_MESSAGE_NOTIFY_START_OF_STREAM, MFT_OUTPUT_DATA_BUFFER, MFT_OUTPUT_DATA_BUFFER_NO_SAMPLE,
    MFT_OUTPUT_STREAM_PROVIDES_SAMPLES, MFT_REGISTER_TYPE_INFO, MF_E_ATTRIBUTENOTFOUND,
    MF_LOW_LATENCY, MF_MT_AVG_BITRATE, MF_MT_DEFAULT_STRIDE, MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE,
    MF_MT_GEOMETRIC_APERTURE, MF_MT_MAJOR_TYPE, MF_MT_MINIMUM_DISPLAY_APERTURE,
    MF_MT_MPEG_SEQUENCE_HEADER, MF_MT_PAN_SCAN_ENABLED, MF_MT_SUBTYPE, MF_MT_TRANSFER_FUNCTION,
    MF_MT_VIDEO_CHROMA_SITING, MF_MT_VIDEO_NOMINAL_RANGE, MF_MT_YUV_MATRIX, MF_VERSION,
};
use windows::Win32::System::Com::CoTaskMemFree;

#[derive(Debug, Clone)]
pub struct DecodedFrame {
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    /// Rows in the decoder's Y plane; may exceed `height` because the decoder
    /// aligns the coded size (e.g. 2340 -> 2352).
    pub plane_height: u32,
    pub nv12: Vec<u8>,
    pub color: Nv12Color,
}

impl DecodedFrame {
    /// 零拷贝视图，供 VideoPresenter 使用。
    pub fn as_frame(&self) -> crate::presenter::Nv12Frame<'_> {
        crate::presenter::Nv12Frame {
            width: self.width,
            height: self.height,
            stride: self.stride,
            plane_height: self.plane_height,
            data: &self.nv12,
            color: self.color,
        }
    }

    pub fn to_bgra(&self) -> Vec<u8> {
        let width = self.width as usize;
        let height = self.height as usize;
        let stride = self.stride as usize;
        let uv_offset = stride * (self.plane_height.max(self.height) as usize);
        let mut rgba = vec![0u8; width * height * 4];
        let color = self.color.constants();

        for y in 0..height {
            let y_row = &self.nv12[y * stride..y * stride + width];
            let uv_row = &self.nv12[uv_offset + (y / 2) * stride..];
            for x in 0..width {
                let [r, g, b] = Nv12Color::apply(
                    color,
                    y_row[x],
                    uv_row[(x / 2) * 2],
                    uv_row[(x / 2) * 2 + 1],
                );
                let index = (y * width + x) * 4;
                rgba[index] = b;
                rgba[index + 1] = g;
                rgba[index + 2] = r;
                rgba[index + 3] = 255;
            }
        }

        rgba
    }
}

struct MediaFoundation;

impl MediaFoundation {
    fn startup() -> Result<Self, String> {
        unsafe { MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET) }
            .map(|()| Self)
            .map_err(|error| format!("MFStartup failed: {error}"))
    }
}

impl Drop for MediaFoundation {
    fn drop(&mut self) {
        let _ = unsafe { MFShutdown() };
    }
}

pub struct H264Decoder {
    transform: IMFTransform,
    width: u32,
    height: u32,
    stride: u32,
    plane_height: u32,
    pending_header: Option<Vec<u8>>,
    configured: bool,
    output_buffer: OutputBuffer,
    color: Nv12Color,
    dxgi_manager: Option<IMFDXGIDeviceManager>,
    // Fields are dropped in order: release the transform before MFShutdown.
    _media_foundation: MediaFoundation,
}

#[derive(Default)]
struct OutputBuffer(Option<(u32, IMFMediaBuffer)>);

impl OutputBuffer {
    fn get(&mut self, capacity: u32) -> Result<IMFMediaBuffer, String> {
        if let Some((existing, buffer)) = &self.0 {
            if *existing >= capacity {
                unsafe { buffer.SetCurrentLength(0) }
                    .map_err(|error| format!("reset MFT output buffer length: {error}"))?;
                return Ok(buffer.clone());
            }
        }
        let buffer = unsafe { MFCreateMemoryBuffer(capacity) }
            .map_err(|error| format!("allocate MFT output buffer: {error}"))?;
        self.0 = Some((capacity, buffer.clone()));
        Ok(buffer)
    }
}

fn output_color(media_type: &IMFMediaType) -> Nv12Color {
    // Never infer range or matrix from the size alone. A MFT with missing
    // attributes keeps the existing fallback independently for each value.
    unsafe {
        Nv12Color {
            limited: media_type.GetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE).ok()
                == Some(MFNominalRange_16_235.0 as u32),
            bt709: media_type.GetUINT32(&MF_MT_YUV_MATRIX).ok()
                == Some(MFVideoTransferMatrix_BT709.0 as u32),
        }
    }
}

fn gpu_output_color(media_type: &IMFMediaType) -> Result<Nv12Color, String> {
    let read = |attr| match unsafe { media_type.GetUINT32(attr) } {
        Ok(value) => Ok(value as i32),
        Err(error) if error.code() == MF_E_ATTRIBUTENOTFOUND => Ok(0),
        Err(error) => Err(format!("read GPU color metadata: {error}")),
    };
    let range = read(&MF_MT_VIDEO_NOMINAL_RANGE)?;
    let matrix = read(&MF_MT_YUV_MATRIX)?;
    let transfer = read(&MF_MT_TRANSFER_FUNCTION)?;
    let siting = read(&MF_MT_VIDEO_CHROMA_SITING)?;
    if ![0, MFNominalRange_0_255.0, MFNominalRange_16_235.0].contains(&range)
        || ![
            0,
            MFVideoTransferMatrix_BT601.0,
            MFVideoTransferMatrix_BT709.0,
        ]
        .contains(&matrix)
        // Match legacy encoded-light YUV-to-RGB output: no remapping of
        // the transfer curve. The local phone capture reports Log_316.
        || ![
            0,
            MFVideoTransFunc_22.0,
            MFVideoTransFunc_709.0,
            MFVideoTransFunc_Log_316.0,
            MFVideoTransFunc_sRGB.0,
        ]
        .contains(&transfer)
        || ![
            0,
            MFVideoChromaSubsampling_MPEG2.0,
            MFVideoChromaSubsampling_MPEG2.0 | MFVideoChromaSubsampling_ProgressiveChroma.0,
        ]
        .contains(&siting)
    {
        return Err(format!("unsupported GPU color metadata (range={range}, matrix={matrix}, transfer={transfer}, siting={siting})"));
    }
    Ok(Nv12Color {
        limited: range == MFNominalRange_16_235.0,
        bt709: matrix == MFVideoTransferMatrix_BT709.0,
    })
}

fn validate_gpu_aperture(media_type: &IMFMediaType, width: u32, height: u32) -> Result<(), String> {
    // We crop padding at the bottom/right to the negotiated scrcpy dimensions.
    // Unusual origins and pan/scan need different source rect handling.
    if unsafe { media_type.GetUINT32(&MF_MT_PAN_SCAN_ENABLED) }.ok() == Some(1) {
        return Err("GPU renderer does not support pan/scan apertures".into());
    }
    for attr in [&MF_MT_MINIMUM_DISPLAY_APERTURE, &MF_MT_GEOMETRIC_APERTURE] {
        // MFVideoArea = x/y MFOffset (four bytes each), then a signed SIZE.
        let mut area = [0; 16];
        let mut length = 0;
        match unsafe { media_type.GetBlob(attr, &mut area, Some(&mut length)) } {
            Err(error) if error.code() == MF_E_ATTRIBUTENOTFOUND => continue,
            Err(error) => return Err(format!("read GPU aperture: {error}")),
            Ok(()) if length == 16 => {}
            Ok(()) => return Err("invalid GPU aperture size".into()),
        }
        let w = i32::from_le_bytes(area[8..12].try_into().unwrap());
        let h = i32::from_le_bytes(area[12..16].try_into().unwrap());
        if area[..8] != [0; 8]
            || i64::from(w) < i64::from(width)
            || i64::from(h) < i64::from(height)
        {
            return Err("GPU renderer does not support this visible aperture".into());
        }
    }
    Ok(())
}

enum DecodedVideo {
    Cpu(DecodedFrame),
    Gpu(GpuNv12Frame),
}

enum ReadOutput {
    Frame(DecodedVideo),
    EventOnly,
    NeedsInput,
}

fn has_output_sample(status: u32, sample_present: bool) -> bool {
    let no_sample = MFT_OUTPUT_DATA_BUFFER_NO_SAMPLE.0 as u32;
    sample_present && status & no_sample != no_sample
}

fn drain_output(
    mut read: impl FnMut() -> Result<ReadOutput, String>,
) -> Result<Option<DecodedVideo>, String> {
    let mut latest = None;
    let mut empty_count = 0;
    loop {
        match read()? {
            ReadOutput::Frame(frame) => {
                latest = Some(frame);
                empty_count = 0;
            }
            ReadOutput::EventOnly => {
                empty_count += 1;
                if empty_count > 16 {
                    return Err("MFT made no output progress".into());
                }
            }
            ReadOutput::NeedsInput => return Ok(latest),
        }
    }
}

impl H264Decoder {
    pub fn new(width: u32, height: u32, sequence_header: &[u8]) -> Result<Self, String> {
        Self::create(width, height, sequence_header, None)
    }

    /// The caller keeps an MTA apartment alive on the decoder thread.
    pub fn new_gpu(
        width: u32,
        height: u32,
        sequence_header: &[u8],
        device: &ID3D11Device,
    ) -> Result<Self, String> {
        Self::create(width, height, sequence_header, Some(device))
    }

    fn create(
        width: u32,
        height: u32,
        sequence_header: &[u8],
        device: Option<&ID3D11Device>,
    ) -> Result<Self, String> {
        if width == 0 || height == 0 || width % 2 != 0 || height % 2 != 0 {
            return Err("H.264 decoder dimensions must be positive and even".to_string());
        }
        if sequence_header.is_empty() {
            return Err("H.264 sequence header is empty".to_string());
        }

        let media_foundation = MediaFoundation::startup()?;
        unsafe {
            let transform = create_decoder_mft()?;
            let dxgi_manager = device
                .map(|device| attach_mf_device(&transform, device))
                .transpose()?;
            let attributes = transform
                .GetAttributes()
                .map_err(|error| format!("GetAttributes failed: {error}"))?;
            attributes
                .SetUINT32(&MF_LOW_LATENCY, 1)
                .map_err(|error| format!("SetUINT32 MF_LOW_LATENCY failed: {error}"))?;
            let input =
                create_video_media_type(&MFVideoFormat_H264, width, height, Some(sequence_header))?;
            transform
                .SetInputType(0, &input, 0)
                .map_err(|error| format!("SetInputType failed: {error}"))?;

            let output = create_video_media_type(&MFVideoFormat_NV12, width, height, None)?;
            transform
                .SetOutputType(0, &output, 0)
                .map_err(|error| format!("SetOutputType failed: {error}"))?;
            if dxgi_manager.is_some() {
                transform
                    .ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)
                    .and_then(|()| transform.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0))
                    .map_err(|error| format!("start DXGI decoder: {error}"))?;
            }

            let current = transform
                .GetOutputCurrentType(0)
                .map_err(|error| format!("GetOutputCurrentType failed: {error}"))?;
            if dxgi_manager.is_some() {
                validate_gpu_aperture(&current, width, height)?;
            }
            let mut stride = current.GetUINT32(&MF_MT_DEFAULT_STRIDE).unwrap_or(0);
            if stride == 0 {
                stride = width;
            }

            Ok(Self {
                transform,
                width,
                height,
                stride,
                plane_height: height,
                pending_header: Some(sequence_header.to_vec()),
                configured: true,
                output_buffer: OutputBuffer::default(),
                color: if dxgi_manager.is_some() {
                    gpu_output_color(&current)?
                } else {
                    output_color(&current)
                },
                dxgi_manager,
                _media_foundation: media_foundation,
            })
        }
    }

    /// Discard the old reference chain and resume at the next IDR using
    /// in-band SPS/PPS. Reuse the existing MFT and Media Foundation session.
    pub fn restart_from_header(&mut self, header: &[u8]) -> Result<(), String> {
        if header.is_empty() {
            return Err("H.264 sequence header is empty".to_string());
        }
        unsafe { self.transform.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0) }
            .map_err(|error| format!("flush H.264 decoder failed: {error}"))?;
        if self.dxgi_manager.is_some() {
            unsafe {
                self.transform
                    .ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)
            }
            .map_err(|error| format!("restart DXGI decoder: {error}"))?;
        }
        self.pending_header = Some(header.to_vec());
        Ok(())
    }

    pub fn decode(&mut self, packet: &[u8]) -> Result<Option<DecodedFrame>, String> {
        self.decode_video(packet)?
            .map(|frame| match frame {
                DecodedVideo::Cpu(frame) => Ok(frame),
                DecodedVideo::Gpu(_) => Err("expected a CPU NV12 frame".into()),
            })
            .transpose()
    }

    pub fn decode_surface(&mut self, packet: &[u8]) -> Result<Option<GpuNv12Frame>, String> {
        self.decode_video(packet)?
            .map(|frame| match frame {
                DecodedVideo::Gpu(frame) => Ok(frame),
                DecodedVideo::Cpu(_) => Err("expected a GPU NV12 frame".into()),
            })
            .transpose()
    }

    fn decode_video(&mut self, packet: &[u8]) -> Result<Option<DecodedVideo>, String> {
        if !self.configured {
            return Err("H.264 decoder is not configured".to_string());
        }
        if packet.is_empty() {
            return Ok(None);
        }

        unsafe {
            let input = match self.pending_header.take() {
                Some(mut merged) => {
                    merged.extend_from_slice(packet);
                    create_sample(&merged)?
                }
                None => create_sample(packet)?,
            };
            self.transform
                .ProcessInput(0, &input, 0)
                .map_err(|error| format!("ProcessInput failed: {error}"))?;

            drain_output(|| self.read_output_inner(0))
        }
    }

    /// After MF_E_TRANSFORM_STREAM_CHANGE the client must pick and set an
    /// output type again; choose the decoder's own NV12 offer.
    unsafe fn select_nv12_output_type(&mut self) -> Result<IMFMediaType, String> {
        let mut index = 0u32;
        loop {
            let candidate = self
                .transform
                .GetOutputAvailableType(0, index)
                .map_err(|error| format!("GetOutputAvailableType failed: {error}"))?;
            let subtype = candidate
                .GetGUID(&MF_MT_SUBTYPE)
                .map_err(|error| format!("GetGUID subtype failed: {error}"))?;
            if subtype == MFVideoFormat_NV12 {
                self.transform
                    .SetOutputType(0, &candidate, 0)
                    .map_err(|error| format!("SetOutputType after change failed: {error}"))?;
                return self
                    .transform
                    .GetOutputCurrentType(0)
                    .map_err(|error| format!("GetOutputCurrentType after change failed: {error}"));
            }
            index += 1;
        }
    }

    unsafe fn read_output_inner(&mut self, retry: u8) -> Result<ReadOutput, String> {
        let info = self
            .transform
            .GetOutputStreamInfo(0)
            .map_err(|error| format!("GetOutputStreamInfo failed: {error}"))?;
        let rows = self.plane_height.max(self.height);
        let min_size = self.stride * rows + self.stride * ((rows + 1) / 2);
        let sample = if self.dxgi_manager.is_some()
            || info.dwFlags & MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32 != 0
        {
            None
        } else {
            // ProcessOutput is synchronous and we copy only successful output.
            // A fresh sample prevents frame attributes leaking between calls.
            let sample =
                MFCreateSample().map_err(|error| format!("MFCreateSample failed: {error}"))?;
            let buffer = self.output_buffer.get(info.cbSize.max(min_size))?;
            sample
                .AddBuffer(&buffer)
                .map_err(|error| format!("AddBuffer failed: {error}"))?;
            Some(sample)
        };

        let mut output = MFT_OUTPUT_DATA_BUFFER {
            dwStreamID: 0,
            pSample: ManuallyDrop::new(sample),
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
        if std::env::var_os("SLATE_MFT_TRACE").is_some() {
            eprintln!(
                "mft ProcessOutput -> {:?} dwStatus={:#x} status={:#x} cbSize={} stride={}",
                result.as_ref().map_err(|e| e.code()),
                output.dwStatus,
                status,
                info.cbSize,
                self.stride
            );
        }

        match result {
            Ok(()) => {
                if !has_output_sample(output.dwStatus, sample.is_some()) {
                    return Ok(ReadOutput::EventOnly);
                }
                let sample = sample.expect("verified output sample");
                if self.dxgi_manager.is_some() {
                    let frame = GpuNv12Frame::new(sample, (self.width, self.height), self.color)?;
                    return Ok(ReadOutput::Frame(DecodedVideo::Gpu(frame)));
                }
                let buffer = sample
                    .ConvertToContiguousBuffer()
                    .map_err(|error| format!("ConvertToContiguousBuffer failed: {error}"))?;
                let length = buffer
                    .GetCurrentLength()
                    .map_err(|error| format!("GetCurrentLength failed: {error}"))?
                    as usize;
                let mut ptr = null_mut();
                buffer
                    .Lock(&mut ptr, None, None)
                    .map_err(|error| format!("Lock failed: {error}"))?;
                let nv12 = slice::from_raw_parts(ptr, length).to_vec();
                buffer
                    .Unlock()
                    .map_err(|error| format!("Unlock failed: {error}"))?;
                Ok(ReadOutput::Frame(DecodedVideo::Cpu(DecodedFrame {
                    width: self.width,
                    height: self.height,
                    stride: self.stride,
                    plane_height: self.plane_height,
                    nv12,
                    color: self.color,
                })))
            }
            Err(error) if is_need_more_input(&error) => Ok(ReadOutput::NeedsInput),
            Err(error)
                if error.code()
                    == windows::Win32::Media::MediaFoundation::MF_E_TRANSFORM_STREAM_CHANGE =>
            {
                if retry >= 2 {
                    return Err(format!("ProcessOutput stream change repeated: {error}"));
                }
                let current = self.select_nv12_output_type()?;
                if self.dxgi_manager.is_some() {
                    validate_gpu_aperture(&current, self.width, self.height)?;
                    self.color = gpu_output_color(&current)?;
                } else {
                    self.color = output_color(&current);
                }
                let next_stride = current.GetUINT32(&MF_MT_DEFAULT_STRIDE).unwrap_or(0);
                let size = current.GetUINT64(&MF_MT_FRAME_SIZE).unwrap_or(0);
                if std::env::var_os("SLATE_MFT_TRACE").is_some() {
                    eprintln!(
                        "mft stream change: frame_size={}x{} default_stride={next_stride}",
                        size >> 32,
                        size & 0xffff_ffff
                    );
                }
                let coded_width = (size >> 32) as u32;
                let coded_height = (size & 0xffff_ffff) as u32;
                if coded_height > 0 {
                    self.plane_height = coded_height;
                }
                self.stride = if next_stride > 0 {
                    next_stride
                } else if coded_width > 0 {
                    coded_width
                } else {
                    self.stride
                };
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn event_only_output_does_not_truncate_the_drain_and_no_sample_is_not_a_frame() {
        let frame = DecodedFrame {
            width: 2,
            height: 2,
            stride: 2,
            plane_height: 2,
            nv12: vec![16; 6],
            color: Nv12Color::default(),
        };
        let mut outputs = [
            ReadOutput::EventOnly,
            ReadOutput::Frame(DecodedVideo::Cpu(frame)),
            ReadOutput::EventOnly,
            ReadOutput::NeedsInput,
        ]
        .into_iter();
        let delivered = drain_output(|| {
            Ok(outputs
                .next()
                .expect("drain read again after NEED_MORE_INPUT"))
        })
        .unwrap();
        let Some(DecodedVideo::Cpu(delivered)) = delivered else {
            panic!("expected CPU frame")
        };
        assert_eq!(delivered.nv12, [16; 6]);
        assert!(!has_output_sample(0x300, true));
        assert!(!has_output_sample(0, false));
        assert!(has_output_sample(0x0100_0000, true)); // INCOMPLETE is not NO_SAMPLE
    }

    #[test]
    fn output_storage_reuses_capacity_clears_length_and_grows_only_as_needed() {
        let _mf = MediaFoundation::startup().unwrap();
        let mut storage = OutputBuffer::default();
        let first = storage.get(4096).unwrap();
        unsafe { first.SetCurrentLength(4096).unwrap() };
        let reused = storage.get(2048).unwrap();
        assert_eq!(first, reused);
        assert_eq!(unsafe { reused.GetCurrentLength().unwrap() }, 0);
        let larger = storage.get(8192).unwrap();
        assert_ne!(first, larger);
        assert!(unsafe { larger.GetMaxLength().unwrap() } >= 8192);
    }

    #[test]
    fn output_color_uses_only_explicit_media_type_attributes() {
        let _mf = MediaFoundation::startup().unwrap();
        unsafe {
            let media_type = MFCreateMediaType().unwrap();
            assert_eq!(output_color(&media_type), Nv12Color::default());
            media_type
                .SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)
                .unwrap();
            assert_eq!(
                output_color(&media_type),
                Nv12Color {
                    limited: true,
                    bt709: false
                }
            );
            media_type
                .SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32)
                .unwrap();
            assert_eq!(
                output_color(&media_type),
                Nv12Color {
                    limited: true,
                    bt709: true
                }
            );
        }
    }

    #[test]
    fn gpu_output_color_preserves_known_sdr_and_rejects_other_matrices() {
        let _mf = MediaFoundation::startup().unwrap();
        unsafe {
            let media_type = MFCreateMediaType().unwrap();
            assert_eq!(gpu_output_color(&media_type).unwrap(), Nv12Color::default());
            media_type
                .SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32)
                .unwrap();
            assert!(gpu_output_color(&media_type).unwrap().bt709);
            media_type.SetUINT32(&MF_MT_VIDEO_CHROMA_SITING, 1).unwrap(); // MPEG-1 centered
            assert!(gpu_output_color(&media_type).is_err());
            media_type.SetUINT32(&MF_MT_VIDEO_CHROMA_SITING, 0).unwrap();
            media_type.SetUINT32(&MF_MT_YUV_MATRIX, 4).unwrap(); // BT.2020
            assert!(gpu_output_color(&media_type).is_err());
        }
    }
}
