import test from 'node:test';
import assert from 'node:assert/strict';
import { createDeviceSnapshot } from '../src/snapshot.mjs';

function device(overrides = {}) {
  return {
    id: 'device-a',
    platform: 'android',
    kind: 'physical',
    endpoints: [{
      id: 'endpoint-usb',
      transport: 'usb',
      state: 'connected',
    }],
    capabilities: {
      mirror: { status: 'available' },
      install: { status: 'unavailable', reason: 'device is unauthorized' },
    },
    ...overrides,
  };
}

test('keeps device identity separate from multiple connection endpoints', () => {
  const snapshot = createDeviceSnapshot({
    generation: 3,
    devices: [device({
      endpoints: [
        { id: 'endpoint-usb', transport: 'usb', state: 'connected' },
        { id: 'endpoint-wifi', transport: 'wireless', state: 'disconnected' },
      ],
    })],
  });

  assert.equal(snapshot.devices[0].id, 'device-a');
  assert.deepEqual(snapshot.devices[0].endpoints.map(endpoint => endpoint.id),
    ['endpoint-usb', 'endpoint-wifi']);
  assert.notEqual(snapshot.devices[0].id, snapshot.devices[0].endpoints[0].id);
});

test('does not merge devices that share descriptive model data', () => {
  const snapshot = createDeviceSnapshot({
    generation: 1,
    devices: [
      device({ id: 'device-a', model: 'Pixel' }),
      device({
        id: 'device-b',
        model: 'Pixel',
        endpoints: [{ id: 'endpoint-b', transport: 'usb', state: 'connected' }],
      }),
    ],
  });

  assert.deepEqual(snapshot.devices.map(item => item.id), ['device-a', 'device-b']);
});

test('rejects duplicate device identities', () => {
  assert.throws(() => createDeviceSnapshot({
    generation: 1,
    devices: [device(), device()],
  }), { code: 'INVALID_DEVICE_SNAPSHOT', field: 'devices[1].id' });
});

test('rejects duplicate endpoint identities across devices', () => {
  assert.throws(() => createDeviceSnapshot({
    generation: 1,
    devices: [
      device(),
      device({ id: 'device-b' }),
    ],
  }), { code: 'INVALID_DEVICE_SNAPSHOT', field: 'devices[1].endpoints[0].id' });
});

test('rejects required device fields inherited from the prototype', () => {
  const inherited = Object.create(device());

  assert.throws(() => createDeviceSnapshot({
    generation: 1,
    devices: [inherited],
  }), { code: 'INVALID_DEVICE_SNAPSHOT', field: 'devices[0].id' });
});

for (const [field, value] of [
  ['platform', 'windows'],
  ['kind', 'third-party-emulator'],
]) {
  test(`rejects unsupported ${field} values`, () => {
    assert.throws(() => createDeviceSnapshot({
      generation: 1,
      devices: [device({ [field]: value })],
    }), { code: 'INVALID_DEVICE_SNAPSHOT', field: `devices[0].${field}` });
  });
}

test('requires a reason when a capability is unavailable or unsupported', () => {
  for (const status of ['unavailable', 'unsupported']) {
    assert.throws(() => createDeviceSnapshot({
      generation: 1,
      devices: [device({
        capabilities: { mirror: { status } },
      })],
    }), {
      code: 'INVALID_DEVICE_SNAPSHOT',
      field: 'devices[0].capabilities.mirror.reason',
    });
  }
});

test('allows unknown capability state without inventing a reason', () => {
  const snapshot = createDeviceSnapshot({
    generation: 1,
    devices: [device({
      capabilities: { mirror: { status: 'unknown' } },
    })],
  });

  assert.deepEqual(snapshot.devices[0].capabilities.mirror,
    { status: 'unknown', reason: null });
});

test('preserves special capability names as data without changing object prototypes', () => {
  const snapshot = createDeviceSnapshot({
    generation: 1,
    devices: [device({
      capabilities: Object.fromEntries([
        ['__proto__', { status: 'available' }],
        ['constructor', { status: 'unknown' }],
      ]),
    })],
  });

  assert.deepEqual(Object.keys(snapshot.devices[0].capabilities),
    ['__proto__', 'constructor']);
  assert.equal(Object.getPrototypeOf(snapshot.devices[0].capabilities), Object.prototype);
  assert.deepEqual(snapshot.devices[0].capabilities.__proto__,
    { status: 'available', reason: null });
  assert.equal(Object.hasOwn(snapshot.devices[0].capabilities, 'toString'), false);
});

test('returns a detached deeply immutable normalized snapshot', () => {
  const input = {
    generation: 1,
    devices: [device()],
  };
  const snapshot = createDeviceSnapshot(input);

  input.devices[0].endpoints[0].state = 'disconnected';
  assert.equal(snapshot.devices[0].endpoints[0].state, 'connected');
  assert.ok(Object.isFrozen(snapshot));
  assert.ok(Object.isFrozen(snapshot.devices));
  assert.ok(Object.isFrozen(snapshot.devices[0]));
  assert.ok(Object.isFrozen(snapshot.devices[0].endpoints[0]));
  assert.throws(() => snapshot.devices.push(device()), TypeError);
});

test('rejects accessor fields and array overrides without executing them', () => {
  let getterCalls = 0;
  const accessorSnapshot = {};
  Object.defineProperty(accessorSnapshot, 'generation', {
    enumerable: true,
    get() {
      getterCalls += 1;
      return 1;
    },
  });
  Object.defineProperty(accessorSnapshot, 'devices', {
    enumerable: true,
    value: [],
  });

  assert.throws(() => createDeviceSnapshot(accessorSnapshot), {
    code: 'INVALID_DEVICE_SNAPSHOT',
  });
  assert.equal(getterCalls, 0);

  const overriddenDevices = [device()];
  overriddenDevices.map = () => {
    getterCalls += 1;
    return [];
  };
  assert.throws(() => createDeviceSnapshot({
    generation: 1,
    devices: overriddenDevices,
  }), { code: 'INVALID_DEVICE_SNAPSHOT' });
  const overriddenDeviceList = [device()];
  overriddenDeviceList.map = () => {
    getterCalls += 1;
    return [];
  };
  assert.throws(() => createDeviceSnapshot({
    generation: 1,
    devices: overriddenDeviceList,
  }), { code: 'INVALID_DEVICE_SNAPSHOT' });
  assert.equal(getterCalls, 0);
});

test('rejects accessor properties in device and endpoint records without executing them', () => {
  let getterCalls = 0;
  const maliciousDevice = device();
  Object.defineProperty(maliciousDevice, 'id', {
    enumerable: true,
    get() {
      getterCalls += 1;
      return 'device-a';
    },
  });

  assert.throws(() => createDeviceSnapshot({
    generation: 1,
    devices: [maliciousDevice],
  }), { code: 'INVALID_DEVICE_SNAPSHOT' });
  assert.equal(getterCalls, 0);

  const maliciousEndpoint = {
    transport: 'usb',
    state: 'connected',
  };
  Object.defineProperty(maliciousEndpoint, 'id', {
    enumerable: true,
    get() {
      getterCalls += 1;
      return 'endpoint-usb';
    },
  });
  assert.throws(() => createDeviceSnapshot({
    generation: 1,
    devices: [device({ endpoints: [maliciousEndpoint] })],
  }), { code: 'INVALID_DEVICE_SNAPSHOT' });
  assert.equal(getterCalls, 0);
});

test('rejects accessor capability values and reasons without executing them', () => {
  let getterCalls = 0;
  const capabilities = {};
  Object.defineProperty(capabilities, 'mirror', {
    enumerable: true,
    get() {
      getterCalls += 1;
      return { status: 'available' };
    },
  });
  assert.throws(() => createDeviceSnapshot({
    generation: 1,
    devices: [device({ capabilities })],
  }), { code: 'INVALID_DEVICE_SNAPSHOT' });

  const capability = { status: 'unavailable' };
  Object.defineProperty(capability, 'reason', {
    enumerable: true,
    get() {
      getterCalls += 1;
      return 'private detail';
    },
  });
  assert.throws(() => createDeviceSnapshot({
    generation: 1,
    devices: [device({ capabilities: { mirror: capability } })],
  }), { code: 'INVALID_DEVICE_SNAPSHOT' });
  assert.equal(getterCalls, 0);
});

test('rejects invalid snapshot generations', () => {
  for (const generation of [-1, 1.5, Number.MAX_SAFE_INTEGER + 1]) {
    assert.throws(() => createDeviceSnapshot({
      generation,
      devices: [],
    }), { code: 'INVALID_DEVICE_SNAPSHOT', field: 'generation' });
  }
});
