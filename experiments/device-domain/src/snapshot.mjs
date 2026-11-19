const platforms = new Set(['android', 'ios']);
const kinds = new Set(['physical', 'virtual']);
const transports = new Set(['usb', 'wireless', 'local']);
const endpointStates = new Set([
  'connected',
  'disconnected',
  'unauthorized',
  'offline',
  'unknown',
]);
const capabilityStatuses = new Set([
  'available',
  'unavailable',
  'unsupported',
  'permission-required',
  'unknown',
]);

function invalid(field, message) {
  return Object.assign(new TypeError(`${field}: ${message}`), {
    code: 'INVALID_DEVICE_SNAPSHOT',
    field,
  });
}

function object(value, field) {
  if (value === null || typeof value !== 'object' || Array.isArray(value)) {
    throw invalid(field, 'must be an object');
  }
}

function own(value, key, field) {
  const descriptor = Object.getOwnPropertyDescriptor(value, key);
  if (!descriptor || !Object.hasOwn(descriptor, 'value')) {
    throw invalid(field, 'must be an own data property');
  }
  return descriptor.value;
}

function array(value, field) {
  if (!Array.isArray(value) || Object.getPrototypeOf(value) !== Array.prototype) {
    throw invalid(field, 'must be a plain array');
  }
  const keys = Object.keys(value);
  if (keys.length !== value.length
    || keys.some((key, index) => key !== String(index))) {
    throw invalid(field, 'must be dense and contain no extra properties');
  }
}

function id(value, field) {
  if (typeof value !== 'string' || value.trim() === '') {
    throw invalid(field, 'must be a non-empty string');
  }
  return value;
}

function enumValue(value, choices, field) {
  if (!choices.has(value)) throw invalid(field, 'has an unsupported value');
  return value;
}

function freezeTree(value) {
  if (value && typeof value === 'object' && !Object.isFrozen(value)) {
    Object.freeze(value);
    for (const child of Object.values(value)) freezeTree(child);
  }
  return value;
}

/**
 * Validate and detach a platform-neutral snapshot.
 * Descriptive model identity is intentionally not used to merge devices.
 */
export function createDeviceSnapshot(input) {
  object(input, 'snapshot');
  const generation = own(input, 'generation', 'generation');
  const devices = own(input, 'devices', 'devices');
  if (!Number.isSafeInteger(generation) || generation < 0) {
    throw invalid('generation', 'must be a nonnegative safe integer');
  }
  array(devices, 'devices');

  const deviceIds = new Set();
  const endpointIds = new Set();
  const normalizedDevices = [];
  for (let deviceIndex = 0; deviceIndex < devices.length; deviceIndex += 1) {
    const device = own(devices, String(deviceIndex), `devices[${deviceIndex}]`);
    const prefix = `devices[${deviceIndex}]`;
    object(device, prefix);

    const deviceId = id(own(device, 'id', `${prefix}.id`), `${prefix}.id`);
    if (deviceIds.has(deviceId)) throw invalid(`${prefix}.id`, 'must be unique');
    deviceIds.add(deviceId);

    const platform = enumValue(
      own(device, 'platform', `${prefix}.platform`),
      platforms,
      `${prefix}.platform`,
    );
    const kind = enumValue(own(device, 'kind', `${prefix}.kind`), kinds, `${prefix}.kind`);
    const sourceEndpoints = own(device, 'endpoints', `${prefix}.endpoints`);
    array(sourceEndpoints, `${prefix}.endpoints`);
    if (sourceEndpoints.length === 0) {
      throw invalid(`${prefix}.endpoints`, 'must contain at least one endpoint');
    }

    const endpoints = [];
    for (let endpointIndex = 0; endpointIndex < sourceEndpoints.length; endpointIndex += 1) {
      const endpoint = own(
        sourceEndpoints,
        String(endpointIndex),
        `${prefix}.endpoints[${endpointIndex}]`,
      );
      const endpointPrefix = `${prefix}.endpoints[${endpointIndex}]`;
      object(endpoint, endpointPrefix);
      const endpointId = id(
        own(endpoint, 'id', `${endpointPrefix}.id`),
        `${endpointPrefix}.id`,
      );
      if (endpointIds.has(endpointId)) {
        throw invalid(`${endpointPrefix}.id`, 'must be unique');
      }
      endpointIds.add(endpointId);
      endpoints.push({
        id: endpointId,
        transport: enumValue(
          own(endpoint, 'transport', `${endpointPrefix}.transport`),
          transports,
          `${endpointPrefix}.transport`,
        ),
        state: enumValue(
          own(endpoint, 'state', `${endpointPrefix}.state`),
          endpointStates,
          `${endpointPrefix}.state`,
        ),
      });
    }

    const sourceCapabilities = own(device, 'capabilities', `${prefix}.capabilities`);
    object(sourceCapabilities, `${prefix}.capabilities`);
    const capabilities = {};
    for (const name of Object.keys(sourceCapabilities)) {
      if (name.trim() === '') throw invalid(`${prefix}.capabilities`, 'names must not be empty');
      const capabilityPrefix = `${prefix}.capabilities.${name}`;
      const capability = own(sourceCapabilities, name, capabilityPrefix);
      object(capability, capabilityPrefix);
      const status = enumValue(
        own(capability, 'status', `${capabilityPrefix}.status`),
        capabilityStatuses,
        `${capabilityPrefix}.status`,
      );
      const reasonValue = Object.hasOwn(capability, 'reason')
        ? own(capability, 'reason', `${capabilityPrefix}.reason`)
        : null;
      const reason = reasonValue ?? null;
      if (status !== 'available' && status !== 'unknown'
        && (typeof reason !== 'string' || reason.trim() === '')) {
        throw invalid(`${capabilityPrefix}.reason`, 'is required for this status');
      }
      if (reason !== null && typeof reason !== 'string') {
        throw invalid(`${capabilityPrefix}.reason`, 'must be a string or null');
      }
      Object.defineProperty(capabilities, name, {
        value: { status, reason },
        enumerable: true,
        configurable: true,
        writable: true,
      });
    }

    normalizedDevices.push({ id: deviceId, platform, kind, endpoints, capabilities });
  }

  return freezeTree({ generation, devices: normalizedDevices });
}
