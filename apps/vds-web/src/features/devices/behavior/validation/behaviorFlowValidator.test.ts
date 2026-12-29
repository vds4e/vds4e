import { describe, expect, it } from 'vitest'

import { explainRejectedConnection, validateFlowConnection } from '../../../flows/validation/validator'
import type { FlowEdgeDocument } from '../../../flows/types/flow'
import type { Device, DeviceRegister } from '../../../../types/api'
import { exampleDeviceBehaviorFlow, micronMt25ql256BehaviorFlow } from '../serialization/deviceBehaviorFlowFixtures'
import { validateBehaviorFlow } from './behaviorFlowValidator'

const registers: DeviceRegister[] = [{ name: 'STATUS', address: 1, width_bits: 8, access: 'ro', value: 0 }]
const rules = (document = exampleDeviceBehaviorFlow) => validateBehaviorFlow(document, { registers }).map((issue) => issue.ruleId)

const signal = (id: string, source: string, target: string): FlowEdgeDocument => ({ id, kind: 'device_behavior.signal', source, sourceHandle: 'out', target, targetHandle: 'in', data: {}, ui: {} })
/** The example with ready → Timer → busy and an unconnected NOT. */
function timedFlow() {
  const document = structuredClone(exampleDeviceBehaviorFlow)
  document.nodes.push(
    { id: 'timer', kind: 'device_behavior.timer', position: { x: 0, y: 0 }, data: { label: 'Timer', duration: 1, unit: 's' }, ui: {} },
    { id: 'not', kind: 'device_behavior.logical_not', position: { x: 0, y: 0 }, data: { label: 'NOT' }, ui: {} },
  )
  document.edges.push(signal('timed-in', 'state-ready', 'timer'), signal('timed-out', 'timer', 'state-busy'))
  return document
}

describe('device behavior validation', () => {
  it('accepts the safe cyclic example', () => expect(rules()).not.toContain('cycle-detected'))
  it('rejects missing/multiple initial states and duplicate names', () => {
    const missing = structuredClone(exampleDeviceBehaviorFlow); missing.nodes[0].kind = 'device_behavior.state'
    expect(rules(missing)).toContain('behavior-missing-initial')
    const multiple = structuredClone(exampleDeviceBehaviorFlow); multiple.nodes[1].kind = 'device_behavior.initial_state'
    expect(rules(multiple)).toContain('behavior-multiple-initial')
    const duplicate = structuredClone(exampleDeviceBehaviorFlow); duplicate.nodes[1].data.state_name = 'resetting'
    expect(rules(duplicate)).toContain('behavior-duplicate-state-name')
  })
  it('rejects invalid delay, empty trigger and conflicting transitions', () => {
    const document = structuredClone(exampleDeviceBehaviorFlow)
    document.edges[0].data.trigger = ''
    document.edges[0].data.delay_value = 1
    document.edges[0].data.delay_unit = 'ns'
    expect(rules(document)).toEqual(expect.arrayContaining(['behavior-empty-trigger', 'behavior-invalid-delay']))
    const conflict = structuredClone(exampleDeviceBehaviorFlow)
    conflict.edges.push({ ...structuredClone(conflict.edges[1]), id: 'conflict', target: 'initial-resetting' })
    expect(rules(conflict)).toContain('behavior-conflicting-transition')
  })
  it('checks register width and explicit internal read-only writes', () => {
    const document = structuredClone(exampleDeviceBehaviorFlow)
    const action = (document.nodes[0].data.entry_actions as Record<string, unknown>[])[0]
    action.value = '0x100'; action.allow_read_only_internal = false
    expect(rules(document)).toEqual(expect.arrayContaining(['behavior-register-value-overflow', 'behavior-read-only-register-action']))
  })
  it('reports unreachable states and unsupported guards', () => {
    const document = structuredClone(exampleDeviceBehaviorFlow)
    document.edges = document.edges.filter((edge) => edge.target !== 'state-busy')
    document.edges[0].data.guard_enabled = true
    document.edges[0].data.guard_register = 'STATUS'
    document.edges[0].data.guard_equals = 'not-an-expression'
    expect(rules(document)).toEqual(expect.arrayContaining(['behavior-unreachable-state', 'behavior-unsupported-guard']))
  })
  it('names device buses and transitions the runtime cannot run', () => {
    const forBus = (bus: string) => {
      const document = structuredClone(exampleDeviceBehaviorFlow)
      document.metadata.behavior = { device_id: 'target' }
      document.edges[0].data.delay_value = null
      document.edges[1].data.delay_value = 1
      return validateBehaviorFlow(document, { registers, devices: [{ id: 'target', bus } as Device] })
    }
    expect(forBus('uart').map((issue) => issue.ruleId)).toContain('behavior-unsupported-bus')
    const never = (bus: string) => forBus(bus).filter((issue) => issue.ruleId === 'behavior-event-never-sent').map((issue) => issue.edgeId)
    expect(never('spi')).toEqual([])
    expect(never('i2c')).toContain(exampleDeviceBehaviorFlow.edges[0].id)
    expect(never('i2c')).not.toContain(exampleDeviceBehaviorFlow.edges[1].id)
  })
  it('lets timing nodes start one state each', () => {
    const document = timedFlow()
    const connect = (source: string, target: string) => ({ source, sourceHandle: 'out', target, targetHandle: 'in' })
    expect(validateFlowConnection(document, connect('timer', 'state-busy'), 'device_behavior.signal')).toBe(true)
    expect(validateFlowConnection(document, connect('not', 'state-busy'), 'device_behavior.signal')).toBe(false)
    expect(explainRejectedConnection(document, connect('not', 'state-busy'), 'device_behavior.signal')).toMatch(/NOT cannot start a state/)
    expect(explainRejectedConnection(document, connect('timer', 'missing'), 'device_behavior.signal')).toBe('These two ports cannot be connected.')

    expect(validateBehaviorFlow(document).filter((issue) => issue.edgeId?.startsWith('timed') || issue.nodeId === 'timer')).toEqual([])
    document.edges.push(signal('timed-second', 'timer', 'initial-resetting'))
    expect(rules(document)).toContain('behavior-timer-multiple-states')
  })
  it('reports timing nodes that cannot work', () => {
    const document = timedFlow()
    document.edges = document.edges.filter((edge) => edge.id !== 'timed-in')
    document.edges.push(signal('timed-not', 'not', 'state-busy'))
    document.nodes.find((node) => node.id === 'timer')!.data.duration = 0
    expect(rules(document)).toEqual(expect.arrayContaining(['behavior-timer-not-started', 'behavior-signal-starts-state', 'behavior-invalid-duration']))
  })
  it('rejects signal cycles and file paths outside the runtime sandbox', () => {
    const document = structuredClone(micronMt25ql256BehaviorFlow)
    document.edges.push({
      id: 'signal-cycle',
      kind: 'device_behavior.signal',
      source: 'design-or',
      sourceHandle: 'out',
      target: 'design-not',
      targetHandle: 'in',
      data: {},
      ui: {},
    })
    const write = document.nodes.find((node) => node.kind === 'device_behavior.file_write')!
    write.data.path = '../outside.txt'
    expect(rules(document)).toEqual(expect.arrayContaining([
      'behavior-signal-cycle',
      'behavior-unsafe-file-path',
      'behavior-file-write-sandbox',
    ]))
  })
})
