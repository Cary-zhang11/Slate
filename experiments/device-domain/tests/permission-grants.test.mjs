import test from 'node:test';
import assert from 'node:assert/strict';
import { createPermissionGrantStore } from '../src/permission-grants.mjs';

function setup() {
  let now = 1000;
  let id = 0;
  const store = createPermissionGrantStore({
    now: () => now,
    createToken: () => `opaque-${++id}`,
    maxTtlMs: 60_000,
  });
  return { store, advance: ms => { now += ms; } };
}

test('issues immutable grants limited to explicit scopes and sessions', () => {
  const { store } = setup();
  const grant = store.issue({
    ownerId: 'host-1',
    scopes: ['device.read'],
    sessions: ['session-1'],
    ttlMs: 5000,
  });

  assert.deepEqual(grant, {
    token: 'opaque-1',
    ownerId: 'host-1',
    scopes: ['device.read'],
    sessions: ['session-1'],
    issuedAt: 1000,
    expiresAt: 6000,
  });
  assert.ok(Object.isFrozen(grant));
  assert.ok(Object.isFrozen(grant.scopes));
  assert.equal(store.resolve(grant.token), grant);
  assert.equal(store.resolve('fabricated-token'), null);
});

test('revokes a grant immediately and keeps its token unusable', () => {
  const { store } = setup();
  const grant = store.issue({
    ownerId: 'host-1',
    scopes: ['device.input'],
    sessions: ['session-1'],
    ttlMs: 5000,
  });

  assert.equal(store.revoke(grant.token, 'host-1'), true);
  assert.equal(store.resolve(grant.token), null);
  assert.equal(store.revoke(grant.token, 'host-1'), false);
});

test('expires grants at the exact expiry boundary', () => {
  const { store, advance } = setup();
  const grant = store.issue({
    ownerId: 'host-1',
    scopes: ['device.read'],
    sessions: ['session-1'],
    ttlMs: 5000,
  });

  advance(4999);
  assert.equal(store.resolve(grant.token), grant);
  advance(1);
  assert.equal(store.resolve(grant.token), null);
});

test('rejects empty, duplicated, wildcard, and invalid grant dimensions', () => {
  const { store } = setup();
  const invalidGrants = [
    { ownerId: '', scopes: ['device.read'], sessions: ['session-1'], ttlMs: 1000 },
    { ownerId: 'host-1', scopes: [], sessions: ['session-1'], ttlMs: 1000 },
    { ownerId: 'host-1', scopes: ['*'], sessions: ['session-1'], ttlMs: 1000 },
    { ownerId: 'host-1', scopes: ['device.read', 'device.read'], sessions: ['session-1'], ttlMs: 1000 },
    { ownerId: 'host-1', scopes: ['device.read'], sessions: ['session-1', 'session-1'], ttlMs: 1000 },
    { ownerId: 'host-1', scopes: ['device.read'], sessions: [], ttlMs: 1000 },
    { ownerId: 'host-1', scopes: ['device.read'], sessions: ['session-1'], ttlMs: 60_001 },
    { ownerId: 'host-1', scopes: ['device.read'], sessions: ['session-1'], ttlMs: 0 },
  ];

  for (const input of invalidGrants) {
    assert.throws(() => store.issue(input), { code: 'INVALID_PERMISSION_GRANT' });
  }
});

test('rejects accessor and sparse grant lists without executing caller code', () => {
  const { store } = setup();
  let getterCalls = 0;
  const scopesWithGetter = ['device.read'];
  Object.defineProperty(scopesWithGetter, '0', {
    enumerable: true,
    configurable: true,
    get() {
      getterCalls += 1;
      return 'device.read';
    },
  });
  const sparseSessions = [];
  sparseSessions.length = 1;

  assert.throws(() => store.issue({
    ownerId: 'host-1',
    scopes: scopesWithGetter,
    sessions: ['session-1'],
    ttlMs: 1000,
  }), { code: 'INVALID_PERMISSION_GRANT' });
  assert.throws(() => store.issue({
    ownerId: 'host-1',
    scopes: ['device.read'],
    sessions: sparseSessions,
    ttlMs: 1000,
  }), { code: 'INVALID_PERMISSION_GRANT' });
  assert.equal(getterCalls, 0);
});

test('prevents another owner from revoking a grant', () => {
  const { store } = setup();
  const grant = store.issue({
    ownerId: 'host-1',
    scopes: ['device.read'],
    sessions: ['session-1'],
    ttlMs: 5000,
  });

  assert.equal(store.revoke(grant.token, 'host-2'), false);
  assert.equal(store.resolve(grant.token), grant);
});

test('rejects token collisions instead of replacing an active grant', () => {
  const store = createPermissionGrantStore({
    now: () => 1000,
    createToken: () => 'same-token',
  });
  const grant = {
    ownerId: 'host-1',
    scopes: ['device.read'],
    sessions: ['session-1'],
    ttlMs: 5000,
  };
  store.issue(grant);

  assert.throws(() => store.issue(grant), { code: 'PERMISSION_GRANT_COLLISION' });
  assert.equal(store.resolve('same-token').ownerId, 'host-1');
});

