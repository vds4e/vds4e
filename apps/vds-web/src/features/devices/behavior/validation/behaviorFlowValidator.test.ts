import { expect, it } from 'vitest'

import { bme280Device, bme280Flow, bme280Registers } from '../../../../test/bme280'
import type { FlowDocument } from '../../../flows/types/flow'
import { validateBehaviorFlow } from './behaviorFlowValidator'

/** The rules that the BME280 flow breaks after `change`. */
function broken(change: (flow: FlowDocument, edge: (id: string) => FlowDocument['edges'][number]) => void, bus = 'i2c') {
  const flow = bme280Flow()
  change(flow, (id) => flow.edges.find((edge) => edge.id === id)!)
  return validateBehaviorFlow(flow, { devices: [{ ...bme280Device, bus }], registers: bme280Registers }).map((issue) => issue.ruleId)
}

it('reports flows that the device cannot run', () => {
  expect(broken(() => undefined)).toEqual([])
  expect(broken(() => undefined, 'uart')).toContain('behavior-unsupported-bus')
  expect(broken((flow) => { flow.nodes = flow.nodes.filter((node) => node.kind !== 'device_behavior.initial_state') })).toContain('behavior-missing-initial')
  expect(broken((flow, edge) => { flow.edges.push({ ...edge('converted-sleep'), id: 'conflict', target: 'state-normal' }) })).toContain('behavior-conflicting-transition')
  // Nothing sends a misspelled event, so its state would never be reached.
  expect(broken((_, edge) => { edge('converted-normal').data.trigger = 'convertd' })).toContain('behavior-event-never-sent')
  expect(broken((_, edge) => { edge('sleep-normal').data.trigger = 'mesure' })).toContain('behavior-unknown-write-event')
})
