function failure(code, message) {
  return Object.assign(new TypeError(message), { code });
}

const issuedIdentities = new WeakSet();
const issuedGenerations = new WeakSet();

function createIdentity(kind, value) {
  if (typeof value !== 'string' || value.trim() === '') {
    throw failure('INVALID_DOMAIN_ID', `${kind} ID must be a non-empty string`);
  }
  const identity = Object.freeze({ kind, value });
  issuedIdentities.add(identity);
  return identity;
}

export const createDeviceId = value => createIdentity('device', value);
export const createEndpointId = value => createIdentity('endpoint', value);
export const createSessionId = value => createIdentity('session', value);
export const createTaskId = value => createIdentity('task', value);

export function assertIdentityKind(identity, expectedKind) {
  if (!identity || typeof identity !== 'object' || !issuedIdentities.has(identity)
    || identity.kind !== expectedKind) {
    throw failure('DOMAIN_ID_KIND_MISMATCH', `Expected a ${expectedKind} identity`);
  }
  return identity;
}

export function identityKey(identity) {
  if (!identity || typeof identity !== 'object' || !issuedIdentities.has(identity)) {
    throw failure('INVALID_DOMAIN_ID', 'Identity must be created by this module');
  }
  return `${identity.kind}:${identity.value}`;
}

export function createSnapshotGeneration(value) {
  if (!Number.isSafeInteger(value) || value < 0) {
    throw failure(
      'INVALID_SNAPSHOT_GENERATION',
      'Snapshot generation must be a nonnegative safe integer',
    );
  }
  const generation = Object.freeze({ kind: 'snapshot-generation', value });
  issuedGenerations.add(generation);
  return generation;
}

const identityFactories = Object.freeze({
  device: createDeviceId,
  endpoint: createEndpointId,
  session: createSessionId,
  task: createTaskId,
});

function isPlainRecord(value) {
  if (!value || typeof value !== 'object' || Array.isArray(value)) return false;
  const prototype = Object.getPrototypeOf(value);
  return prototype === Object.prototype || prototype === null;
}

function ownDataValue(value, key) {
  const descriptor = Object.getOwnPropertyDescriptor(value, key);
  return descriptor && Object.hasOwn(descriptor, 'value')
    ? { found: true, value: descriptor.value }
    : { found: false, value: undefined };
}

export function serializeIdentity(identity) {
  if (!identity || typeof identity !== 'object' || !issuedIdentities.has(identity)) {
    throw failure('INVALID_DOMAIN_ID', 'Identity must be created by this module');
  }
  return Object.freeze({ kind: identity.kind, value: identity.value });
}

export function parseIdentity(value, expectedKind) {
  if (typeof expectedKind !== 'string' || !Object.hasOwn(identityFactories, expectedKind)) {
    throw failure('INVALID_DOMAIN_ID', 'An expected identity kind is required');
  }
  if (!isPlainRecord(value) || Object.keys(value).length !== 2) {
    throw failure('INVALID_DOMAIN_ID', 'Serialized identity has an invalid shape');
  }
  const kind = ownDataValue(value, 'kind');
  const identityValue = ownDataValue(value, 'value');
  if (!kind.found || !identityValue.found || kind.value !== expectedKind) {
    throw failure('INVALID_DOMAIN_ID', 'Serialized identity has an invalid shape');
  }
  return identityFactories[expectedKind](identityValue.value);
}

export function serializeSnapshotGeneration(generation) {
  if (!generation || typeof generation !== 'object' || !issuedGenerations.has(generation)) {
    throw failure('INVALID_SNAPSHOT_GENERATION', 'Snapshot generation is invalid');
  }
  return Object.freeze({ kind: generation.kind, value: generation.value });
}

export function parseSnapshotGeneration(value) {
  if (!isPlainRecord(value) || Object.keys(value).length !== 2) {
    throw failure('INVALID_SNAPSHOT_GENERATION', 'Serialized snapshot generation is invalid');
  }
  const kind = ownDataValue(value, 'kind');
  const generationValue = ownDataValue(value, 'value');
  if (!kind.found || !generationValue.found || kind.value !== 'snapshot-generation') {
    throw failure('INVALID_SNAPSHOT_GENERATION', 'Serialized snapshot generation is invalid');
  }
  return createSnapshotGeneration(generationValue.value);
}
