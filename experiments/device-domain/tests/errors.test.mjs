import test from 'node:test';
import assert from 'node:assert/strict';
import { createOperationError, presentOperationError } from '../src/errors.mjs';

test('creates stable errors without retaining raw exception messages', () => {
  const error = createOperationError({
    code: 'DEVICE_OFFLINE',
    message: 'The device is offline',
    source: 'android-adapter',
    retryable: true,
    recovery: 'Reconnect the device, then retry',
    cause: new Error('private path D:\\Users\\Alice\\secret.txt'),
  });

  assert.deepEqual(error, {
    code: 'DEVICE_OFFLINE',
    category: 'connection',
    message: 'The device is offline',
    source: 'android-adapter',
    retryable: true,
    recovery: 'Reconnect the device, then retry',
  });
  assert.equal(JSON.stringify(error).includes('secret.txt'), false);
});

test('presents the same machine-readable error to GUI and MCP', () => {
  const error = createOperationError({
    code: 'PERMISSION_REQUIRED',
    message: 'Permission is required',
    source: 'ios-device',
    retryable: false,
    recovery: 'Unlock the device and approve the trust prompt',
  });

  assert.deepEqual(presentOperationError(error, 'gui'), {
    code: 'PERMISSION_REQUIRED',
    category: 'permission',
    message: 'Permission is required',
    source: 'ios-device',
    retryable: false,
    recovery: 'Unlock the device and approve the trust prompt',
  });
  assert.deepEqual(presentOperationError(error, 'mcp'), {
    isError: true,
    structuredContent: {
      code: 'PERMISSION_REQUIRED',
      category: 'permission',
      message: 'Permission is required',
      source: 'ios-device',
      retryable: false,
      recovery: 'Unlock the device and approve the trust prompt',
    },
  });
});

test('rejects unknown codes, missing recovery guidance, and unsafe fields', () => {
  assert.throws(() => createOperationError({
    code: 'SOMETHING_NEW',
    message: 'Failure',
    source: 'host',
    retryable: false,
    recovery: 'Check the connection',
  }), { code: 'INVALID_OPERATION_ERROR' });
  assert.throws(() => createOperationError({
    code: 'DEVICE_OFFLINE',
    message: 'Failure',
    source: 'host',
    retryable: false,
    recovery: '',
  }), { code: 'INVALID_OPERATION_ERROR' });
  assert.throws(() => createOperationError({
    code: 'DEVICE_OFFLINE',
    message: 'Failure',
    source: 'host',
    retryable: false,
    recovery: 'Check the connection',
    serial: 'raw-device-serial',
  }), { code: 'INVALID_OPERATION_ERROR' });
});

test('rejects presentation through an unsupported surface', () => {
  const error = createOperationError({
    code: 'DEVICE_OFFLINE',
    message: 'The device is offline',
    source: 'android-adapter',
    retryable: true,
    recovery: 'Reconnect the device',
  });

  assert.throws(() => presentOperationError(error, 'log'), {
    code: 'INVALID_OPERATION_ERROR',
  });
});

test('registers errors already emitted by the session, snapshot, and viewport contracts', () => {
  const cases = [
    ['STALE_CONTROL_LEASE', 'permission'],
    ['CONTROL_ALREADY_LEASED', 'permission'],
    ['INVALID_DEVICE_SNAPSHOT', 'validation'],
    ['INVALID_VIEWPORT_INPUT', 'validation'],
    ['STALE_VIEWPORT_GENERATION', 'validation'],
    ['OPERATION_CAPACITY', 'execution'],
    ['INPUT_ALREADY_ACTIVE', 'validation'],
    ['INVALID_OPERATION_TIMEOUT', 'validation'],
    ['INVALID_TASK_REGISTRY', 'internal'],
  ];

  for (const [code, category] of cases) {
    assert.equal(createOperationError({
      code,
      message: 'Operation rejected',
      source: 'contract-test',
      retryable: false,
      recovery: 'Refresh state and retry if appropriate',
    }).category, category);
  }
});
