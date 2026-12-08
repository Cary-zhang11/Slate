//! GPU transport for the experimental Media Foundation → D3D11 native path.

use crate::presenter::Nv12Color;
use std::{ffi::c_void, marker::PhantomData, mem::ManuallyDrop, rc::Rc};
use windows::core::{IUnknown, Interface};
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::{Direct3D11::*, Dxgi::Common::*};
use windows::Win32::Media::MediaFoundation::{
    IMFDXGIBuffer, IMFDXGIDeviceManager, IMFSample, IMFTransform, MFCreateDXGIDeviceManager,
    MFT_MESSAGE_SET_D3D_MANAGER, MF_SA_D3D11_AWARE,
};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

pub struct VideoCom(PhantomData<Rc<()>>);

impl VideoCom {
    /// Initialize the calling video worker as MTA; the guard must stay on that worker.
    pub fn enter() -> Result<Self, String> {
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok() }
            .map_err(|error| format!("initialize video COM apartment: {error}"))?;
        Ok(Self(PhantomData))
    }
}

impl Drop for VideoCom {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}

pub(crate) fn attach_mf_device(
    transform: &IMFTransform,
    device: &ID3D11Device,
) -> Result<IMFDXGIDeviceManager, String> {
    unsafe {
        if transform
            .GetAttributes()
            .and_then(|a| a.GetUINT32(&MF_SA_D3D11_AWARE))
            .ok()
            != Some(1)
        {
            return Err("H.264 decoder is not D3D11 aware".into());
        }
        let context = device
            .GetImmediateContext()
            .map_err(|error| error.to_string())?;
        let multithread = context
            .cast::<ID3D11Multithread>()
            .map_err(|error| format!("D3D11 context lacks multithread protection: {error}"))?;
        // Media Foundation and Slate can both access the immediate context.
        let _ = multithread.SetMultithreadProtected(true);
        let mut token = 0;
        let mut manager = None;
        MFCreateDXGIDeviceManager(&mut token, &mut manager)
            .map_err(|error| format!("create DXGI device manager: {error}"))?;
        let manager = manager.ok_or("DXGI device manager missing")?;
        manager
            .ResetDevice(device, token)
            .map_err(|error| format!("register presenter D3D11 device: {error}"))?;
        let unknown: IUnknown = manager.cast().map_err(|error| error.to_string())?;
        transform
            .ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, unknown.as_raw() as usize)
            .map_err(|error| format!("attach D3D11 device to H.264 decoder: {error}"))?;
        Ok(manager)
    }
}

/// The decoder can recycle the surface when the sample is released. Keep the
/// original sample on the decoding COM worker until the D3D11 blit is submitted.
pub struct GpuNv12Frame {
    sample: IMFSample,
    size: (u32, u32),
    color: Nv12Color,
}

impl GpuNv12Frame {
    pub(crate) fn new(
        sample: IMFSample,
        size: (u32, u32),
        color: Nv12Color,
    ) -> Result<Self, String> {
        // Refuse software fallback from MF: only a real DXGI sample enters this path.
        unsafe { sample.GetBufferByIndex(0) }
            .and_then(|buffer| buffer.cast::<IMFDXGIBuffer>())
            .map_err(|error| format!("H.264 output was not a DXGI surface: {error}"))?;
        Ok(Self {
            sample,
            size,
            color,
        })
    }

    pub fn size(&self) -> (u32, u32) {
        self.size
    }
}

pub(crate) struct Nv12Blitter {
    video: ID3D11VideoDevice,
    context: ID3D11VideoContext1,
    enumerator: ID3D11VideoProcessorEnumerator,
    processor: ID3D11VideoProcessor,
    geometry: ((u32, u32), (u32, u32)),
    colorspace: DXGI_COLOR_SPACE_TYPE,
}

impl Nv12Blitter {
    /// Convert one decoder surface into the existing swap-chain back buffer.
    pub(crate) fn blit(
        cache: &mut Option<Self>,
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        target: &ID3D11Texture2D,
        frame: &GpuNv12Frame,
    ) -> Result<(), String> {
        const RGB: DXGI_COLOR_SPACE_TYPE = DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709;
        let buffer: IMFDXGIBuffer = unsafe { frame.sample.GetBufferByIndex(0) }
            .and_then(|buffer| buffer.cast())
            .map_err(|error| error.to_string())?;
        let mut raw: *mut c_void = std::ptr::null_mut();
        unsafe { buffer.GetResource(&ID3D11Texture2D::IID, &mut raw) }
            .map_err(|error| format!("get decoder D3D11 texture: {error}"))?;
        if raw.is_null() {
            return Err("decoder returned a null D3D11 texture".into());
        }
        let input = unsafe { ID3D11Texture2D::from_raw(raw) };
        let slice = unsafe { buffer.GetSubresourceIndex() }.map_err(|error| error.to_string())?;
        let mut source = D3D11_TEXTURE2D_DESC::default();
        let mut dest = D3D11_TEXTURE2D_DESC::default();
        let (width, height) = frame.size;
        unsafe {
            input.GetDesc(&mut source);
            target.GetDesc(&mut dest);
        }
        if width == 0
            || height == 0
            || width > source.Width
            || height > source.Height
            || source.Format != DXGI_FORMAT_NV12
            || source.MipLevels != 1
            || slice >= source.ArraySize
            || dest.Format != DXGI_FORMAT_B8G8R8A8_UNORM
            || unsafe { input.GetDevice() }.ok().as_ref() != Some(device)
        {
            return Err("incompatible D3D11 decoder surface".into());
        }
        let geometry = (frame.size, (dest.Width, dest.Height));
        let colorspace = match (frame.color.limited, frame.color.bt709) {
            (false, false) => DXGI_COLOR_SPACE_YCBCR_FULL_G22_LEFT_P601,
            (true, false) => DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P601,
            (false, true) => DXGI_COLOR_SPACE_YCBCR_FULL_G22_LEFT_P709,
            (true, true) => DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709,
        };
        unsafe {
            if cache
                .as_ref()
                .is_none_or(|old| old.geometry != geometry || old.colorspace != colorspace)
            {
                let video = device
                    .cast::<ID3D11VideoDevice>()
                    .map_err(|error| error.to_string())?;
                let ctx = context
                    .cast::<ID3D11VideoContext1>()
                    .map_err(|error| error.to_string())?;
                let content = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
                    InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
                    InputFrameRate: DXGI_RATIONAL {
                        Numerator: 60,
                        Denominator: 1,
                    },
                    InputWidth: width,
                    InputHeight: height,
                    OutputFrameRate: DXGI_RATIONAL {
                        Numerator: 60,
                        Denominator: 1,
                    },
                    OutputWidth: dest.Width,
                    OutputHeight: dest.Height,
                    Usage: D3D11_VIDEO_USAGE_OPTIMAL_SPEED,
                };
                let enumerator = video
                    .CreateVideoProcessorEnumerator(&content)
                    .map_err(|error| format!("enumerate video processor: {error}"))?;
                let capabilities = enumerator
                    .cast::<ID3D11VideoProcessorEnumerator1>()
                    .map_err(|error| error.to_string())?;
                if !capabilities
                    .CheckVideoProcessorFormatConversion(
                        source.Format,
                        colorspace,
                        dest.Format,
                        RGB,
                    )
                    .map_err(|error| error.to_string())?
                    .as_bool()
                {
                    return Err("video processor cannot preserve the NV12 color space".into());
                }
                let processor = video
                    .CreateVideoProcessor(&enumerator, 0)
                    .map_err(|error| format!("create video processor: {error}"))?;
                let src = RECT {
                    left: 0,
                    top: 0,
                    right: width as i32,
                    bottom: height as i32,
                };
                let dst = RECT {
                    left: 0,
                    top: 0,
                    right: dest.Width as i32,
                    bottom: dest.Height as i32,
                };
                ctx.VideoProcessorSetStreamAutoProcessingMode(&processor, 0, false);
                ctx.VideoProcessorSetStreamSourceRect(&processor, 0, true, Some(&src));
                ctx.VideoProcessorSetStreamDestRect(&processor, 0, true, Some(&dst));
                ctx.VideoProcessorSetOutputTargetRect(&processor, true, Some(&dst));
                ctx.VideoProcessorSetStreamColorSpace1(&processor, 0, colorspace);
                ctx.VideoProcessorSetOutputColorSpace1(&processor, RGB);
                ctx.VideoProcessorSetOutputAlphaFillMode(
                    &processor,
                    D3D11_VIDEO_PROCESSOR_ALPHA_FILL_MODE_OPAQUE,
                    0,
                );
                *cache = Some(Self {
                    video,
                    context: ctx,
                    enumerator,
                    processor,
                    geometry,
                    colorspace,
                });
            }
            let Self {
                video,
                context: ctx,
                enumerator,
                processor,
                ..
            } = cache.as_ref().unwrap();
            let input_desc = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
                FourCC: 0,
                ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
                Anonymous: D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0 {
                    Texture2D: D3D11_TEX2D_VPIV {
                        MipSlice: 0,
                        ArraySlice: slice,
                    },
                },
            };
            let output_desc = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
                ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
                Anonymous: D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0 {
                    Texture2D: D3D11_TEX2D_VPOV { MipSlice: 0 },
                },
            };
            let mut view = None;
            let mut output = None;
            video
                .CreateVideoProcessorInputView(&input, enumerator, &input_desc, Some(&mut view))
                .map_err(|error| format!("bind decoder texture to video processor: {error}"))?;
            video
                .CreateVideoProcessorOutputView(target, enumerator, &output_desc, Some(&mut output))
                .map_err(|error| format!("bind swap-chain buffer to video processor: {error}"))?;
            let output = output.ok_or("video processor output view missing")?;
            let mut stream = D3D11_VIDEO_PROCESSOR_STREAM {
                Enable: true.into(),
                pInputSurface: ManuallyDrop::new(Some(
                    view.ok_or("video processor input view missing")?,
                )),
                ..Default::default()
            };
            let result =
                ctx.VideoProcessorBlt(processor, &output, 0, std::slice::from_ref(&stream));
            ManuallyDrop::drop(&mut stream.pInputSurface);
            result.map_err(|error| format!("GPU NV12 present blit: {error}"))
        }
    }
}
