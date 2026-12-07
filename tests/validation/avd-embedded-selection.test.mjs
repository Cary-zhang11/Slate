import assert from "node:assert/strict";
import test from "node:test";
import {
  avdDeviceSerial,
  defaultDeviceSerial,
  observeAvdLaunch
} from "../../apps/desktop/src/hooks/useAvd.ts";

const device = (serial, usable = true) => ({ serial, usable, state: usable ? "device" : "offline" });
const launch = { name: "Pixel", serial: "emulator-5556", launchId: 7, deadline: 90_000 };
const avd = (overrides = {}) => ({
  name: "Pixel", serial: "emulator-5556", launchId: 7, ownedByUs: true, ready: true,
  externalCount: 0, ...overrides
});

test("AVD selection requires its ready serial to exist in current usable device discovery", () => {
  const unrelated = device("emulator-5554");
  const target = device(launch.serial);
  assert.equal(avdDeviceSerial(avd(), [unrelated, target]), target.serial);
  assert.equal(avdDeviceSerial(avd(), [unrelated]), null);
  assert.equal(avdDeviceSerial(avd({ ready: false }), [unrelated, target]), null);
  assert.equal(avdDeviceSerial(avd(), [unrelated, device(target.serial, false)]), null);
  assert.equal(avdDeviceSerial(avd({ serial: null, ownedByUs: false, externalCount: 2 }), [unrelated, target]), null);
});

test("launch watch does not attach to an unrelated, external, or replacement instance", () => {
  const devices = [device("emulator-5554"), device(launch.serial)];
  for (const other of [
    avd({ name: "Tablet" }),
    avd({ serial: "emulator-5554" }),
    avd({ launchId: 8 }),
    avd({ ownedByUs: false, launchId: null, externalCount: 1 }),
  ]) {
    assert.equal(observeAvdLaunch(launch, [other], devices, 10), "exited");
  }
  assert.equal(observeAvdLaunch(launch, [avd({ ready: false })], devices, 10), "waiting");
  assert.equal(observeAvdLaunch(launch, [avd()], [devices[0]], 10), "waiting");
  assert.equal(observeAvdLaunch(launch, [avd()], devices, 10), "ready");
});

test("failed discovery is not an exit and the launch deadline needs no discovery event", () => {
  assert.equal(observeAvdLaunch(launch, null, null, 10), "waiting");
  assert.equal(observeAvdLaunch(launch, null, null, 90_000), "timeout");
  assert.equal(observeAvdLaunch(launch, [], [], 10), "exited");
});

test("a tracked AVD waiting for ADB authorization is not still booting", () => {
  const unauthorized = serial => ({ ...device(serial, false), state: "unauthorized" });
  const pending = [avd({ ready: false })];
  assert.equal(observeAvdLaunch(launch, pending, [unauthorized(launch.serial)], 10), "unauthorized");
  assert.equal(observeAvdLaunch(launch, pending, [unauthorized("emulator-5554")], 10), "waiting");
  assert.equal(observeAvdLaunch(launch, [avd()], [unauthorized(launch.serial)], 10), "unauthorized");
  assert.equal(observeAvdLaunch(launch, [avd()], [device(launch.serial)], 11), "ready");
});

test("generic discovery keeps an existing selection but never defaults to an arbitrary emulator", () => {
  const online = [device("emulator-5554"), device("phone-offline", false), device("phone")];
  assert.equal(defaultDeviceSerial("emulator-5554", online), "emulator-5554");
  assert.equal(defaultDeviceSerial(null, online), "phone");
  assert.equal(defaultDeviceSerial(null, online.slice(0, 2)), null);
});
