macro_rules! string_id {
    ($name:ident, $label:literal) => {
        #[derive(Debug, Clone, PartialEq, Eq, Hash)]
        pub struct $name(String);

        impl $name {
            pub fn new(value: impl Into<String>) -> Result<Self, &'static str> {
                let value = value.into();
                if value.trim().is_empty() {
                    return Err(concat!($label, " must not be empty"));
                }
                Ok(Self(value))
            }

            pub fn as_str(&self) -> &str {
                &self.0
            }
        }
    };
}

string_id!(DeviceId, "device id");
string_id!(EndpointId, "endpoint id");
string_id!(SessionId, "session id");
string_id!(TaskId, "task id");
string_id!(HostId, "host id");

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SnapshotGeneration(u64);

impl SnapshotGeneration {
    pub fn new(value: u64) -> Result<Self, &'static str> {
        Ok(Self(value))
    }

    pub fn get(self) -> u64 {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_empty_identifiers() {
        assert!(DeviceId::new("  ").is_err());
        assert!(EndpointId::new("").is_err());
        assert!(SessionId::new(" ").is_err());
    }

    #[test]
    fn keeps_identifier_text() {
        let id = DeviceId::new("device-1").expect("valid id");
        assert_eq!(id.as_str(), "device-1");
    }

    #[test]
    fn generation_zero_is_valid() {
        let generation = SnapshotGeneration::new(0).expect("valid generation");
        assert_eq!(generation.get(), 0);
    }
}
