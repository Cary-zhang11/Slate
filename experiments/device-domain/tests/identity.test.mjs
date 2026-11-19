import test from 'node:test';
import assert from 'node:assert/strict';
import {
  createDeviceId,
  createEndpointId,
  createSessionId,
  createTaskId,
  createSnapshotGeneration,
  identityKey,
  assertIdentityKind,
  serializeIdentity,
  parseIdentity,
  serializeSnapshotGeneration,
  parseSnapshotGeneration,
} from '../src/identity.mjs';

test('keeps equal raw identifiers distinct across domain identity kinds', () => {
  const deviceId = createDeviceId('same-value');
  const endpointId = createEndpointId('same-value');
  const sessionId = createSessionId('same-value');
  const taskId = createTaskId('same-value');

  assert.notEqual(identityKey(deviceId), identityKey(endpointId));
  assert.notEqual(identityKey(sessionId), identityKey(taskId));
  assert.deepEqual(
    [deviceId.kind, endpointId.kind, sessionId.kind, taskId.kind],
    ['device', 'endpoint', 'session', 'task'],
  );
});

test('validates nonempty identity values and exposes immutable records', () => {
  for (const create of [
    createDeviceId,
    createEndpointId,
    createSessionId,
    createTaskId,
  ]) {
    assert.throws(() => create(' \t'), { code: 'INVALID_DOMAIN_ID' });
  }

  const sessionId = createSessionId('session-1');
  assert.ok(Object.isFrozen(sessionId));
  assert.throws(() => assertIdentityKind(sessionId, 'task'), {
    code: 'DOMAIN_ID_KIND_MISMATCH',
  });
});

test('accepts only nonnegative safe snapshot generations', () => {
  assert.deepEqual(createSnapshotGeneration(0), {
    kind: 'snapshot-generation',
    value: 0,
  });
  for (const value of [-1, 0.5, Number.MAX_SAFE_INTEGER + 1, NaN]) {
    assert.throws(() => createSnapshotGeneration(value), {
      code: 'INVALID_SNAPSHOT_GENERATION',
    });
  }
});

test('round-trips branded identities through a strict wire representation', () => {
  for (const identity of [
    createDeviceId('device-1'),
    createEndpointId('endpoint-1'),
    createSessionId('session-1'),
    createTaskId('task-1'),
  ]) {
    assert.deepEqual(
      parseIdentity(JSON.parse(JSON.stringify(serializeIdentity(identity))), identity.kind),
      identity,
    );
  }
});

test('rejects wire identities with forged kinds, extra fields, or invalid values', () => {
  assert.throws(() => parseIdentity({ kind: 'session', value: 'device-1' }, 'device'), {
    code: 'INVALID_DOMAIN_ID',
  });
  assert.throws(() => parseIdentity({ kind: 'unknown', value: 'id' }, 'device'), {
    code: 'INVALID_DOMAIN_ID',
  });
  assert.throws(() => parseIdentity({ kind: 'device', value: 'id', host: 'other' }, 'device'), {
    code: 'INVALID_DOMAIN_ID',
  });
  assert.throws(() => parseIdentity({ kind: 'task', value: ' ' }, 'task'), {
    code: 'INVALID_DOMAIN_ID',
  });
  assert.throws(() => parseIdentity({ kind: 'device', value: 'id' }), {
    code: 'INVALID_DOMAIN_ID',
  });
});

test('round-trips snapshot generations and rejects malformed wire values', () => {
  const generation = createSnapshotGeneration(7);
  assert.deepEqual(
    parseSnapshotGeneration(JSON.parse(JSON.stringify(serializeSnapshotGeneration(generation)))),
    generation,
  );
  for (const invalid of [
    { kind: 'snapshot-generation', value: -1 },
    { kind: 'snapshot-generation', value: 1.5 },
    { kind: 'snapshot-generation', value: Number.MAX_SAFE_INTEGER + 1 },
    { kind: 'snapshot-generation', value: 1, extra: true },
  ]) {
    assert.throws(() => parseSnapshotGeneration(invalid), {
      code: 'INVALID_SNAPSHOT_GENERATION',
    });
  }
  assert.throws(() => serializeSnapshotGeneration({
    kind: 'snapshot-generation',
    value: 7,
  }), { code: 'INVALID_SNAPSHOT_GENERATION' });
});

test('wire parsers reject accessor fields without invoking getters', () => {
  let getterCalls = 0;
  const identityWithGetter = {};
  Object.defineProperty(identityWithGetter, 'kind', {
    enumerable: true,
    get() {
      getterCalls += 1;
      return 'device';
    },
  });
  Object.defineProperty(identityWithGetter, 'value', {
    enumerable: true,
    value: 'device-1',
  });
  assert.throws(() => parseIdentity(identityWithGetter, 'device'), {
    code: 'INVALID_DOMAIN_ID',
  });

  const generationWithGetter = {};
  Object.defineProperty(generationWithGetter, 'kind', {
    enumerable: true,
    value: 'snapshot-generation',
  });
  Object.defineProperty(generationWithGetter, 'value', {
    enumerable: true,
    get() {
      getterCalls += 1;
      return 7;
    },
  });
  assert.throws(() => parseSnapshotGeneration(generationWithGetter), {
    code: 'INVALID_SNAPSHOT_GENERATION',
  });
  assert.equal(getterCalls, 0);
});

test('wire parsers reject overridden record prototypes', () => {
  const forgedIdentity = Object.assign(Object.create({
    value: 'device-1',
  }), {
    kind: 'device',
  });
  assert.throws(() => parseIdentity(forgedIdentity, 'device'), {
    code: 'INVALID_DOMAIN_ID',
  });

  const forgedGeneration = Object.assign(Object.create({
    value: 3,
  }), {
    kind: 'snapshot-generation',
  });
  assert.throws(() => parseSnapshotGeneration(forgedGeneration), {
    code: 'INVALID_SNAPSHOT_GENERATION',
  });
});
