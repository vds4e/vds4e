import { describe, expect, it } from 'vitest'

import type { FlowDocument, FlowNodeDocument } from '../../../flows/types/flow'
import { compileScenarioFlow } from './compileScenarioFlow'
import { SCENARIO_NODE_KINDS } from '../types/scenarioFlow'

const data = (kind: string): Record<string, string | number> => ({
  [SCENARIO_NODE_KINDS.resetDevice]: { label: 'Reset', device_id: 'dev' },
  [SCENARIO_NODE_KINDS.sendSpi]: { label: 'SPI', device_id: 'dev', tx_hex: '9f', save_as: 'read_id' },
  [SCENARIO_NODE_KINDS.sendI2c]: { label: 'I2C', device_id: 'dev', messages: 'w d0; R 1', save_as: 'chip_id' },
  [SCENARIO_NODE_KINDS.advanceTime]: { label: 'Time', duration: 5, unit: 'ms' },
  [SCENARIO_NODE_KINDS.enableFault]: { label: 'Enable', fault_id: 'fault' },
  [SCENARIO_NODE_KINDS.disableFault]: { label: 'Disable', fault_id: 'fault' },
  [SCENARIO_NODE_KINDS.assertRegister]: { label: 'Register', device_id: 'dev', register: 'STATUS', expected: '0x1' },
  [SCENARIO_NODE_KINDS.assertState]: { label: 'State', device_id: 'dev', expected_state: 'ready' },
  [SCENARIO_NODE_KINDS.assertResponse]: { label: 'Response', source: 'read_id', expected_hex: 'EF 40 18' },
  [SCENARIO_NODE_KINDS.assertError]: { label: 'Error', source: 'read_id', expected_code: 'fault_timeout' },
  [SCENARIO_NODE_KINDS.waitForEvent]: { label: 'Event', event_type: 'state_transition', timeout: 10, timeout_unit: 'ms' },
} as Record<string, Record<string, string | number>>)[kind]

function flow(kinds: string[]): FlowDocument {
  const nodes: FlowNodeDocument[] = [{ id: 'start', kind: SCENARIO_NODE_KINDS.start, position: { x: 0, y: 0 }, data: { label: 'Start' }, ui: {} }]
  kinds.forEach((kind, index) => nodes.push({ id: `node-${index}`, kind, position: { x: index * 100, y: index * 30 }, data: { ...data(kind), step_id: `step-${index}` }, ui: {} }))
  nodes.push({ id: 'end', kind: SCENARIO_NODE_KINDS.end, position: { x: 900, y: 0 }, data: { label: 'End' }, ui: {} })
  return { schema_version: 1, flow: { id: 'visual_scenario', name: 'Visual Scenario', kind: 'scenario', revision: 1, created_at: '2026-01-01', updated_at: '2026-01-01' }, nodes, edges: nodes.slice(0, -1).map((node, index) => ({ id: `edge-${index}`, kind: 'default', source: node.id, sourceHandle: 'out', target: nodes[index + 1].id, targetHandle: 'in', data: {}, ui: {} })), viewport: { x: 0, y: 0, zoom: 1 }, metadata: { scenario: { timeout_ms: 1000, continue_on_failure: false, description: '', tags: [], revision: 1 } } }
}

describe('scenario flow compiler', () => {

  it('maps all eleven runtime step types', () => {
    const result = compileScenarioFlow(flow([
      SCENARIO_NODE_KINDS.resetDevice, SCENARIO_NODE_KINDS.sendSpi, SCENARIO_NODE_KINDS.advanceTime,
      SCENARIO_NODE_KINDS.enableFault, SCENARIO_NODE_KINDS.disableFault, SCENARIO_NODE_KINDS.assertRegister,
      SCENARIO_NODE_KINDS.assertState, SCENARIO_NODE_KINDS.assertResponse, SCENARIO_NODE_KINDS.assertError,
      SCENARIO_NODE_KINDS.waitForEvent, SCENARIO_NODE_KINDS.sendI2c,
    ]))
    expect(result.errors).toEqual([])
    expect(result.document?.steps.map((step) => step.action)).toEqual(['reset_device', 'send_spi', 'advance_time', 'enable_fault', 'disable_fault', 'assert_register', 'assert_state', 'assert_response', 'assert_error', 'wait_for_event', 'send_i2c'])
    expect(Object.keys(result.stepNodeMap)).toHaveLength(11)
    expect(result.document?.steps.at(-1)).toMatchObject({ messages: [{ write: 'D0' }, { read: 1 }], save_as: 'chip_id' })
  })

  it('rejects steps that the runtime cannot run as drawn', () => {
    const forward = flow([SCENARIO_NODE_KINDS.assertResponse, SCENARIO_NODE_KINDS.sendSpi])
    expect(compileScenarioFlow(forward).errors.map((item) => item.code)).toContain('unknown-or-forward-result')
    const time = flow([SCENARIO_NODE_KINDS.advanceTime]); time.nodes[1].data = { label: 'tiny', duration: 1, unit: 'us' }
    expect(compileScenarioFlow(time).errors.map((item) => item.code)).toContain('time-not-representable')
    const messages = flow([SCENARIO_NODE_KINDS.sendI2c]); messages.nodes[1].data.messages = 'W D'
    expect(compileScenarioFlow(messages).errors.map((item) => item.code)).toContain('scenario-invalid-i2c-messages')
  })
})
