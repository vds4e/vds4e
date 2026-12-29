import { expect, it } from 'vitest'

import { flowFixture } from '../testFixtures'
import { deserializeFlowDocument, serializeFlowDocument } from './flowDocument'

it('reads back what it wrote and refuses a newer format', () => {
  const document = flowFixture()
  expect(deserializeFlowDocument(serializeFlowDocument(document))).toEqual(document)
  expect(() => deserializeFlowDocument(JSON.stringify({ ...document, schema_version: 99 }))).toThrow('supports version 1')
})
