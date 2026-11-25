//! Pure contain/letterbox coordinate mapping from CSS viewport space to encoded
//! video pixels. Migrated from the offline Node contract
//! `experiments/windows-media/src/input/viewport.mjs`.
//!
//! No device/dependency injection: callers pass the current encoded video
//! dimensions and a layout generation. A stale generation is rejected so a
//! click computed against an old layout can never be applied after resize.

use crate::error::ConsoleError;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ViewportRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VideoSize {
    pub width: u32,
    pub height: u32,
}

/// Map a point in CSS pixel space into encoded-video pixel coordinates.
///
/// - Returns `None` for points in letterbox bars or outside the viewport.
/// - Returns `Err(STALE_VIEWPORT_GENERATION)` if `generation != expected`.
/// - Returns `Err(INVALID_VIEWPORT_INPUT)` for non-finite/invalid inputs.
pub fn map_viewport_point(
    point: Point,
    viewport: ViewportRect,
    video: VideoSize,
    generation: u64,
    expected_generation: u64,
) -> Result<Option<(u32, u32)>, ConsoleError> {
    if generation != expected_generation {
        return Err(ConsoleError::InvalidInput("STALE_VIEWPORT_GENERATION"));
    }
    let values = [
        point.x,
        point.y,
        viewport.x,
        viewport.y,
        viewport.width,
        viewport.height,
    ];
    if values.iter().any(|v| !v.is_finite())
        || viewport.width <= 0.0
        || viewport.height <= 0.0
        || video.width == 0
        || video.height == 0
    {
        return Err(ConsoleError::InvalidInput("INVALID_VIEWPORT_INPUT"));
    }
    let vw = video.width as f64;
    let vh = video.height as f64;
    let width_scale = viewport.width / vw;
    let height_scale = viewport.height / vh;
    let scale = width_scale.min(height_scale);
    let width = if width_scale <= height_scale {
        viewport.width
    } else {
        viewport.height * (vw / vh)
    };
    let height = if height_scale <= width_scale {
        viewport.height
    } else {
        viewport.width * (vh / vw)
    };
    if !scale.is_finite() || scale <= 0.0 || width <= 0.0 || height <= 0.0 {
        return Err(ConsoleError::InvalidInput("INVALID_VIEWPORT_INPUT"));
    }
    let left = viewport.x + (viewport.width - width) / 2.0;
    let top = viewport.y + (viewport.height - height) / 2.0;
    let outside = point.x < viewport.x
        || point.x > viewport.x + viewport.width
        || point.y < viewport.y
        || point.y > viewport.y + viewport.height
        || point.x < left
        || point.x > left + width
        || point.y < top
        || point.y > top + height;
    if outside {
        return Ok(None);
    }
    let x = ((point.x - left) * vw / width).floor().max(0.0).min(vw - 1.0) as u32;
    let y = ((point.y - top) * vh / height).floor().max(0.0).min(vh - 1.0) as u32;
    Ok(Some((x, y)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_center_point() {
        let result = map_viewport_point(
            Point { x: 100.0, y: 100.0 },
            ViewportRect { x: 0.0, y: 0.0, width: 200.0, height: 200.0 },
            VideoSize { width: 100, height: 100 },
            1,
            1,
        )
        .expect("valid");
        assert_eq!(result, Some((50, 50)));
    }

    #[test]
    fn letterbox_returns_none() {
        // Video 100x100 in a 200x100 viewport: content occupies x=50..150.
        let result = map_viewport_point(
            Point { x: 10.0, y: 50.0 },
            ViewportRect { x: 0.0, y: 0.0, width: 200.0, height: 100.0 },
            VideoSize { width: 100, height: 100 },
            1,
            1,
        )
        .expect("valid");
        assert_eq!(result, None);
    }

    #[test]
    fn stale_generation_is_rejected() {
        let result = map_viewport_point(
            Point { x: 1.0, y: 1.0 },
            ViewportRect { x: 0.0, y: 0.0, width: 10.0, height: 10.0 },
            VideoSize { width: 10, height: 10 },
            2,
            1,
        );
        assert_eq!(result, Err(ConsoleError::InvalidInput("STALE_VIEWPORT_GENERATION")));
    }

    #[test]
    fn invalid_size_is_rejected() {
        let result = map_viewport_point(
            Point { x: 1.0, y: 1.0 },
            ViewportRect { x: 0.0, y: 0.0, width: 0.0, height: 10.0 },
            VideoSize { width: 10, height: 10 },
            1,
            1,
        );
        assert!(result.is_err());
    }
}
