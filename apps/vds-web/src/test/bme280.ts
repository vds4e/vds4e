import { readFileSync } from 'node:fs'

import { deserializeFlowDocument } from '../features/flows/serialization/flowDocument'
import type { DeviceRegister } from '../types/api'
import { testDevice } from './fixtures'
import { parsePackageYaml } from './packageYaml'

const readPackageFile = (path: string) => readFileSync(`${import.meta.dirname}/../../../../device-models/examples/bosch-bme280/${path}`, 'utf8')
const flowYaml = readPackageFile('flows/behavior.yaml')
const modelYaml = readPackageFile('model/device.yaml')

/** The flow of the BME280 package as the server returns it. */
export function bme280Flow() {
  return deserializeFlowDocument(JSON.stringify(parsePackageYaml(flowYaml)))
}

export const bme280Device = testDevice({ id: 'bosch-bme280', bus: 'i2c', state: 'sleep' })

/** Registers that the package's model declares and its flow uses. */
export const bme280Registers: DeviceRegister[] = (['ctrl_meas', 'status'] as const).map((name) => {
  const definition = new RegExp(`- name: ${name}\\n\\s+address: (0x\\w+)\\n\\s+width_bits: (\\d+)\\n\\s+reset_value: (0x\\w+)\\n\\s+access: (\\w+)(?:\\n\\s+write_event: (\\w+))?`).exec(modelYaml)
  if (!definition) throw new Error(`The BME280 model does not declare ${name}`)
  const [, address, width, value, access, writeEvent] = definition
  return { name, address: Number(address), width_bits: Number(width), value: Number(value), access, ...(writeEvent ? { write_event: writeEvent } : {}) }
})
