use super::*;

#[test]
fn launch_args_are_headless_and_pin_the_console_port() {
    assert_eq!(
        headless_args("Pixel", "5556", false),
        ["-avd", "Pixel", "-no-window", "-port", "5556"]
    );
    assert_eq!(
        headless_args("Pixel", "5556", true),
        ["-avd", "Pixel", "-no-window", "-port", "5556", "-skip-adb-auth"]
    );
    assert_eq!(emulator_serial(5556), "emulator-5556");
}

#[test]
fn a_port_pair_must_be_free_and_not_already_assigned() {
    let occupied = HashSet::from([5554]);
    assert_eq!(
        choose_console_port(&occupied, |port| port != 5557 && port != 5558),
        Some(5560)
    );
    assert_eq!(choose_console_port(&occupied, |_| false), None);
}

#[test]
fn only_numeric_emulator_serials_are_console_targets() {
    assert_eq!(emulator_port("emulator-5556"), Some(5556));
    for invalid in [
        "phone",
        "emulator-foo",
        "emulator-+5556",
        "emulator-05556",
        "emulator-0",
    ] {
        assert_eq!(emulator_port(invalid), None);
    }
}

#[test]
fn emulator_console_names_require_a_complete_success_response() {
    assert_eq!(
        parse_console_avd_name("Pixel_35\r\nOK\r\n"),
        Some("Pixel_35")
    );
    for invalid in [
        "Pixel_35",
        "KO: disconnected\n",
        "Pixel_35\nKO\n",
        "bad name\nOK\n",
    ] {
        assert_eq!(parse_console_avd_name(invalid), None);
    }
}

#[test]
fn owned_readiness_cannot_come_from_another_port_or_avd() {
    let observed = [
        observed_avd("Pixel", 5554, true),
        observed_avd("Tablet", 5556, true),
        observed_avd("Pixel", 5558, false),
    ];
    assert!(!owned_ready("Pixel", 5556, &observed));
    assert!(!owned_ready("Pixel", 5558, &observed));
    assert!(owned_ready("Pixel", 5554, &observed));
}

#[test]
fn external_instances_are_not_owned_and_ambiguous_names_have_no_target() {
    let one = [observed_avd("Pixel", 5554, true)];
    let row = avd_info("Pixel".into(), None, &one);
    assert!(!row.owned_by_us);
    assert_eq!(row.launch_id, None);
    assert_eq!(row.serial.as_deref(), Some("emulator-5554"));
    assert!(row.ready);
    let two = [
        observed_avd("Pixel", 5554, true),
        observed_avd("Pixel", 5556, true),
    ];
    let row = avd_info("Pixel".into(), None, &two);
    assert_eq!(row.external_count, 2);
    assert_eq!(row.serial, None);
    assert!(!row.ready);
}

fn observed_avd(name: &str, port: u16, ready: bool) -> ObservedAvd {
    ObservedAvd {
        name: name.into(),
        port,
        ready,
    }
}
