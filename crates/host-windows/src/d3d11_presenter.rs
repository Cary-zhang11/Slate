use std::ffi::c_void;

use crate::gpu_video::{GpuNv12Frame, Nv12Blitter};
use crate::presenter::{Nv12Color, Nv12Frame, PresenterKind};

use windows::core::{Interface as _, PCSTR};
use windows::Win32::Foundation::{HMODULE, HWND};
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::{
    D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST, D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_11_0,
    ID3DBlob,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Buffer, ID3D11Device, ID3D11DeviceContext, ID3D11PixelShader,
    ID3D11RenderTargetView, ID3D11SamplerState, ID3D11ShaderResourceView, ID3D11Texture2D,
    ID3D11VertexShader, D3D11_BIND_CONSTANT_BUFFER, D3D11_BIND_SHADER_RESOURCE, D3D11_BUFFER_DESC, D3D11_COMPARISON_NEVER,
    D3D11_CPU_ACCESS_WRITE, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
    D3D11_FILTER_MIN_MAG_LINEAR_MIP_POINT, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_WRITE,
    D3D11_MAP_WRITE_DISCARD, D3D11_SAMPLER_DESC, D3D11_SDK_VERSION, D3D11_SUBRESOURCE_DATA, D3D11_TEXTURE2D_DESC,
    D3D11_TEXTURE_ADDRESS_CLAMP, D3D11_USAGE_DYNAMIC, D3D11_USAGE_IMMUTABLE, D3D11_USAGE_STAGING, D3D11_VIEWPORT,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_IGNORE, DXGI_ALPHA_MODE_UNSPECIFIED, DXGI_FORMAT_B8G8R8A8_UNORM,
    DXGI_FORMAT_R8G8_UNORM, DXGI_FORMAT_R8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory2, IDXGIAdapter, IDXGIFactory2, IDXGIOutput, IDXGISwapChain,
    IDXGISwapChain1, DXGI_CREATE_FACTORY_FLAGS, DXGI_ERROR_WAS_STILL_DRAWING, DXGI_PRESENT,
    DXGI_PRESENT_DO_NOT_WAIT, DXGI_SCALING_STRETCH,
    DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_CHAIN_FLAG, DXGI_SWAP_CHAIN_FULLSCREEN_DESC,
    DXGI_SWAP_EFFECT_FLIP_DISCARD, DXGI_USAGE_RENDER_TARGET_OUTPUT,
};

pub struct D3d11Presenter {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    swap_chain: IDXGISwapChain,
    kind: PresenterKind,
    width: u32,
    height: u32,
    /// 缓存的 staging 纹理：每帧 CreateTexture2D 是原生路径最大的单帧开销，
    /// 只有尺寸变化才重建。
    staging: Option<ID3D11Texture2D>,
    // NV12 着色器路径：Y/UV 双动态纹理 + 全屏三角形，GPU 完成色彩转换，
    // 彻底省掉每帧 ~3MB 的 CPU NV12→BGRA。全部惰性创建，resize 后失效重建。
    vertex_shader: Option<ID3D11VertexShader>,
    pixel_shader: Option<ID3D11PixelShader>,
    color_buffer: Option<(Nv12Color, ID3D11Buffer)>,
    sampler: Option<ID3D11SamplerState>,
    render_target: Option<ID3D11RenderTargetView>,
    y_plane: Option<(ID3D11Texture2D, ID3D11ShaderResourceView)>,
    uv_plane: Option<(ID3D11Texture2D, ID3D11ShaderResourceView)>,
    plane_size: (u32, u32),
    gpu_blitter: Option<Nv12Blitter>,
    /// 合成路径的目标显示矩形（客户区物理像素）。缓冲尺寸 = 视频帧尺寸，
    /// 由 visual 缩放变换映射到这里。
    display_rect: Option<(i32, i32, u32, u32)>,
}

impl D3d11Presenter {
    /// popup 路径：交换链绑定到窗口。
    pub fn new(hwnd: isize, width: u32, height: u32) -> Result<Self, String> {
        check_dimensions(width, height)?;
        let target = HWND(hwnd as *mut c_void);
        if target.0.is_null() {
            return Err("presenter target HWND is null".to_string());
        }
        let (device, context) = create_device()?;
        let desc = swap_chain_desc1(width, height);
        let fullscreen = fullscreen_desc();
        let swap_chain1 = unsafe {
            create_factory()?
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
        Self::from_parts(device, context, swap_chain1, width, height, PresenterKind::Popup)
    }

    /// 合成路径：交换链不绑定窗口，由调用方 `SetContent` 到 DComp visual。
    /// 自带 device 的版本供无合成树的单测使用；真实合成走
    /// [`D3d11Presenter::new_composition_on_device`] 与 DComp 共用 device。
    pub fn new_composition(width: u32, height: u32) -> Result<Self, String> {
        let (device, _) = create_device()?;
        Self::new_composition_on_device(device, width, height)
    }

    /// 用 DComp 树的 D3D11 device 创建交换链：SetContent 不报错但跨 device
    /// 时不保证渲染，共用 device 消除这一不确定性。
    pub fn new_composition_on_device(
        device: ID3D11Device,
        width: u32,
        height: u32,
    ) -> Result<Self, String> {
        check_dimensions(width, height)?;
        let context = unsafe { device.GetImmediateContext() }
            .map_err(|error| format!("D3D11 immediate context failed: {error}"))?;
        let desc = composition_swap_chain_desc1(width, height);
        let swap_chain1 = unsafe {
            create_factory()?
                .CreateSwapChainForComposition(&device, &desc, None::<&IDXGIOutput>)
                .map_err(|error| {
                    format!("CreateSwapChainForComposition failed {width}x{height}: {error}")
                })?
        };
        Self::from_parts(
            device,
            context,
            swap_chain1,
            width,
            height,
            PresenterKind::Composition,
        )
    }

    /// 交换链之外的部分（渲染核心）与创建方式无关，两条路径共用。
    fn from_parts(
        device: ID3D11Device,
        context: ID3D11DeviceContext,
        swap_chain1: IDXGISwapChain1,
        width: u32,
        height: u32,
        kind: PresenterKind,
    ) -> Result<Self, String> {
        let swap_chain = swap_chain1
            .cast::<IDXGISwapChain>()
            .map_err(|error| format!("IDXGISwapChain cast failed: {error}"))?;
        Ok(Self {
            device,
            context,
            swap_chain,
            kind,
            width,
            height,
            staging: None,
            vertex_shader: None,
            pixel_shader: None,
            color_buffer: None,
            sampler: None,
            render_target: None,
            y_plane: None,
            uv_plane: None,
            plane_size: (0, 0),
            gpu_blitter: None,
            display_rect: None,
        })
    }

    /// 合成路径用：调用方 `IDCompositionVisual::SetContent` 需要交换链本体。
    pub fn swap_chain(&self) -> &IDXGISwapChain {
        &self.swap_chain
    }

    pub fn resize(&mut self, width: u32, height: u32) -> Result<(), String> {
        check_dimensions(width, height)?;
        // 合成路径：缓冲固定为视频帧尺寸，显示尺寸由 visual 缩放变换完成。
        // 界面缩放时不 ResizeBuffers——新缓冲在下一帧到达前是空的，画面
        // 静止时（scrcpy 只在变化时发帧）会长时间露白、跟不上边框。
        if self.kind == PresenterKind::Composition {
            return Ok(());
        }
        self.resize_buffers(width, height)
    }

    fn resize_buffers(&mut self, width: u32, height: u32) -> Result<(), String> {
        if width == self.width && height == self.height {
            return Ok(());
        }
        // 先释放对旧后缓冲的全部引用（RTV 内部持有引用）：flip model 交换链
        // 要求 ResizeBuffers 时不得存在遗留的后缓冲引用，否则报 INVALID_CALL。
        self.render_target = None;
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

    /// NV12 直呈：Y/UV 双动态纹理上传，色彩转换交给像素着色器，省掉每帧
    /// ~3MB 的 CPU NV12→BGRA 与 BGRA→staging 两级拷贝。
    pub fn present_nv12(&mut self, frame: Nv12Frame<'_>) -> Result<(), String> {
        let width = frame.width;
        let height = frame.height;
        if width == 0 || height == 0 || width % 2 != 0 || height % 2 != 0 {
            return Err(format!("nv12 frame dimensions invalid: {width}x{height}"));
        }
        self.ensure_pipeline()?;
        if self.kind == PresenterKind::Composition
            && (self.width != width || self.height != height)
        {
            // 合成路径缓冲跟随视频分辨率（旋转等），显示缩放由 visual 完成。
            // 这里在呈递线程，变换改动需立即提交，否则要等下一次界面同步。
            self.resize_buffers(width, height)?;
            self.apply_display_transform()?;
            composition_shared::commit()?;
        }
        self.ensure_render_target()?;
        self.ensure_planes(width, height)?;
        self.ensure_color_buffer(frame.color)?;

        let stride = frame.stride as usize;
        let uv_offset = frame.uv_offset();
        if frame.data.len() < uv_offset + stride * (height as usize / 2) {
            return Err(format!(
                "nv12 buffer too small: {} < uv_offset={uv_offset} + uv rows",
                frame.data.len()
            ));
        }
        let (y_texture, y_srv) = self
            .y_plane
            .clone()
            .ok_or_else(|| "y plane missing".to_string())?;
        let (uv_texture, uv_srv) = self
            .uv_plane
            .clone()
            .ok_or_else(|| "uv plane missing".to_string())?;
        upload_plane(
            &self.context,
            &y_texture,
            &frame.data[..uv_offset],
            stride,
            width as usize,
            height as usize,
        )?;
        upload_plane(
            &self.context,
            &uv_texture,
            &frame.data[uv_offset..],
            stride,
            width as usize,
            height as usize / 2,
        )?;

        let vertex_shader = self
            .vertex_shader
            .clone()
            .ok_or_else(|| "vertex shader missing".to_string())?;
        let pixel_shader = self
            .pixel_shader
            .clone()
            .ok_or_else(|| "pixel shader missing".to_string())?;
        let sampler = self
            .sampler
            .clone()
            .ok_or_else(|| "sampler missing".to_string())?;
        let render_target = self
            .render_target
            .clone()
            .ok_or_else(|| "render target missing".to_string())?;

        unsafe {
            let viewport = D3D11_VIEWPORT {
                TopLeftX: 0.0,
                TopLeftY: 0.0,
                Width: self.width as f32,
                Height: self.height as f32,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            };
            self.context.RSSetViewports(Some(&[viewport]));
            self.context
                .IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            self.context.VSSetShader(&vertex_shader, None);
            self.context.PSSetShader(&pixel_shader, None);
            let color = self.color_buffer.as_ref().map(|(_, buffer)| buffer.clone());
            self.context.PSSetConstantBuffers(0, Some(&[color]));
            self.context.PSSetSamplers(0, Some(&[Some(sampler)]));
            self.context
                .PSSetShaderResources(0, Some(&[Some(y_srv), Some(uv_srv)]));
            self.context
                .OMSetRenderTargets(Some(&[Some(render_target)]), None);
            // 全屏三角形：3 顶点无顶点缓冲，覆盖整个 render target。
            self.context.Draw(3, 0);
            // 解绑 SRV：纹理下一帧还要 Map(WHITE_DISCARD)，挂着绑定运行时
            // 会报"资源同时绑定为输入与输出"一类的管线冲突警告。
            self.context
                .PSSetShaderResources(0, Some(&[None, None]));
            self.swap_chain
                .Present(1, DXGI_PRESENT(0))
                .ok()
                .map_err(|error| format!("Present failed: {error}"))?;
        }
        Ok(())
    }

    fn ensure_color_buffer(&mut self, color: Nv12Color) -> Result<(), String> {
        if self.color_buffer.as_ref().is_some_and(|(configured, _)| *configured == color) {
            return Ok(());
        }
        let constants = color.constants();
        let desc = D3D11_BUFFER_DESC {
            ByteWidth: std::mem::size_of_val(&constants) as u32,
            Usage: D3D11_USAGE_IMMUTABLE,
            BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            ..Default::default()
        };
        let data = D3D11_SUBRESOURCE_DATA {
            pSysMem: constants.as_ptr().cast(),
            ..Default::default()
        };
        let mut buffer = None;
        unsafe { self.device.CreateBuffer(&desc, Some(&data), Some(&mut buffer)) }
            .map_err(|error| format!("create NV12 color constants: {error}"))?;
        self.color_buffer = Some((color, buffer.ok_or("NV12 color buffer missing")?));
        Ok(())
    }

    fn ensure_pipeline(&mut self) -> Result<(), String> {
        if self.vertex_shader.is_some() && self.pixel_shader.is_some() && self.sampler.is_some() {
            return Ok(());
        }
        let vertex_code = compile_shader(SHADER_SOURCE, "vs_main", "vs_4_0")?;
        let pixel_code = compile_shader(SHADER_SOURCE, "ps_main", "ps_4_0")?;
        unsafe {
            let mut vertex_shader = None;
            self.device
                .CreateVertexShader(blob_bytes(&vertex_code), None, Some(&mut vertex_shader))
                .map_err(|error| format!("CreateVertexShader failed: {error}"))?;
            self.vertex_shader = Some(vertex_shader.ok_or("vertex shader missing")?);
            let mut pixel_shader = None;
            self.device
                .CreatePixelShader(blob_bytes(&pixel_code), None, Some(&mut pixel_shader))
                .map_err(|error| format!("CreatePixelShader failed: {error}"))?;
            self.pixel_shader = Some(pixel_shader.ok_or("pixel shader missing")?);
            let sampler_desc = D3D11_SAMPLER_DESC {
                // 纹理只有 1 级 mip，mip 过滤项无实际作用，取 min/mag 线性组合。
                Filter: D3D11_FILTER_MIN_MAG_LINEAR_MIP_POINT,
                AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
                MipLODBias: 0.0,
                MaxAnisotropy: 1,
                ComparisonFunc: D3D11_COMPARISON_NEVER,
                BorderColor: [0.0; 4],
                MinLOD: 0.0,
                MaxLOD: 0.0,
            };
            let mut sampler = None;
            self.device
                .CreateSamplerState(&sampler_desc, Some(&mut sampler))
                .map_err(|error| format!("CreateSamplerState failed: {error}"))?;
            self.sampler = Some(sampler.ok_or("sampler missing")?);
        }
        Ok(())
    }

    fn ensure_render_target(&mut self) -> Result<(), String> {
        if self.render_target.is_some() {
            return Ok(());
        }
        unsafe {
            let back_buffer: ID3D11Texture2D = self
                .swap_chain
                .GetBuffer(0)
                .map_err(|error| format!("GetBuffer failed: {error}"))?;
            let mut render_target = None;
            self.device
                .CreateRenderTargetView(&back_buffer, None, Some(&mut render_target))
                .map_err(|error| format!("CreateRenderTargetView failed: {error}"))?;
            self.render_target = Some(render_target.ok_or("render target view missing")?);
        }
        Ok(())
    }

    fn ensure_planes(&mut self, width: u32, height: u32) -> Result<(), String> {
        if self.plane_size == (width, height) && self.y_plane.is_some() && self.uv_plane.is_some()
        {
            return Ok(());
        }
        self.y_plane = Some(create_plane(
            &self.device,
            width,
            height,
            DXGI_FORMAT_R8_UNORM,
        )?);
        self.uv_plane = Some(create_plane(
            &self.device,
            width / 2,
            height / 2,
            DXGI_FORMAT_R8G8_UNORM,
        )?);
        self.plane_size = (width, height);
        Ok(())
    }
}

impl crate::presenter::VideoPresenter for D3d11Presenter {
    fn kind(&self) -> PresenterKind {
        self.kind
    }

    fn resize(&mut self, width: u32, height: u32) -> Result<(), String> {
        D3d11Presenter::resize(self, width, height)
    }

    fn present_nv12(&mut self, frame: Nv12Frame<'_>) -> Result<(), String> {
        D3d11Presenter::present_nv12(self, frame)
    }

    fn gpu_decode_device(&self) -> Option<ID3D11Device> {
        Some(self.device.clone())
    }

    fn present_gpu_nv12(&mut self, frame: &GpuNv12Frame) -> Result<bool, String> {
        let (width, height) = frame.size();
        if self.kind == PresenterKind::Composition && (self.width, self.height) != (width, height) {
            self.resize_buffers(width, height)?;
            self.apply_display_transform()?;
            composition_shared::commit()?;
        }
        let output = unsafe { self.swap_chain.GetBuffer::<ID3D11Texture2D>(0) }
            .map_err(|error| format!("get GPU swap chain buffer: {error}"))?;
        Nv12Blitter::blit(&mut self.gpu_blitter, &self.device, &self.context, &output, frame)?;
        // Decode and present share an MTA worker. Never wait on DXGI's present
        // queue here: drop only this decoded output, not compressed reference packets.
        let result = unsafe { self.swap_chain.Present(0, DXGI_PRESENT_DO_NOT_WAIT) };
        if result == DXGI_ERROR_WAS_STILL_DRAWING {
            return Ok(false);
        }
        result.ok().map(|()| true).map_err(|error| format!("GPU NV12 Present failed: {error}"))
    }

    fn attach(&mut self) -> Result<(), String> {
        if self.kind != PresenterKind::Composition {
            return Ok(());
        }
        let context = composition_shared::get()
            .ok_or_else(|| "合成树未建立（composition context missing）".to_string())?;
        let visual = context.video_visual();
        unsafe {
            visual
                .SetContent(self.swap_chain())
                .map_err(|error| format!("video visual SetContent failed: {error}"))?;
        }
        Ok(())
    }

    fn detach(&mut self) -> Result<(), String> {
        if self.kind != PresenterKind::Composition {
            return Ok(());
        }
        if let Some(context) = composition_shared::get() {
            unsafe {
                context
                    .video_visual()
                    .SetContent(None::<&windows::core::IUnknown>)
                    .map_err(|error| format!("video visual SetContent(None) failed: {error}"))?;
            }
        }
        Ok(())
    }

    fn set_rect(&mut self, x: i32, y: i32, width: u32, height: u32) -> Result<(), String> {
        if self.kind != PresenterKind::Composition {
            return Ok(());
        }
        self.display_rect = Some((x, y, width, height));
        self.apply_display_transform()
    }
}

impl D3d11Presenter {
    /// 把固定尺寸的视频缓冲映射到目标显示矩形：offset 定位 + 缩放变换 +
    /// 圆角裁剪，全部是合成器属性，界面缩放时立即生效、无需等新帧。
    fn apply_display_transform(&self) -> Result<(), String> {
        let Some((x, y, width, height)) = self.display_rect else {
            return Ok(());
        };
        let context = composition_shared::get()
            .ok_or_else(|| "合成树未建立（composition context missing）".to_string())?;
        let visual = context.video_visual();
        let device = context.dcomp_device();
        let scale_x = width as f32 / self.width.max(1) as f32;
        let scale_y = height as f32 / self.height.max(1) as f32;
        // 实测 DComp 偏移基准与 DOM getBoundingClientRect 一致（客户区原点），
        // 不得再加 window/client 边框差——加了会整体右移约 8px。
        unsafe {
            visual
                .SetOffsetX2(x as f32)
                .map_err(|error| format!("SetOffsetX failed: {error}"))?;
            visual
                .SetOffsetY2(y as f32)
                .map_err(|error| format!("SetOffsetY failed: {error}"))?;
            // 缩放/裁剪对象不是 Send，无法存进 presenter，每次瞬时创建；
            // Set 之后 DComp 自持引用。
            let scale = device
                .CreateScaleTransform()
                .map_err(|error| format!("CreateScaleTransform failed: {error}"))?;
            scale
                .SetScaleX2(scale_x)
                .map_err(|error| format!("scale x: {error}"))?;
            scale
                .SetScaleY2(scale_y)
                .map_err(|error| format!("scale y: {error}"))?;
            visual
                .SetTransform(&scale)
                .map_err(|error| format!("video visual SetTransform failed: {error}"))?;
        }
        // 方案B：直角矩形，视频层不做圆角裁剪（圆角对齐问题随之消除）。
        let clip = unsafe { device.CreateRectangleClip() }
            .map_err(|error| format!("CreateRectangleClip failed: {error}"))?;
        let radius_x = 0.0;
        let radius_y = 0.0;
        unsafe {
            clip.SetLeft2(0.0)
                .map_err(|error| format!("clip left: {error}"))?;
            clip.SetTop2(0.0)
                .map_err(|error| format!("clip top: {error}"))?;
            clip.SetRight2(self.width as f32)
                .map_err(|error| format!("clip right: {error}"))?;
            clip.SetBottom2(self.height as f32)
                .map_err(|error| format!("clip bottom: {error}"))?;
            clip.SetTopLeftRadiusX2(radius_x)
                .map_err(|error| format!("clip top-left radius x: {error}"))?;
            clip.SetTopLeftRadiusY2(radius_y)
                .map_err(|error| format!("clip top-left radius y: {error}"))?;
            clip.SetTopRightRadiusX2(radius_x)
                .map_err(|error| format!("clip top-right radius x: {error}"))?;
            clip.SetTopRightRadiusY2(radius_y)
                .map_err(|error| format!("clip top-right radius y: {error}"))?;
            clip.SetBottomLeftRadiusX2(radius_x)
                .map_err(|error| format!("clip bottom-left radius x: {error}"))?;
            clip.SetBottomLeftRadiusY2(radius_y)
                .map_err(|error| format!("clip bottom-left radius y: {error}"))?;
            clip.SetBottomRightRadiusX2(radius_x)
                .map_err(|error| format!("clip bottom-right radius x: {error}"))?;
            clip.SetBottomRightRadiusY2(radius_y)
                .map_err(|error| format!("clip bottom-right radius y: {error}"))?;
            visual
                .SetClip(&clip)
                .map_err(|error| format!("video visual SetClip failed: {error}"))?;
        }
        Ok(())
    }
}

/// NV12 → RGB. The constant table is shared with DecodedFrame::to_bgra.
const SHADER_SOURCE: &str = r#"
Texture2D<float> texY : register(t0);
Texture2D<float2> texUV : register(t1);
SamplerState samp0 : register(s0);
cbuffer YuvColor : register(b0) {
    float4 range;
    float4 matrixCoefficients;
};
struct VSOut {
    float4 pos : SV_Position;
    float2 uv : TEXCOORD0;
};
VSOut vs_main(uint id : SV_VertexID) {
    VSOut o;
    o.uv = float2((id << 1) & 2, id & 2);
    o.pos = float4(o.uv.x * 2.0 - 1.0, 1.0 - o.uv.y * 2.0, 0.0, 1.0);
    return o;
}
float4 ps_main(VSOut i) : SV_Target {
    float y = (texY.Sample(samp0, i.uv) - range.x) * range.y;
    float2 uv = (texUV.Sample(samp0, i.uv) - range.z) * range.w;
    float r = y + matrixCoefficients.x * uv.y;
    float g = y + matrixCoefficients.y * uv.x + matrixCoefficients.z * uv.y;
    float b = y + matrixCoefficients.w * uv.x;
    return float4(saturate(float3(r, g, b)), 1.0);
}
"#;

fn compile_shader(source: &str, entry: &str, target: &str) -> Result<ID3DBlob, String> {
    let entry_c = std::ffi::CString::new(entry)
        .map_err(|_| format!("invalid shader entry name: {entry}"))?;
    let target_c = std::ffi::CString::new(target)
        .map_err(|_| format!("invalid shader target name: {target}"))?;
    unsafe {
        let mut code: Option<ID3DBlob> = None;
        let mut errors: Option<ID3DBlob> = None;
        let result = D3DCompile(
            source.as_ptr().cast::<c_void>(),
            source.len(),
            PCSTR::null(),
            None,
            None,
            PCSTR::from_raw(entry_c.as_ptr() as *const u8),
            PCSTR::from_raw(target_c.as_ptr() as *const u8),
            0,
            0,
            &mut code,
            Some(&mut errors),
        );
        if let Err(error) = result {
            let detail = errors
                .as_ref()
                .map(|blob| String::from_utf8_lossy(blob_bytes(blob)).to_string())
                .unwrap_or_default();
            return Err(format!("D3DCompile {entry} failed: {error} {detail}"));
        }
        code.ok_or_else(|| format!("D3DCompile {entry} produced no bytecode"))
    }
}

fn blob_bytes(blob: &ID3DBlob) -> &[u8] {
    unsafe {
        std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize())
    }
}

fn create_plane(
    device: &ID3D11Device,
    width: u32,
    height: u32,
    format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT,
) -> Result<(ID3D11Texture2D, ID3D11ShaderResourceView), String> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
        MipLevels: 1,
        ArraySize: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DYNAMIC,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
        MiscFlags: 0,
    };
    unsafe {
        let mut texture = None;
        device
            .CreateTexture2D(&desc, None, Some(&mut texture))
            .map_err(|error| format!("CreateTexture2D plane failed: {error}"))?;
        let texture = texture.ok_or_else(|| "plane texture missing".to_string())?;
        let mut srv = None;
        device
            .CreateShaderResourceView(&texture, None, Some(&mut srv))
            .map_err(|error| format!("CreateShaderResourceView failed: {error}"))?;
        Ok((
            texture,
            srv.ok_or_else(|| "plane shader resource view missing".to_string())?,
        ))
    }
}

/// 行对齐拷贝到 DYNAMIC 纹理（WRITE_DISCARD 整面覆盖，无需保留旧内容）。
fn upload_plane(
    context: &ID3D11DeviceContext,
    texture: &ID3D11Texture2D,
    src: &[u8],
    src_stride: usize,
    row_bytes: usize,
    rows: usize,
) -> Result<(), String> {
    if src_stride < row_bytes {
        return Err(format!("plane stride too small: {src_stride} < {row_bytes}"));
    }
    if src.len() < src_stride * rows {
        return Err(format!(
            "plane buffer too small: {} < {}",
            src.len(),
            src_stride * rows
        ));
    }
    unsafe {
        let mut mapped: D3D11_MAPPED_SUBRESOURCE = std::mem::zeroed();
        context
            .Map(texture, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped))
            .map_err(|error| format!("Map plane failed: {error}"))?;
        let dst_stride = mapped.RowPitch as usize;
        if dst_stride < row_bytes {
            context.Unmap(texture, 0);
            return Err(format!(
                "mapped row pitch too small: {dst_stride} < {row_bytes}"
            ));
        }
        let dst = std::slice::from_raw_parts_mut(mapped.pData.cast::<u8>(), dst_stride * rows);
        for row in 0..rows {
            dst[row * dst_stride..row * dst_stride + row_bytes]
                .copy_from_slice(&src[row * src_stride..row * src_stride + row_bytes]);
        }
        context.Unmap(texture, 0);
    }
    Ok(())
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
        // flip model：DWM 直接拿交换链缓冲合成，省掉 blt model 每帧的整面
        // 拷贝，与 WebView2 的 DirectComposition 共存时桌面合成开销更低。
        SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
        AlphaMode: DXGI_ALPHA_MODE_UNSPECIFIED,
        Flags: 0,
    }
}

fn fullscreen_desc() -> Option<DXGI_SWAP_CHAIN_FULLSCREEN_DESC> {
    None
}

/// 合成交换链：与 popup 相同的 flip model 与格式，但 DComp 要求 alpha 模式
/// 显式指定（UNSPECIFIED 会被拒绝），视频不透明故取 IGNORE。
fn composition_swap_chain_desc1(width: u32, height: u32) -> DXGI_SWAP_CHAIN_DESC1 {
    DXGI_SWAP_CHAIN_DESC1 {
        AlphaMode: DXGI_ALPHA_MODE_IGNORE,
        ..swap_chain_desc1(width, height)
    }
}

fn check_dimensions(width: u32, height: u32) -> Result<(), String> {
    if width == 0 || height == 0 {
        return Err("presenter dimensions must be positive".to_string());
    }
    Ok(())
}

fn create_device() -> Result<(ID3D11Device, ID3D11DeviceContext), String> {
    let feature_levels = [D3D_FEATURE_LEVEL_11_0];
    let mut device: Option<ID3D11Device> = None;
    let mut context: Option<ID3D11DeviceContext> = None;
    unsafe {
        D3D11CreateDevice(
            None::<&IDXGIAdapter>,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            Some(&feature_levels),
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )
        .map_err(|error| format!("D3D11CreateDevice failed: {error}"))?;
    }
    let device = device.ok_or_else(|| "D3D11 device missing".to_string())?;
    let context = context.ok_or_else(|| "D3D11 context missing".to_string())?;
    Ok((device, context))
}

fn create_factory() -> Result<IDXGIFactory2, String> {
    unsafe {
        CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0))
            .map_err(|error| format!("CreateDXGIFactory2 failed: {error}"))
    }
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

    #[test]
    fn d3d11_presenter_reports_popup_kind() {
        // 类型层面验证：D3d11Presenter 可作为 trait 对象使用。
        fn assert_presenter<T: crate::presenter::VideoPresenter>() {}
        assert_presenter::<D3d11Presenter>();
    }

    #[test]
    fn composition_desc_only_changes_alpha_mode() {
        let hwnd_desc = swap_chain_desc1(640, 480);
        let desc = composition_swap_chain_desc1(640, 480);
        assert_eq!(desc.AlphaMode, DXGI_ALPHA_MODE_IGNORE);
        assert_eq!(desc.SwapEffect, hwnd_desc.SwapEffect);
        assert_eq!(desc.Format, hwnd_desc.Format);
        assert_eq!(desc.BufferCount, hwnd_desc.BufferCount);
        assert_eq!((desc.Width, desc.Height), (640, 480));
    }

    #[test]
    fn composition_presenter_rejects_zero_size() {
        assert!(D3d11Presenter::new_composition(0, 480).is_err());
        assert!(D3d11Presenter::new_composition(640, 0).is_err());
    }

    /// 端到端：真实 HWND 建树 + attach/set_rect/present/detach 全流程，
    /// 与 `video_surface.rs::create_composition_surface` 的步骤一一对应。
    #[test]
    fn composition_presenter_attach_present_detach_on_real_hwnd() {
        use crate::presenter::VideoPresenter as _;
        use windows::core::w;
        use windows::Win32::System::LibraryLoader::GetModuleHandleW;
        use windows::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, WINDOW_EX_STYLE, WS_OVERLAPPEDWINDOW,
        };

        let module = unsafe { GetModuleHandleW(None) }.expect("module handle");
        let parent = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("STATIC"),
                w!("host-windows composition e2e"),
                WS_OVERLAPPEDWINDOW,
                0,
                0,
                320,
                240,
                None,
                None,
                Some(module.into()),
                None,
            )
        }
        .expect("parent window creation failed");

        let result = (|| -> Result<(), String> {
            composition_shared::enable();
            // 全局合成树只绑第一个窗口；本测试是进程内唯一建树者。
            let context = composition_shared::get_or_init(parent.0 as isize)?
                .ok_or_else(|| "enable 后未建树".to_string())?;
            let mut presenter = D3d11Presenter::new_composition(64, 64)?;
            presenter.attach()?;
            presenter.set_rect(8, 8, 64, 64)?;
            context.commit()?;
            let data = [0x10u8, 0x10, 0x10, 0x10, 0x80, 0x80];
            presenter.present_nv12(Nv12Frame {
                width: 2,
                height: 2,
                stride: 2,
                plane_height: 2,
                data: &data,
                color: Nv12Color { limited: true, bt709: true },
            })?;
            presenter.resize(32, 32)?;
            presenter.set_rect(4, 4, 32, 32)?;
            context.commit()?;
            presenter.detach()?;
            context.commit()?;
            Ok(())
        })();

        unsafe {
            let _ = DestroyWindow(parent);
        }
        result.expect("composition attach/present/detach should succeed on a real hwnd");
    }

    #[test]
    fn composition_presenter_renders_nv12_frame() {
        use crate::presenter::VideoPresenter as _;
        // 真实 GPU：合成交换链无需窗口即可创建并 Present，
        // 这是 Task 10 Step 3「交换链可来自任意 device」假设的验证点。
        let mut presenter = match D3d11Presenter::new_composition(64, 64) {
            Ok(presenter) => presenter,
            Err(error) => {
                eprintln!("跳过（无 GPU 环境）: {error}");
                return;
            }
        };
        assert_eq!(presenter.kind(), crate::presenter::PresenterKind::Composition);
        // 2x2 NV12：Y 4 字节 + UV 2 字节，颜色不重要，能走完渲染管线即可。
        let data = [0x10u8, 0x10, 0x10, 0x10, 0x80, 0x80];
        let frame = Nv12Frame {
            width: 2,
            height: 2,
            stride: 2,
            plane_height: 2,
            data: &data,
            color: Nv12Color::default(),
        };
        presenter
            .present_nv12(frame)
            .expect("合成交换链 present 失败");
        presenter.resize(32, 32).expect("合成交换链 resize 失败");
        presenter
            .present_nv12(frame)
            .expect("resize 后 present 失败");
    }
}
