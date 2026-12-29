import { expect, it } from 'vitest'

import type { FlowNodeDocument } from '../../../flows/types/flow'
import { createScenarioFlowDocument } from '../serialization/scenarioFlowDocument'
import { SCENARIO_NODE_KINDS } from '../types/scenarioFlow'
import { validateScenarioFlow } from './scenarioFlowValidator'

/** The rules that a scenario of reset steps with these connections breaks. */
function broken(...connections: [source: string, target: string][]) {
  const flow = createScenarioFlowDocument()
  const reset = (id: string): FlowNodeDocument => ({ id, kind: SCENARIO_NODE_KINDS.resetDevice, position: { x: 0, y: 0 }, data: { label: id, device_id: 'd' }, ui: {} })
  flow.nodes.push(reset('a'), reset('b'))
  flow.edges = connections.map(([source, target]) => ({ id: `${source}-${target}`, kind: 'default', source, sourceHandle: 'out', target, targetHandle: 'in', data: {}, ui: {} }))
  return validateScenarioFlow(flow).map((item) => item.ruleId)
}

it('reports steps that would not run or never end', () => {
  expect(broken(['start', 'a'], ['a', 'end'])).toContain('disconnected-executable')
  expect(broken(['start', 'a'], ['start', 'b'], ['a', 'end'])).toContain('start-outgoing')
  expect(broken(['start', 'a'], ['a', 'b'], ['b', 'a'])).toContain('scenario-cycle')
})
