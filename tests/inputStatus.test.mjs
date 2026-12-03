import assert from 'node:assert/strict';
import test from 'node:test';
import { activeInputSide } from '../src/services/inputStatus.ts';

const standard = (value, equivalentValue = null) => ({ protocol: 'standard', value, equivalentValue });

test('one observation moves the active side from HDMI 2 to DP 1', () => {
  assert.equal(activeInputSide(standard(18, 145), 'standard', 15, 18), 'peer');
  assert.equal(activeInputSide(standard(15, 208), 'standard', 15, 18), 'local');
});

test('standard fallback matches a known alt preset, but not unrelated codes', () => {
  assert.equal(activeInputSide(standard(15, 208), 'input-alt', 208, 145), 'local');
  assert.equal(activeInputSide(standard(15, 208), 'input-alt', 15, 145), null);
  assert.equal(activeInputSide(standard(208), 'input-alt', 208, 145), null);
});

test('a third port, failed read, or ambiguous drafts do not leave a highlighted side', () => {
  assert.equal(activeInputSide(standard(17, 144), 'standard', 15, 18), null);
  assert.equal(activeInputSide(null, 'standard', 15, 18), null);
  assert.equal(activeInputSide(standard(15, 208), 'standard', 15, 15), null);
  assert.equal(activeInputSide(standard(0), 'standard', null, 0), 'peer');
});
