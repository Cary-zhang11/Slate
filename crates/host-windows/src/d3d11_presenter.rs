use std::ffi::c_void;

use windows::core::Interface as _;
use windows::Win32::Foundation::{HMODULE, HWND};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_11_0};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D, D3D11_CPU_ACCESS_WRITE,
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_WRITE,
    D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_UNSPECIFIED, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory2, IDXGIAdapter, IDXGIFactory2, IDXGIOutput, IDXGISwapChain,
    DXGI_CREATE_FACTORY_FLAGS, DXGI_PRESENT, DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1,
    DXGI_SWAP_CHAIN_FLAG, DXGI_SWAP_CHAIN_FULLSCREEN_DESC, DXGI_SWAP_EFFECT_DISCARD,
    DXGI_USAGE_RENDER_TARGET_OUTPUT,
};

pub struct D3d11Presenter {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    swap_chain: IDXGISwapChain,
    width: u32,
    height: u32,
    /// 缓存的 staging 纹理：每帧 CreateTexture2D 是原生路径最大的单帧开销，
    /// 只有尺寸变化才重建。
    staging: Option<ID3D11Texture2D>,
}

impl D3d11Presenter {
    pub fn new(hwnd: isize, width: u32, height: u32) -> Result<Self, String> {
        if width == 0 || height == 0 {
            return Err("presenter dimensions must be positive".to_string());
        }
        let target = HWND(hwnd as *mut c_void);
        if target.0.is_null() {
            return Err("presenter target HWND is null".to_string());
        }

        let feature_levels = [D3D_FEATURE_LEVEL_11_0];
        let mut device: Option<ID3D11Device> = None;
        let mut context: Option<ID3D11DeviceContext> = None;
        let mut selected = D3D_FEATURE_LEVEL_11_0;
        unsafe {
            D3D11CreateDevice(
                None::<&IDXGIAdapter>,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&feature_levels),
                D3D11_SDK_VERSION,
                Some(&mut device),
                Some(&mut selected),
                Some(&mut context),
            )
            .map_err(|error| format!("D3D11CreateDevice failed: {error}"))?;
        }
        let device = device.ok_or_else(|| "D3D11 device missing".to_string())?;
        let context = context.ok_or_else(|| "D3D11 context missing".to_string())?;
        let _ = selected;

        let factory: IDXGIFactory2 = unsafe {
            CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0))
                .map_err(|error| format!("CreateDXGIFactory2 failed: {error}"))?
        };
        let desc = swap_chain_desc1(width, height);
        let fullscreen = fullscreen_desc();
        let swap_chain1 = unsafe {
            factory
                .CreateSwapChainForHwnd(
                    &device,
                    target,
                    &desc,
                    fullscreen.as_ref().map(|value| value as *const _),
                    None::<&IDXGIOutput>,
                )
                .map_err(|error| {
                    format!(
                        "CreateSwapChainForHwnd failed for hwnd {hwnd:#x} {width}x{height}: {error}"
                    )
                })?
        };
        let swap_chain = swap_chain1
            .cast::<IDXGISwapChain>()
            .map_err(|error| format!("IDXGISwapChain cast failed: {error}"))?;

        Ok(Self {
            device,
            context,
            swap_chain,
            width,
            height,
            staging: None,
        })
    }

    pub fn resize(&mut self, width: u32, height: u32) -> Result<(), String> {
        if width == 0 || height == 0 {
            return Err("presenter dimensions must be positive".to_string());
        }
        if width == self.width && height == self.height {
            return Ok(());
        }
        unsafe {
            self.swap_chain
                .ResizeBuffers(
                    2,
                    width,
                    height,
                    DXGI_FORMAT_B8G8R8A8_UNORM,
                    DXGI_SWAP_CHAIN_FLAG(0),
                )
                .map_err(|error| format!("ResizeBuffers failed: {error}"))?;
        }
        self.width = width;
        self.height = height;
        // 尺寸变化后旧 staging 纹理作废，下一帧按需重建。
        self.staging = None;
        Ok(())
    }

    pub fn present_bgra(&mut self, bgra: &[u8], width: u32, height: u32) -> Result<(), String> {
        if width == 0 || height == 0 {
            return Err("frame dimensions must be positive".to_string());
        }
        let source = if width == self.width && height == self.height {
            bgra.to_vec()
        } else {
            scale_bgra(bgra, width, height, self.width, self.height)
        };

        if self.staging.is_none() {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: self.width,
                Height: self.height,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
                MiscFlags: 0,
            };
            let mut staging: Option<ID3D11Texture2D> = None;
            unsafe {
                self.device
                    .CreateTexture2D(&desc, None, Some(&mut staging))
                    .map_err(|error| format!("CreateTexture2D failed: {error}"))?;
            }
            self.staging = Some(staging.ok_or_else(|| "staging texture missing".to_string())?);
        }
        let staging = self.staging.as_ref().unwrap().clone();
        let dst_width = self.width;
        let dst_height = self.height;

        unsafe {
            let mut mapped: D3D11_MAPPED_SUBRESOURCE = std::mem::zeroed();
            self.context
                .Map(&staging, 0, D3D11_MAP_WRITE, 0, Some(&mut mapped))
                .map_err(|error| format!("Map failed: {error}"))?;
            let dst = std::slice::from_raw_parts_mut(
                mapped.pData.cast::<u8>(),
                mapped.RowPitch as usize * dst_height as usize,
            );
            copy_rows(
                dst,
                mapped.RowPitch as usize,
                &source,
                dst_width,
                dst_height,
            )?;
            self.context.Unmap(&staging, 0);

            let back_buffer: ID3D11Texture2D = self
                .swap_chain
                .GetBuffer(0)
                .map_err(|error| format!("GetBuffer failed: {error}"))?;
            self.context.CopyResource(&back_buffer, &staging);
            self.swap_chain
                .Present(1, DXGI_PRESENT(0))
                .ok()
                .map_err(|error| format!("Present failed: {error}"))?;
        }
        Ok(())
    }
}

fn swap_chain_desc1(width: u32, height: u32) -> DXGI_SWAP_CHAIN_DESC1 {
    DXGI_SWAP_CHAIN_DESC1 {
        Width: width,
        Height: height,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        Stereo: false.into(),
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
        BufferCount: 2,
        Scaling: DXGI_SCALING_STRETCH,
        SwapEffect: DXGI_SWAP_EFFECT_DISCARD,
        AlphaMode: DXGI_ALPHA_MODE_UNSPECIFIED,
        Flags: 0,
    }
}

fn fullscreen_desc() -> Option<DXGI_SWAP_CHAIN_FULLSCREEN_DESC> {
    None
}

fn copy_rows(
    dst: &mut [u8],
    dst_stride: usize,
    src: &[u8],
    width: u32,
    height: u32,
) -> Result<(), String> {
    let row_bytes = width as usize * 4;
    let needed = row_bytes
        .checked_mul(height as usize)
        .ok_or_else(|| "frame size overflow".to_string())?;
    if src.len() < needed {
        return Err(format!("frame buffer too small: {} < {needed}", src.len()));
    }
    if dst_stride < row_bytes {
        return Err(format!(
            "destination stride too small: {dst_stride} < {row_bytes}"
        ));
    }
    for y in 0..height as usize {
        let dst_start = y * dst_stride;
        let src_start = y * row_bytes;
        dst[dst_start..dst_start + row_bytes]
            .copy_from_slice(&src[src_start..src_start + row_bytes]);
    }
    Ok(())
}

fn scale_bgra(
    src: &[u8],
    src_width: u32,
    src_height: u32,
    dst_width: u32,
    dst_height: u32,
) -> Vec<u8> {
    let dst_len = dst_width as usize * dst_height as usize * 4;
    let src_len = src_width as usize * src_height as usize * 4;
    if dst_width == 0 || dst_height == 0 || src_width == 0 || src_height == 0 || src.len() < src_len
    {
        return vec![0; dst_len];
    }
    let mut dst = vec![0u8; dst_len];
    for y in 0..dst_height as usize {
        let sy = (y as u64 * src_height as u64 / dst_height as u64) as usize;
        for x in 0..dst_width as usize {
            let sx = (x as u64 * src_width as u64 / dst_width as u64) as usize;
            let src_start = (sy * src_width as usize + sx) * 4;
            let dst_start = (y * dst_width as usize + x) * 4;
            dst[dst_start..dst_start + 4].copy_from_slice(&src[src_start..src_start + 4]);
        }
    }
    dst
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bgra_copy_rejects_short_buffer() {
        let mut dst = [0u8; 32];
        assert!(copy_rows(&mut dst, 8, &[], 2, 2).is_err());
        assert!(copy_rows(&mut dst, 8, &[0; 16], 2, 2).is_ok());
    }

    #[test]
    fn bgra_copy_rejects_small_stride() {
        let mut dst = [0u8; 16];
        assert!(copy_rows(&mut dst, 4, &[0; 16], 2, 2).is_err());
    }

    #[test]
    fn scale_bgra_expands_single_pixel() {
        let src = [1u8, 2, 3, 4];
        let scaled = scale_bgra(&src, 1, 1, 2, 2);
        assert_eq!(scaled.len(), 16);
        assert_eq!(&scaled[0..4], &src);
        assert_eq!(&scaled[12..16], &src);
    }

    #[test]
    fn swap_chain_desc1_uses_windowed_bgra_target() {
        let desc = swap_chain_desc1(640, 480);
        assert_eq!(desc.Width, 640);
        assert_eq!(desc.Height, 480);
        assert_eq!(desc.Format, DXGI_FORMAT_B8G8R8A8_UNORM);
        assert_eq!(desc.BufferCount, 2);
        assert_eq!(desc.SampleDesc.Count, 1);
        assert_eq!(desc.SampleDesc.Quality, 0);
        assert_eq!(desc.Scaling.0, 0);
        assert_eq!(desc.AlphaMode.0, 0);
    }

    #[test]
    fn hwnd_swap_chain_omits_fullscreen_desc() {
        assert!(fullscreen_desc().is_none());
    }
}
