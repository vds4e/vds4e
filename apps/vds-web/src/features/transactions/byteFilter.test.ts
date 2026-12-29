import { describe, expect, it } from 'vitest'
import { matchesByteFilter, parseByteFilter } from './byteFilter'

describe('transaction hex search', () => {
  const tx = { request: [0x9f, 0x00], response: [0xaa, 0xaa, 0xbb] }
  it('accepts compact, spaced and prefixed bytes in either direction', () => {
    for (const query of ['9F00', ' 0x9f 00 ', 'AA 0Xbb', '00', '']) {
      expect(matchesByteFilter(tx, parseByteFilter(query)!)).toBe(true)
    }
  })
  it('keeps TX and RX separate and matches whole bytes', () => {
    for (const query of ['00 aa', 'f0', 'aa bb 00']) {
      expect(matchesByteFilter(tx, parseByteFilter(query)!)).toBe(false)
    }
  })
  it('rejects incomplete or invalid tokens', () => {
    for (const query of ['0x', '0', '1 2', 'gg', 'aa-bb']) {
      expect(parseByteFilter(query)).toBeNull()
    }
  })
})
