import test from 'node:test';
import assert from 'node:assert/strict';
import { mapViewportPoint } from '../src/input/viewport.mjs';

test('maps a portrait viewport center to encoded video pixels', async () => {
  let viewportModule;
  await assert.doesNotReject(async () => {
    viewportModule = await import('../src/input/viewport.mjs');
  }, 'the offline coordinate contract module must exist');

  assert.deepEqual(viewportModule.mapViewportPoint({
    point: { x: 150, y: 300 },
    viewport: { x: 0, y: 0, width: 300, height: 600 },
    video: { width: 1080, height: 2160 },
    generation: 1,
    expectedGeneration: 1,
  }), { x: 540, y: 1080 });
});

function input(overrides = {}) {
  return {
    point: { x: 150, y: 150 },
    viewport: { x: 0, y: 0, width: 300, height: 300 },
    video: { width: 100, height: 200 },
    generation: 7,
    expectedGeneration: 7,
    ...overrides,
  };
}

test('uses the new encoded orientation after portrait changes to landscape', () => {
  assert.deepEqual(mapViewportPoint(input({
    point: { x: 90, y: 120 },
  })), { x: 10, y: 80 });
  // The supplied dimensions already describe the current encoded orientation.
  // Applying an additional inverse rotation would produce the wrong position.
  assert.deepEqual(mapViewportPoint(input({
    point: { x: 90, y: 120 },
    video: { width: 200, height: 100 },
    generation: 8,
    expectedGeneration: 8,
  })), { x: 60, y: 30 });
});

test('handles viewport offsets including negative CSS positions', () => {
  assert.deepEqual(mapViewportPoint(input({
    point: { x: -10, y: 320 },
    viewport: { x: -100, y: 200, width: 300, height: 300 },
  })), { x: 10, y: 80 });
});

test('preserves mapping when viewport and point scale together in CSS space', () => {
  // These are CSS-space layout changes, not native DPI hardware measurements.
  for (const factor of [0.5, 1, 1.25, 1.5, 2, 3]) {
    assert.deepEqual(mapViewportPoint(input({
      point: { x: 110 * factor, y: 150 * factor },
      viewport: { x: 20 * factor, y: 30 * factor,
        width: 300 * factor, height: 300 * factor },
    })), { x: 10, y: 80 }, `CSS scale ${factor}`);
  }
});

test('maps fractional CSS coordinates using floor', () => {
  assert.deepEqual(mapViewportPoint(input({
    point: { x: 16.5, y: 22.5 },
    viewport: { x: 10.25, y: 20.25, width: 12, height: 8 },
    video: { width: 3, height: 2 },
  })), { x: 1, y: 0 });
});

test('clamps a near-edge rounded quotient to the last encoded pixel', () => {
  assert.deepEqual(mapViewportPoint(input({
    point: { x: 0.3, y: 0.3 },
    viewport: { x: 0, y: 0, width: 0.3, height: 0.3 },
    video: { width: 3, height: 3 },
  })), { x: 2, y: 2 });
});

for (const [name, point, expected] of [
  ['left edge', { x: 75, y: 150 }, { x: 0, y: 100 }],
  ['right edge', { x: 225, y: 150 }, { x: 99, y: 100 }],
  ['top edge', { x: 150, y: 0 }, { x: 50, y: 0 }],
  ['bottom edge', { x: 150, y: 300 }, { x: 50, y: 199 }],
  ['top left corner', { x: 75, y: 0 }, { x: 0, y: 0 }],
  ['top right corner', { x: 225, y: 0 }, { x: 99, y: 0 }],
  ['bottom left corner', { x: 75, y: 300 }, { x: 0, y: 199 }],
  ['bottom right corner', { x: 225, y: 300 }, { x: 99, y: 199 }],
  ['fractional interior', { x: 76.49, y: 2.99 }, { x: 0, y: 1 }],
  ['just inside right edge', { x: 224.999, y: 150 }, { x: 99, y: 100 }],
]) {
  test(`maps ${name} within the contained video`, () => {
    assert.deepEqual(mapViewportPoint(input({ point })), expected);
  });
}

for (const [name, point] of [
  ['left black bar', { x: 74.999, y: 150 }],
  ['right black bar', { x: 225.001, y: 150 }],
  ['outside viewport left', { x: -0.001, y: 150 }],
  ['outside viewport right', { x: 300.001, y: 150 }],
  ['outside viewport top', { x: 150, y: -0.001 }],
  ['outside viewport bottom', { x: 150, y: 300.001 }],
]) {
  test(`rejects ${name} with null`, () => {
    assert.equal(mapViewportPoint(input({ point })), null);
  });
}

for (const [name, y, expected] of [
  ['top black bar', 74.999, null],
  ['bottom black bar', 225.001, null],
  ['top content edge', 75, { x: 100, y: 0 }],
  ['bottom content edge', 225, { x: 100, y: 99 }],
]) {
  test(`handles landscape ${name}`, () => {
    assert.deepEqual(mapViewportPoint(input({
      point: { x: 150, y },
      video: { width: 200, height: 100 },
    })), expected);
  });
}

test('rejects stale layouts with a structured generation error', () => {
  assert.throws(() => mapViewportPoint(input({ expectedGeneration: 6 })), {
    code: 'STALE_VIEWPORT_GENERATION',
    details: { generation: 7, expectedGeneration: 6 },
  });
});

test('checks stale generation even for a point in a black bar', () => {
  assert.throws(() => mapViewportPoint(input({
    point: { x: 0, y: 0 },
    expectedGeneration: 8,
  })), { code: 'STALE_VIEWPORT_GENERATION' });
});

for (const field of [
  'point.x', 'point.y', 'viewport.x', 'viewport.y',
  'viewport.width', 'viewport.height', 'video.width', 'video.height',
  'generation', 'expectedGeneration',
]) {
  for (const value of [NaN, Infinity, -Infinity, '1', null, undefined]) {
    test(`rejects invalid ${field} = ${String(value)}`, () => {
      const args = input();
      const [parent, child] = field.split('.');
      if (child) args[parent][child] = value;
      else args[parent] = value;
      assert.throws(() => mapViewportPoint(args), {
        name: 'TypeError', code: 'INVALID_VIEWPORT_INPUT', field,
      });
    });
  }
}

for (const field of ['viewport.width', 'viewport.height', 'video.width', 'video.height']) {
  for (const value of [0, -1]) {
    test(`rejects nonpositive ${field} = ${value}`, () => {
      const args = input();
      const [parent, child] = field.split('.');
      args[parent][child] = value;
      assert.throws(() => mapViewportPoint(args), {
        code: 'INVALID_VIEWPORT_INPUT', field,
      });
    });
  }
}

for (const field of ['video.width', 'video.height', 'generation', 'expectedGeneration']) {
  for (const value of [0.5, Number.MAX_SAFE_INTEGER + 1]) {
    test(`rejects noninteger or unsafe ${field} = ${value}`, () => {
      const args = input();
      const [parent, child] = field.split('.');
      if (child) args[parent][child] = value;
      else args[parent] = value;
      assert.throws(() => mapViewportPoint(args), {
        code: 'INVALID_VIEWPORT_INPUT', field,
      });
    });
  }
}

for (const field of ['generation', 'expectedGeneration']) {
  test(`rejects negative ${field}`, () => {
    assert.throws(() => mapViewportPoint(input({ [field]: -1 })), {
      code: 'INVALID_VIEWPORT_INPUT', field,
    });
  });
}

for (const [name, args, field] of [
  ['missing argument', undefined, 'input'],
  ['null argument', null, 'input'],
  ['array argument', [], 'input'],
  ['missing point', input({ point: undefined }), 'point'],
  ['null viewport', input({ viewport: null }), 'viewport'],
  ['array video', input({ video: [] }), 'video'],
  ['missing point field', input({ point: { x: 1 } }), 'point.y'],
]) {
  test(`rejects ${name} with structured input error`, () => {
    assert.throws(() => mapViewportPoint(args), {
      name: 'TypeError', code: 'INVALID_VIEWPORT_INPUT', field,
    });
  });
}

test('accepts generation zero and leaves frozen inputs unchanged', () => {
  const args = Object.freeze(input({
    point: Object.freeze({ x: 150, y: 150 }),
    viewport: Object.freeze({ x: 0, y: 0, width: 300, height: 300 }),
    video: Object.freeze({ width: 100, height: 200 }),
    generation: 0,
    expectedGeneration: 0,
  }));
  assert.deepEqual(mapViewportPoint(args), { x: 50, y: 100 });
});

test('rejects finite dimensions that underflow the contain scale', () => {
  assert.throws(() => mapViewportPoint(input({
    viewport: { x: 0, y: 0, width: Number.MIN_VALUE, height: Number.MIN_VALUE },
    video: { width: 2, height: 2 },
  })), { code: 'INVALID_VIEWPORT_INPUT', field: 'viewport' });
});

test('rejects overflowing viewport bounds', () => {
  assert.throws(() => mapViewportPoint(input({
    viewport: { x: Number.MAX_VALUE, y: 0, width: Number.MAX_VALUE, height: 300 },
  })), { code: 'INVALID_VIEWPORT_INPUT', field: 'viewport' });
});

// Transpose each regression so encoded portrait and landscape have the same
// edge/floor guarantees, without requiring an orientation transform in the API.
for (const landscape of [false, true]) {
  const orientation = landscape ? 'landscape' : 'portrait';
  function oriented(width, height, point, video = { width: 1080, height: 2160 }) {
    return input({
      viewport: { x: 0, y: 0,
        width: landscape ? height : width, height: landscape ? width : height },
      video: landscape ? { width: video.height, height: video.width } : video,
      point: landscape ? { x: point.y, y: point.x } : point,
    });
  }
  function expectedPoint(x, y) {
    return landscape ? { x: y, y: x } : { x, y };
  }

  for (const [edge, point, expected] of [
    ['left', { x: 0, y: 156 }, expectedPoint(0, 1080)],
    ['right', { x: 156, y: 156 }, expectedPoint(1079, 1080)],
    ['top', { x: 78, y: 0 }, expectedPoint(540, 0)],
    ['bottom', { x: 78, y: 312 }, expectedPoint(540, 2159)],
  ]) {
    test(`${orientation}: no phantom letterbox at the transposed ${edge} edge`, () => {
      assert.deepEqual(mapViewportPoint(oriented(156, 312, point)), expected);
    });
  }

  test(`${orientation}: exact pixel boundary survives fractional contain scale`, () => {
    assert.deepEqual(mapViewportPoint(oriented(165, 330, { x: 33, y: 165 })),
      expectedPoint(216, 1080));
  });

  for (const gap of [1e-10, Number.EPSILON * 33]) {
    test(`${orientation}: floors a point genuinely ${gap} CSS px below a pixel boundary`, () => {
      assert.deepEqual(mapViewportPoint(oriented(165, 330, { x: 33 - gap, y: 165 })),
        expectedPoint(215, 1080));
    });
  }

  for (const [edge, x] of [
    ['left', 75 - Number.EPSILON * 75],
    ['right', 225 + Number.EPSILON * 225],
  ]) {
    test(`${orientation}: rejects a real black bar immediately beyond ${edge} content edge`, () => {
      assert.equal(mapViewportPoint(oriented(300, 300, { x, y: 150 },
        { width: 100, height: 200 })), null);
    });
  }

  test(`${orientation}: rejects a point immediately outside the actual viewport`, () => {
    assert.equal(mapViewportPoint(oriented(156, 312,
      { x: -Number.EPSILON, y: 156 })), null);
  });
}
