#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SurfaceState {
    Uninitialized,
    Created,
    Attached,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SurfaceConfig {
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    dpi: u32,
}

impl SurfaceConfig {
    pub fn new(x: i32, y: i32, width: u32, height: u32, dpi: u32) -> Result<Self, &'static str> {
        if width == 0 || height == 0 {
            return Err("surface size must be positive");
        }
        if dpi == 0 {
            return Err("surface dpi must be positive");
        }
        Ok(Self {
            x,
            y,
            width,
            height,
            dpi,
        })
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn dpi(&self) -> u32 {
        self.dpi
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoSurface {
    state: SurfaceState,
    config: SurfaceConfig,
}

impl VideoSurface {
    pub fn create(config: SurfaceConfig) -> Self {
        Self {
            state: SurfaceState::Created,
            config,
        }
    }

    pub fn attach(&mut self) -> Result<(), &'static str> {
        if self.state != SurfaceState::Created {
            return Err("surface is not ready to attach");
        }
        self.state = SurfaceState::Attached;
        Ok(())
    }

    pub fn resize(&mut self, config: SurfaceConfig) -> Result<(), &'static str> {
        if self.state == SurfaceState::Failed {
            return Err("failed surface cannot be resized");
        }
        self.config = config;
        Ok(())
    }

    pub fn fail(&mut self) {
        self.state = SurfaceState::Failed;
    }

    pub fn state(&self) -> SurfaceState {
        self.state
    }

    pub fn config(&self) -> &SurfaceConfig {
        &self.config
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> SurfaceConfig {
        SurfaceConfig::new(10, 20, 480, 800, 96).expect("valid config")
    }

    #[test]
    fn rejects_zero_size_and_dpi() {
        assert!(SurfaceConfig::new(0, 0, 0, 800, 96).is_err());
        assert!(SurfaceConfig::new(0, 0, 480, 800, 0).is_err());
    }

    #[test]
    fn surface_attaches_once() {
        let mut surface = VideoSurface::create(config());
        assert_eq!(surface.state(), SurfaceState::Created);
        assert!(surface.attach().is_ok());
        assert_eq!(surface.state(), SurfaceState::Attached);
        assert!(surface.attach().is_err());
    }

    #[test]
    fn failed_surface_is_terminal() {
        let mut surface = VideoSurface::create(config());
        surface.fail();
        assert_eq!(surface.state(), SurfaceState::Failed);
        assert!(surface.attach().is_err());
        assert!(surface.resize(config()).is_err());
    }

    #[test]
    fn resize_keeps_created_surface_ready() {
        let mut surface = VideoSurface::create(config());
        let next = SurfaceConfig::new(0, 0, 720, 1280, 144).expect("valid config");
        surface.resize(next).expect("resize");
        assert_eq!(surface.config().width(), 720);
        assert_eq!(surface.config().dpi(), 144);
        assert!(surface.attach().is_ok());
    }
}
