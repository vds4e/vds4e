import { expect, it } from 'vitest'

import { testDevice } from '../test/fixtures'
import { deviceLabels } from './deviceLabels'

it('adds the ID only to devices that share a name', () => {
  const labels = deviceLabels([
    testDevice({ id: 'flash-0', name: 'Flash' }),
    testDevice({ id: 'flash-1', name: 'Flash' }),
    testDevice({ id: 'eeprom', name: 'EEPROM' }),
  ])
  expect([...labels.values()]).toEqual(['Flash (flash-0)', 'Flash (flash-1)', 'EEPROM'])
})
