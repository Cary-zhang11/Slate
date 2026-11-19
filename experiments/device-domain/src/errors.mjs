const codeCategories = Object.freeze({
  INVALID_ARGUMENT: 'validation',
  DEVICE_NOT_FOUND: 'connection',
  DEVICE_OFFLINE: 'connection',
  TARGET_REQUIRED: 'validation',
  TARGET_UNAVAILABLE: 'connection',
  INVALID_CONTROL_ACTION: 'validation',
  INVALID_TASK_DATA: 'validation',
  INVALID_TASK_TRANSITION: 'validation',
  TASK_NOT_FOUND: 'validation',
  TASK_ID_COLLISION: 'internal',
  INVALID_DOMAIN_ID: 'validation',
  INVALID_SNAPSHOT_GENERATION: 'validation',
  DEVICE_UNAUTHORIZED: 'permission',
  DOMAIN_ID_KIND_MISMATCH: 'validation',
  PERMISSION_REQUIRED: 'permission',
  INVALID_HOST_CONTEXT: 'validation',
  INVALID_DEVICE_ADAPTER: 'internal',
  INVALID_ADAPTER_RESULT: 'internal',
  ADAPTER_REENTRANT_OPERATION: 'execution',
  REENTRANT_OPERATION: 'execution',
  INPUT_RELEASE_FAILED: 'execution',
  OPERATION_ID_CONFLICT: 'validation',
  OPERATION_CAPACITY_EXCEEDED: 'execution',
  OPERATION_CAPACITY: 'execution',
  INVALID_OPERATION_TIMEOUT: 'validation',
  INPUT_ALREADY_ACTIVE: 'validation',
  INVALID_TASK_REGISTRY: 'internal',
  UNSUPPORTED: 'capability',
  INVALID_DEVICE_SNAPSHOT: 'validation',
  INVALID_VIEWPORT_INPUT: 'validation',
  STALE_VIEWPORT_GENERATION: 'validation',
  INVALID_COMMAND_SERVICE: 'internal',
  OPERATION_CANCELLED: 'cancellation',
  OPERATION_TIMEOUT: 'timeout',
  OPERATION_UNKNOWN_RESULT: 'execution',
  ADAPTER_UNAVAILABLE: 'execution',
  INPUT_LEASE_REQUIRED: 'permission',
  CONTROL_ALREADY_LEASED: 'permission',
  STALE_CONTROL_LEASE: 'permission',
  INTERNAL_ERROR: 'internal',
});

const errorFields = new Set([
  'code',
  'category',
  'message',
  'source',
  'retryable',
  'recovery',
  'cause',
]);

function invalid(message) {
  return Object.assign(new TypeError(message), { code: 'INVALID_OPERATION_ERROR' });
}

function nonemptyString(value, field) {
  if (typeof value !== 'string' || value.trim() === '') {
    throw invalid(`${field} must be a non-empty string`);
  }
  return value.trim();
}

function normalizeError(input) {
  if (!input || typeof input !== 'object' || Array.isArray(input)) {
    throw invalid('error must be an object');
  }
  for (const key of Object.keys(input)) {
    if (!errorFields.has(key)) throw invalid(`unsupported error field: ${key}`);
  }
  if (!Object.hasOwn(input, 'code') || !Object.hasOwn(input, 'retryable')) {
    throw invalid('code and retryable are required');
  }

  const code = nonemptyString(input.code, 'code');
  const category = codeCategories[code];
  if (!category) throw invalid('code is not registered');
  if (input.category !== undefined && input.category !== category) {
    throw invalid('category does not match code');
  }
  if (typeof input.retryable !== 'boolean') throw invalid('retryable must be boolean');

  return Object.freeze({
    code,
    category,
    message: nonemptyString(input.message, 'message'),
    source: nonemptyString(input.source, 'source'),
    retryable: input.retryable,
    recovery: nonemptyString(input.recovery, 'recovery'),
  });
}

export function createOperationError(input) {
  return normalizeError(input);
}

export function presentOperationError(error, surface) {
  const normalized = normalizeError(error);
  if (surface === 'gui') return normalized;
  if (surface === 'mcp') {
    return Object.freeze({
      isError: true,
      structuredContent: normalized,
    });
  }
  throw invalid('surface must be gui or mcp');
}
