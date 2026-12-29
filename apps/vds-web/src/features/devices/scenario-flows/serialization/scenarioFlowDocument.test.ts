import { describe, expect, it } from 'vitest'
import { scenarioDocumentToFlow } from './scenarioFlowDocument'
import { compileScenarioFlow } from '../compiler/compileScenarioFlow'

describe('scenario flow persistence', () => {

  it('opens a packaged scenario as an equivalent visual document', () => {
    const packaged = {
      schema_version: 1,
      scenario: { id: 'reset-check', name: 'Reset Check', timeout_ms: 750 },
      steps: [
        { id: 'reset', action: 'reset_device', device: 'spi-flash-0', continue_on_failure: false },
        { id: 'read', action: 'send_i2c', device: 'spi-flash-0', messages: [{ write: 'F7' }, { read: 8 }], save_as: 'burst', continue_on_failure: false },
        { id: 'settle', action: 'advance_time', duration_ms: 5, continue_on_failure: false },
        { id: 'ready', action: 'assert_state', device: 'spi-flash-0', expected: 'ready', continue_on_failure: true },
      ],
    }
    const visual = scenarioDocumentToFlow(packaged, { deviceId: 'spi-flash-0', now: '2026-01-01T00:00:00.000Z' })
    const compiled = compileScenarioFlow(visual)

    expect(visual.nodes.map((node) => node.kind)).toEqual(['scenario.start', 'scenario.reset_device', 'scenario.send_i2c', 'scenario.advance_time', 'scenario.assert_state', 'scenario.end'])
    expect(compiled.errors).toEqual([])
    expect(compiled.document).toEqual(packaged)
  })
})
