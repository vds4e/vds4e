import { beforeEach, describe, expect, it } from 'vitest'

import { flowFixture } from '../testFixtures'
import { useFlowStore } from './flowStore'

describe('flow store commands and history', () => {
  beforeEach(() => useFlowStore.getState().loadDocument(flowFixture()))

  it('creates and bulk-deletes nodes and incident edges', () => {
    expect(useFlowStore.getState().addNode('placeholder_action', { x: 10, y: 20 }, 'new-action')).toBe('new-action')
    useFlowStore.getState().connect({ source: 'action', sourceHandle: 'out', target: 'new-action', targetHandle: 'in' }, 'default', 'edge-new')
    useFlowStore.getState().select(['action', 'new-action'], [])
    useFlowStore.getState().deleteSelection()
    expect(useFlowStore.getState().document.nodes.map((node) => node.id)).toEqual(['start', 'end'])
    expect(useFlowStore.getState().document.edges).toEqual([])
  })

  it('compacts a completed drag into one history entry', () => {
    useFlowStore.getState().beginGesture()
    useFlowStore.getState().moveNodes({ action: { x: 250, y: 20 } })
    useFlowStore.getState().moveNodes({ action: { x: 270, y: 40 } })
    expect(useFlowStore.getState().past).toHaveLength(0)
    useFlowStore.getState().endGesture()
    expect(useFlowStore.getState().past).toHaveLength(1)
    useFlowStore.getState().undo()
    expect(useFlowStore.getState().document.nodes.find((node) => node.id === 'action')?.position).toEqual({ x: 240, y: 0 })
  })

  it('stays dirty when the local write fails', () => {
    useFlowStore.getState().updateNodeData('action', { label: 'Changed' })
    expect(() => useFlowStore.getState().saveLocally(() => { throw new Error('quota exceeded') })).toThrow('quota exceeded')
    expect(useFlowStore.getState().isDirty).toBe(true)
  })

  it('prevents every persisted mutation in read-only mode', () => {
    useFlowStore.getState().setReadOnly(true)
    const before = structuredClone(useFlowStore.getState().document)
    expect(useFlowStore.getState().addNode('placeholder_action', { x: 1, y: 1 })).toBeNull()
    useFlowStore.getState().deleteSelection()
    useFlowStore.getState().undo()
    expect(useFlowStore.getState().document).toEqual(before)
  })

  it('preserves the current document when import fails and replaces it in one history entry when valid', () => {
    const before = structuredClone(useFlowStore.getState().document)
    expect(useFlowStore.getState().importJson('{bad')).toMatchObject({ ok: false })
    expect(useFlowStore.getState().document).toEqual(before)
    const duplicate = flowFixture()
    duplicate.nodes.push(structuredClone(duplicate.nodes[0]))
    expect(useFlowStore.getState().importJson(JSON.stringify(duplicate))).toMatchObject({ ok: false })
    expect(useFlowStore.getState().document).toEqual(before)
    const imported = flowFixture()
    imported.flow.id = 'imported'
    expect(useFlowStore.getState().importJson(JSON.stringify(imported))).toMatchObject({ ok: true })
    expect(useFlowStore.getState().document.flow.id).toBe('imported')
    expect(useFlowStore.getState().past).toHaveLength(1)
  })
})
