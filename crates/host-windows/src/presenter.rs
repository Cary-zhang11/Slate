//! 视频呈现抽象。
//!
//! 业务代码只依赖 [`VideoPresenter`]，不感知画面具体落在 popup 窗口、
//! DirectComposition visual 还是 NSView。本阶段只抽象"渲染 + 尺寸"；
//! 窗口生命周期（attach/detach）待第二个实现出现后再补。

/// 一帧 NV12 的借用视图：单块缓冲，Y 面后紧跟 UV 面。
///
/// 与 `DecodedFrame` 字段一一对应，从它构造不发生拷贝。`plane_height`
/// 可能大于 `height`（解码器对齐编码尺寸），UV 面起点必须按它计算。
#[derive(Clone, Copy)]
pub struct Nv12Frame<'a> {
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub plane_height: u32,
    pub data: &'a [u8],
    pub color: Nv12Color,
}

/// SDR NV12. Missing metadata keeps the existing full-range BT.601 fallback.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Nv12Color {
    pub limited: bool,
    pub bt709: bool,
}

impl Nv12Color {
    pub(crate) fn constants(self) -> [[f32; 4]; 2] {
        let range = if self.limited {
            [16.0 / 255.0, 255.0 / 219.0, 128.0 / 255.0, 255.0 / 224.0]
        } else {
            [0.0, 1.0, 128.0 / 255.0, 1.0]
        };
        let matrix = if self.bt709 {
            [1.5748, -0.187324, -0.468124, 1.8556]
        } else {
            [1.402, -0.344136, -0.714136, 1.772]
        };
        [range, matrix]
    }

    #[cfg(test)]
    pub(crate) fn rgb(self, y: u8, u: u8, v: u8) -> [u8; 3] {
        Self::apply(self.constants(), y, u, v)
    }

    pub(crate) fn apply([range, matrix]: [[f32; 4]; 2], y: u8, u: u8, v: u8) -> [u8; 3] {
        let y = (y as f32 / 255.0 - range[0]) * range[1];
        let u = (u as f32 / 255.0 - range[2]) * range[3];
        let v = (v as f32 / 255.0 - range[2]) * range[3];
        [y + matrix[0] * v, y + matrix[1] * u + matrix[2] * v, y + matrix[3] * u]
            .map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8)
    }
}

impl Nv12Frame<'_> {
    pub fn uv_offset(&self) -> usize {
        self.stride as usize * (self.plane_height.max(self.height) as usize)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PresenterKind {
    Popup,
    Composition,
}

impl PresenterKind {
    /// 写入 `fallback_reason` 与状态栏的稳定标识，不可随意改名。
    pub fn label(self) -> &'static str {
        match self {
            PresenterKind::Popup => "popup",
            PresenterKind::Composition => "composition",
        }
    }
}

pub trait VideoPresenter: Send {
    fn kind(&self) -> PresenterKind;
    fn resize(&mut self, width: u32, height: u32) -> Result<(), String>;
    fn present_nv12(&mut self, frame: Nv12Frame<'_>) -> Result<(), String>;
    #[cfg(target_os = "windows")]
    fn gpu_decode_device(&self) -> Option<windows::Win32::Graphics::Direct3D11::ID3D11Device> {
        None
    }
    #[cfg(target_os = "windows")]
    /// Returns false when the swap chain is busy and this decoded frame was skipped.
    fn present_gpu_nv12(&mut self, _frame: &crate::gpu_video::GpuNv12Frame) -> Result<bool, String> {
        Err("presenter does not accept D3D11 decoder surfaces".into())
    }

    /// 把呈现内容挂到宿主（合成模式：`SetContent` 交换链到视频 visual）。
    /// popup 的绑定在窗口创建时完成，默认空实现。
    fn attach(&mut self) -> Result<(), String> {
        Ok(())
    }

    /// 解除呈现内容挂载（合成模式：`SetContent(None)`，断连后不留残影）。
    fn detach(&mut self) -> Result<(), String> {
        Ok(())
    }

    /// 把画面定位到主窗客户区 (x, y, width, height)。
    ///
    /// 坐标单位沿用前端既有契约：物理像素（前端 `dprScale` 已乘
    /// `devicePixelRatio`）。CSS/DIP 语义切换在 Task 12 统一处理。
    /// popup 由窗口 tracker 跟随，默认空实现；调用方负责随后 `Commit`。
    fn set_rect(&mut self, _x: i32, _y: i32, _width: u32, _height: u32) -> Result<(), String> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_limited_range_maps_gray_endpoints_and_keeps_standards_distinct() {
        let limited_601 = Nv12Color { limited: true, bt709: false };
        let limited_709 = Nv12Color { limited: true, bt709: true };
        for color in [limited_601, limited_709] {
            assert_eq!(color.rgb(16, 128, 128), [0, 0, 0]);
            assert_eq!(color.rgb(235, 128, 128), [255, 255, 255]);
        }
        assert_ne!(limited_601.rgb(100, 106, 156), limited_709.rgb(100, 106, 156));
        assert_eq!(Nv12Color::default().rgb(16, 128, 128), [16, 16, 16]);
        assert_eq!(Nv12Color::default().rgb(235, 128, 128), [235, 235, 235]);
    }

    struct Recorder {
        resized: Vec<(u32, u32)>,
        presented: usize,
    }

    impl VideoPresenter for Recorder {
        fn kind(&self) -> PresenterKind {
            PresenterKind::Popup
        }
        fn resize(&mut self, width: u32, height: u32) -> Result<(), String> {
            self.resized.push((width, height));
            Ok(())
        }
        fn present_nv12(&mut self, _frame: Nv12Frame<'_>) -> Result<(), String> {
            self.presented += 1;
            Ok(())
        }
    }

    #[test]
    fn trait_object_dispatches_resize_and_present() {
        let mut boxed: Box<dyn VideoPresenter> = Box::new(Recorder {
            resized: vec![],
            presented: 0,
        });
        boxed.resize(640, 480).unwrap();
        assert_eq!(boxed.kind(), PresenterKind::Popup);
        // 2x2 NV12：Y 面 2 行 stride 2，UV 面 1 行 stride 2。
        let data = [0u8; 6];
        let frame = Nv12Frame {
            width: 2,
            height: 2,
            stride: 2,
            plane_height: 2,
            data: &data,
            color: Nv12Color::default(),
        };
        boxed.present_nv12(frame).unwrap();
    }

    #[test]
    fn nv12_frame_computes_uv_offset_from_plane_height() {
        // 解码器会把编码尺寸对齐，plane_height 可能大于 height，
        // UV 面起点必须按 plane_height 算，不能按 height。
        let data = [0u8; 24];
        let frame = Nv12Frame {
            width: 4,
            height: 2,
            stride: 4,
            plane_height: 4,
            data: &data,
            color: Nv12Color::default(),
        };
        assert_eq!(frame.uv_offset(), 16);
    }

    #[test]
    fn presenter_kind_has_stable_labels() {
        assert_eq!(PresenterKind::Popup.label(), "popup");
        assert_eq!(PresenterKind::Composition.label(), "composition");
    }

    struct FullRecorder {
        rects: Vec<(i32, i32, u32, u32)>,
        attached: usize,
        detached: usize,
    }

    impl VideoPresenter for FullRecorder {
        fn kind(&self) -> PresenterKind {
            PresenterKind::Composition
        }
        fn resize(&mut self, _width: u32, _height: u32) -> Result<(), String> {
            Ok(())
        }
        fn present_nv12(&mut self, _frame: Nv12Frame<'_>) -> Result<(), String> {
            Ok(())
        }
        fn attach(&mut self) -> Result<(), String> {
            self.attached += 1;
            Ok(())
        }
        fn detach(&mut self) -> Result<(), String> {
            self.detached += 1;
            Ok(())
        }
        fn set_rect(&mut self, x: i32, y: i32, width: u32, height: u32) -> Result<(), String> {
            self.rects.push((x, y, width, height));
            Ok(())
        }
    }

    #[test]
    fn trait_object_dispatches_attach_detach_set_rect() {
        let mut boxed: Box<dyn VideoPresenter> = Box::new(FullRecorder {
            rects: vec![],
            attached: 0,
            detached: 0,
        });
        boxed.attach().unwrap();
        boxed.set_rect(10, 20, 640, 480).unwrap();
        boxed.detach().unwrap();
        assert_eq!(boxed.kind(), PresenterKind::Composition);
    }

    #[test]
    fn default_attach_detach_set_rect_are_noops() {
        // popup 等不覆写这些方法：经 trait 对象调用必须为空操作而非报错。
        let mut boxed: Box<dyn VideoPresenter> = Box::new(Recorder {
            resized: vec![],
            presented: 0,
        });
        boxed.attach().unwrap();
        boxed.set_rect(0, 0, 1, 1).unwrap();
        boxed.detach().unwrap();
    }
}
