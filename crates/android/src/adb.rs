#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdbCommand {
    serial: Option<String>,
    args: Vec<String>,
}

impl AdbCommand {
    pub fn new(
        serial: Option<impl Into<String>>,
        args: impl IntoIterator<Item = impl Into<String>>,
    ) -> Result<Self, &'static str> {
        let serial = match serial {
            Some(value) => {
                let value = value.into();
                if value.trim().is_empty() {
                    return Err("adb serial must not be empty");
                }
                Some(value)
            }
            None => None,
        };

        let args = args
            .into_iter()
            .map(Into::into)
            .collect::<Vec<_>>();
        if args.is_empty() {
            return Err("adb command requires at least one argument");
        }
        if args.iter().any(|arg| arg.trim().is_empty()) {
            return Err("adb arguments must not be empty");
        }

        Ok(Self { serial, args })
    }

    pub fn argv(&self) -> Vec<String> {
        let mut argv = Vec::with_capacity(self.args.len() + 2);
        argv.push("adb".to_string());
        if let Some(serial) = &self.serial {
            argv.push("-s".to_string());
            argv.push(serial.clone());
        }
        argv.extend(self.args.iter().cloned());
        argv
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_device_scoped_arguments() {
        let command = AdbCommand::new(Some("device-1"), ["shell", "echo", "ok"])
            .expect("valid command");
        assert_eq!(
            command.argv(),
            vec!["adb", "-s", "device-1", "shell", "echo", "ok"]
        );
    }

    #[test]
    fn rejects_empty_arguments() {
        assert!(AdbCommand::new(None::<String>, Vec::<String>::new()).is_err());
        assert!(AdbCommand::new(None::<String>, [""]).is_err());
    }

    #[test]
    fn rejects_empty_serial() {
        assert!(AdbCommand::new(Some(" "), ["devices"]).is_err());
    }
}
