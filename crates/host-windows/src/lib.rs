#[cfg(target_os = "windows")]
pub mod d3d11_presenter;
#[cfg(target_os = "windows")]
pub mod h264_decoder;
pub mod readiness;
pub mod scrcpy_control;
pub mod scrcpy_protocol;
pub mod video_surface;
