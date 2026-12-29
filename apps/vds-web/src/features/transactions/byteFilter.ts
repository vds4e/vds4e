import type { LiveTransaction } from './transactionModel'

/** The bytes to search for: empty for a blank query, `null` for a malformed or half-typed one. */
export function parseByteFilter(input: string): number[] | null {
  const value = input.trim()
  if (!value) return []
  const bytes: number[] = []
  for (const token of value.split(/\s+/)) {
    const hex = token.replace(/^0x/i, '')
    if (!/^[a-f\d]+$/i.test(hex) || hex.length % 2 !== 0) return null
    for (let i = 0; i < hex.length; i += 2) {
      bytes.push(Number.parseInt(hex.slice(i, i + 2), 16))
    }
  }
  return bytes
}

/** Whether the bytes occur contiguously within TX or within RX. */
export function matchesByteFilter(
  { request, response }: Pick<LiveTransaction, 'request' | 'response'>,
  bytes: number[],
): boolean {
  if (bytes.length === 0) return true
  for (const data of [request, response]) {
    for (let start = 0; start <= data.length - bytes.length; start += 1) {
      if (data[start] === bytes[0] && bytes.every((byte, i) => data[start + i] === byte)) return true
    }
  }
  return false
}
