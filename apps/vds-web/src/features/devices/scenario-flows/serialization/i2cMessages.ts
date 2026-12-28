import { validHex } from './hex'

export type I2cStepMessage = { write: string } | { read: number }

const MAX_MESSAGES = 42
const MAX_READ_BYTES = 65_535

/** Formats `send_i2c` messages as editable text, e.g. `W D0; R 1`. */
export function formatI2cMessages(messages: unknown): string {
  if (!Array.isArray(messages)) return ''
  return messages.map((message: Partial<{ write: unknown; read: unknown }>) => message.write !== undefined ? `W ${String(message.write)}` : `R ${String(message.read)}`).join('; ')
}

/** Parses the text form; `null` when any message is malformed. */
export function parseI2cMessages(source: string): I2cStepMessage[] | null {
  const parts = source.split(';').map((part) => part.trim())
  if (parts.length > MAX_MESSAGES) return null
  const messages: I2cStepMessage[] = []
  for (const part of parts) {
    const [, kind, payload] = /^([WR])\s+(.+)$/i.exec(part) ?? []
    if (kind?.toUpperCase() === 'W' && validHex(payload)) messages.push({ write: payload.trim().toUpperCase().replace(/\s+/g, ' ') })
    else if (kind?.toUpperCase() === 'R' && /^\d+$/.test(payload) && Number(payload) >= 1 && Number(payload) <= MAX_READ_BYTES) messages.push({ read: Number(payload) })
    else return null
  }
  return messages
}
