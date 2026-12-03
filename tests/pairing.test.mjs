import assert from 'node:assert/strict';
import test from 'node:test';
import { boundToInputMapping, sameInputMapping } from '../src/services/pairing.ts';

const config = { displayId: 'monitor', ddcProtocol: 'auto', ddcAutoProtocol: 'standard', localInput: 15, peerInput: 17 };
const binding = { displayId: 'monitor', peer: { id: 'windows', name: 'Windows' }, ports: { protocol: 'standard', local: 15, peer: 17 } };

test('standalone and unsaved input mappings do not show device state', () => {
  assert.equal(boundToInputMapping(null, config), false);
  assert.equal(boundToInputMapping(binding, config), true);
  assert.equal(boundToInputMapping(binding, { ...config, peerInput: 18 }), false);
  assert.equal(boundToInputMapping(binding, { ...config, displayId: 'other' }), false);
});

test('labels are cosmetic; display, protocol and both ordered ports define a binding', () => {
  assert.equal(sameInputMapping(config, { ...config, localInputLabel: 'Mac', ddcProtocol: 'standard' }), true);
  assert.equal(sameInputMapping(config, { ...config, ddcProtocol: 'input-alt' }), false);
  assert.equal(sameInputMapping(config, { ...config, localInput: 17, peerInput: 15 }), false);
});
