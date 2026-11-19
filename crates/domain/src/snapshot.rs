use crate::capability::CapabilityState;
use crate::identity::{DeviceId, EndpointId, SnapshotGeneration};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceSnapshot {
    device_id: DeviceId,
    endpoint_id: EndpointId,
    generation: SnapshotGeneration,
    width: u32,
    height: u32,
    rotation: u16,
    mirror: CapabilityState,
    input: CapabilityState,
    build_run: CapabilityState,
}

impl DeviceSnapshot {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        device_id: DeviceId,
        endpoint_id: EndpointId,
        generation: SnapshotGeneration,
        width: u32,
        height: u32,
        rotation: u16,
        mirror: CapabilityState,
        input: CapabilityState,
        build_run: CapabilityState,
    ) -> Result<Self, &'static str> {
        if width == 0 || height == 0 {
            return Err("snapshot dimensions must be positive");
        }
        if !matches!(rotation, 0 | 90 | 180 | 270) {
            return Err("snapshot rotation must be a quarter turn");
        }
        Ok(Self {
            device_id,
            endpoint_id,
            generation,
            width,
            height,
            rotation,
            mirror,
            input,
            build_run,
        })
    }

    pub fn device_id(&self) -> &DeviceId {
        &self.device_id
    }

    pub fn generation(&self) -> SnapshotGeneration {
        self.generation
    }

    pub fn dimensions(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    pub fn rotation(&self) -> u16 {
        self.rotation
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot(rotation: u16, width: u32, height: u32) -> Result<DeviceSnapshot, &'static str> {
        DeviceSnapshot::new(
            DeviceId::new("device-1").expect("valid id"),
            EndpointId::new("endpoint-1").expect("valid id"),
            SnapshotGeneration::new(1).expect("valid generation"),
            width,
            height,
            rotation,
            CapabilityState::Supported,
            CapabilityState::Supported,
            CapabilityState::Unsupported {
                reason: "not configured".to_string(),
            },
        )
    }

    #[test]
    fn rejects_invalid_dimensions() {
        assert!(snapshot(0, 0, 2400).is_err());
        assert!(snapshot(0, 1080, 0).is_err());
    }

    #[test]
    fn rejects_invalid_rotation() {
        assert!(snapshot(45, 1080, 2400).is_err());
    }

    #[test]
    fn stores_dimensions_and_generation() {
        let value = snapshot(90, 1080, 2400).expect("valid snapshot");
        assert_eq!(value.dimensions(), (1080, 2400));
        assert_eq!(value.rotation(), 90);
        assert_eq!(value.generation().get(), 1);
    }
}
