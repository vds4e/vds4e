import { describe, expect, it } from 'vitest'

import { exampleDeviceBehaviorFlow, micronMt25ql256BehaviorFlow } from '../serialization/deviceBehaviorFlowFixtures'
import { compileDeviceBehaviorFlow, serializeCompiledDeviceBehavior } from './compileDeviceBehaviorFlow'

describe('device behavior compiler', () => {
  it('compiles state actions, delayed events and cyclic transitions deterministically', () => {
    const source = structuredClone(exampleDeviceBehaviorFlow)
    const first = compileDeviceBehaviorFlow(source)
    const shuffled = structuredClone(source)
    shuffled.nodes.reverse(); shuffled.edges.reverse()
    const second = compileDeviceBehaviorFlow(shuffled)
    expect(first.errors).toEqual([])
    expect(serializeCompiledDeviceBehavior(first.document!)).toBe(serializeCompiledDeviceBehavior(second.document!))
    expect(first.document?.state_machine.initial_state).toBe('resetting')
    expect(first.document?.state_machine.states.resetting.delayed_events).toEqual([{ event: 'reset_complete', delay_us: 5000 }])
    expect(first.document?.state_machine.states.resetting.entry_actions?.[0].set_register).toMatchObject({ name: 'STATUS', value: 1, mask: 1 })
    expect(first.document?.state_machine.states.busy.transitions).toContainEqual({ event: 'operation_completed', target: 'ready' })
    expect(source).toEqual(exampleDeviceBehaviorFlow)
  })

  it('ignores node coordinates and reports structured validation errors', () => {
    const moved = structuredClone(exampleDeviceBehaviorFlow)
    moved.nodes.forEach((node, index) => { node.position = { x: index * 999, y: -index * 42 } })
    expect(compileDeviceBehaviorFlow(moved).document).toEqual(compileDeviceBehaviorFlow(exampleDeviceBehaviorFlow).document)
    moved.nodes = moved.nodes.filter((node) => node.kind !== 'device_behavior.initial_state')
    const result = compileDeviceBehaviorFlow(moved)
    expect(result.document).toBeNull()
    expect(result.errors).toContainEqual(expect.objectContaining({ code: 'behavior-missing-initial' }))
  })

  it('compiles State → Timer → State into a transition of the first state', () => {
    const document = structuredClone(exampleDeviceBehaviorFlow)
    const signal = (id: string, source: string, target: string) => ({ id, kind: 'device_behavior.signal', source, sourceHandle: 'out', target, targetHandle: 'in', data: {}, ui: {} })
    document.nodes.push({ id: 'timer', kind: 'device_behavior.timer', position: { x: 0, y: 0 }, data: { label: 'Timer', duration: 1, unit: 's' }, ui: {} })
    document.edges.push(signal('start', 'state-ready', 'timer'), signal('finish', 'timer', 'state-busy'))

    const result = compileDeviceBehaviorFlow(document)

    expect(result.errors).toEqual([])
    const { states } = result.document!.state_machine
    expect(states.ready.transitions).toContainEqual({ event: 'signal:timer', target: 'busy' })
    expect(states.busy.transitions).not.toContainEqual(expect.objectContaining({ event: 'signal:timer' }))
    expect(result.document?.signal_graph).toMatchObject({ edges: [], state_roots: { ready: [{ target: 'timer', target_port: 'in' }] }, state_events: { timer: 'signal:timer' } })
    expect(Object.values(result.transitionEdgeMap).flat()).toContain('finish')
  })

  it('compiles the Micron MT25QL256 visual reference', () => {
    const result = compileDeviceBehaviorFlow(micronMt25ql256BehaviorFlow)
    expect(result.errors).toEqual([])
    expect(result.document?.state_machine.initial_state).toBe('resetting')
    expect(Object.keys(result.document?.state_machine.states ?? {})).toHaveLength(7)
    expect(result.document?.state_machine.states.programming.transitions).toContainEqual({
      event: 'operation_completed',
      target: 'ready',
    })
    expect(Object.keys(result.document?.signal_graph?.nodes ?? {})).toHaveLength(13)
    expect(result.document?.signal_graph?.state_roots.ready).toContainEqual({
      target: 'design-timer',
      target_port: 'in',
    })
    expect(result.document?.signal_graph?.edges).toContainEqual({
      source: 'design-file-read',
      target: 'design-file-write',
      target_port: 'b',
    })
  })
})
