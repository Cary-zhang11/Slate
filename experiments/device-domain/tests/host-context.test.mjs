import test from 'node:test';
import assert from 'node:assert/strict';
import { createHostContext } from '../src/host-context.mjs';

function setup() {
  const sessions = new Map([
    ['session-a', { id: 'session-a' }],
    ['session-b', { id: 'session-b' }],
  ]);
  return {
    sessions,
    context: hostId => createHostContext({
      hostId,
      resolveSession: id => sessions.get(id) ?? null,
    }),
  };
}

test('isolates each host default target', () => {
  const { context } = setup();
  const hostA = context('codex');
  const hostB = context('claude');
  hostA.setDefaultTarget('session-a');
  hostB.setDefaultTarget('session-b');

  assert.equal(hostA.resolveTarget().id, 'session-a');
  assert.equal(hostB.resolveTarget().id, 'session-b');
});

test('requires a target instead of borrowing another host default', () => {
  const { context } = setup();
  const hostA = context('codex');
  const hostB = context('claude');
  hostA.setDefaultTarget('session-a');

  assert.throws(() => hostB.resolveTarget(), { code: 'TARGET_REQUIRED' });
});

test('explicit target overrides the host default without changing it', () => {
  const { context } = setup();
  const host = context('codex');
  host.setDefaultTarget('session-a');

  assert.equal(host.resolveTarget('session-b').id, 'session-b');
  assert.equal(host.resolveTarget().id, 'session-a');
});

test('rejects stale explicit targets instead of falling back to the default', () => {
  const { context, sessions } = setup();
  const host = context('codex');
  host.setDefaultTarget('session-a');
  sessions.delete('session-b');

  assert.throws(() => host.resolveTarget('session-b'), { code: 'TARGET_UNAVAILABLE' });
  assert.equal(host.resolveTarget().id, 'session-a');
});

test('clears the selected default without affecting another host', () => {
  const { context } = setup();
  const hostA = context('codex');
  const hostB = context('claude');
  hostA.setDefaultTarget('session-a');
  hostB.setDefaultTarget('session-b');

  hostA.clearDefaultTarget();
  assert.throws(() => hostA.resolveTarget(), { code: 'TARGET_REQUIRED' });
  assert.equal(hostB.resolveTarget().id, 'session-b');
});

test('requires a unique host identity and a resolver', () => {
  assert.throws(() => createHostContext({ hostId: ' ' }), {
    code: 'INVALID_HOST_CONTEXT',
  });
  assert.throws(() => createHostContext({ hostId: 'codex' }), {
    code: 'INVALID_HOST_CONTEXT',
  });
});
