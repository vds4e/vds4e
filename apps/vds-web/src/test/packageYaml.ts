import type { JsonValue } from '../features/flows/types/flow'

/**
 * Reads the YAML subset used by the packaged behavior flows: block mappings and
 * lists, one-line `{…}` and `[…]`, strings, numbers, booleans and null. Anything
 * else is an error, so a file that outgrows the subset fails its test.
 */
export function parsePackageYaml(source: string): JsonValue {
  const lines = source.split('\n')
    .filter((line) => line.trim() && !line.trim().startsWith('#'))
    .map((line) => ({ indent: line.length - line.trimStart().length, text: line.trim() }))
  let index = 0

  const block = (indent: number): JsonValue => {
    if (lines[index].text.startsWith('- ')) {
      const list: JsonValue[] = []
      while (index < lines.length && lines[index].indent === indent && lines[index].text.startsWith('- ')) {
        const text = lines[index].text.slice(2)
        if (/^[[{]/.test(text)) {
          list.push(inline(text))
          index += 1
        } else {
          // The first key of the item stands on the line of the dash.
          lines[index] = { indent: indent + 2, text }
          list.push(block(indent + 2))
        }
      }
      return list
    }
    const mapping: Record<string, JsonValue> = {}
    while (index < lines.length && lines[index].indent === indent && !lines[index].text.startsWith('- ')) {
      const match = /^([\w.-]+):(?:\s+(.*))?$/.exec(lines[index].text)
      if (!match) throw new Error(`Unsupported YAML: ${lines[index].text}`)
      index += 1
      const nested = index < lines.length && lines[index].indent > indent
      if (match[2] === undefined && !nested) throw new Error(`Missing value: ${match[1]}`)
      mapping[match[1]] = match[2] === undefined ? block(lines[index].indent) : inline(match[2])
    }
    return mapping
  }

  const result = block(0)
  if (index !== lines.length) throw new Error(`Unsupported YAML: ${lines[index].text}`)
  return result
}

function scalar(text: string): JsonValue {
  if (/^[&*!|>%@`]/.test(text) || text.includes(' #')) throw new Error(`Unsupported YAML: ${text}`)
  if (text === 'true' || text === 'false') return text === 'true'
  if (text === 'null' || text === '~') return null
  return /^-?\d+(\.\d+)?$/.test(text) ? Number(text) : text
}

function inline(text: string): JsonValue {
  if (!/^[[{"]/.test(text)) return scalar(text)
  let position = 0
  const skip = () => { while (text[position] === ' ') position += 1 }
  const expect = (character: string) => {
    if (text[position] !== character) throw new Error(`Unsupported YAML: ${text}`)
    position += 1
  }
  const value = (): JsonValue => {
    skip()
    if (text[position] === '"') {
      const quoted = /^"(?:[^"\\]|\\.)*"/.exec(text.slice(position))
      if (!quoted) throw new Error(`Unsupported YAML: ${text}`)
      position += quoted[0].length
      return JSON.parse(quoted[0]) as string
    }
    if (text[position] === '[' || text[position] === '{') {
      const isList = text[position] === '['
      const close = isList ? ']' : '}'
      const list: JsonValue[] = []
      const mapping: Record<string, JsonValue> = {}
      position += 1
      for (skip(); text[position] !== close; skip()) {
        if (isList) list.push(value())
        else {
          const key = /^[\w.-]+/.exec(text.slice(position))?.[0] ?? ''
          position += key.length
          expect(':')
          mapping[key] = value()
        }
        skip()
        if (text[position] !== close) expect(',')
      }
      position += 1
      return isList ? list : mapping
    }
    const plain = /^[^,\]}]+/.exec(text.slice(position))?.[0]
    if (!plain) throw new Error(`Unsupported YAML: ${text}`)
    position += plain.length
    return scalar(plain.trim())
  }
  const result = value()
  skip()
  if (position !== text.length) throw new Error(`Unsupported YAML: ${text}`)
  return result
}
