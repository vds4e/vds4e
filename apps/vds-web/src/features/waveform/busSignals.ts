import type { Adapter } from '../../types/api'
import type { LiveTransaction } from '../transactions/transactionModel'
import type { DigitalLogicLevel, ProtocolPacket, WaveformSample } from './types'

/**
 * The only place that turns one transaction into signal edges. The Bus Analyzer
 * scope and the Logic Analyzer both draw its result.
 */

/** One signal of a transaction. */
export interface SignalLane {
  key: string
  name: string
  pinType: string
  /** Level before the transaction. */
  idle: DigitalLogicLevel
  samples: WaveformSample[]
  packets: ProtocolPacket[]
}

export interface TransactionSignals {
  lanes: SignalLane[]
  /** Packets of every lane in drawing order. */
  packets: ProtocolPacket[]
  startNs: number
  endNs: number
}

export interface SignalOptions {
  startNs?: number
  /** Address of the I2C device; transactions do not carry it. */
  i2cAddress?: number
}

/** Assumed bit times: transactions carry no clock rate. */
export const BIT_NS = { spi: 200, i2c: 2_500, uart: 8_680, can: 2_000 } as const

const GPIO_PULSE_NS = 1_000
const MAX_GPIO_LEVEL_LANES = 8

export function hex(byte: number): string {
  return byte.toString(16).padStart(2, '0').toUpperCase()
}

function byteDetail(byte: number): string {
  return `0x${hex(byte)} (0b${byte.toString(2).padStart(8, '0')})`
}

function asciiChar(byte: number): string {
  return byte >= 32 && byte <= 126 ? String.fromCharCode(byte) : '.'
}

function bitsOf(byte: number): DigitalLogicLevel[] {
  return Array.from({ length: 8 }, (_, bit) => ((byte >> (7 - bit)) & 1) as DigitalLogicLevel)
}

class SignalBuilder {
  readonly lanes: SignalLane[] = []
  readonly packets: ProtocolPacket[] = []
  readonly startNs: number
  now: number
  private readonly transaction: LiveTransaction
  private readonly bus: string

  constructor(transaction: LiveTransaction, bus: string, startNs: number) {
    this.transaction = transaction
    this.bus = bus
    this.startNs = startNs
    this.now = startNs
  }

  lane(key: string, name: string, pinType: string, idle: DigitalLogicLevel): SignalLane {
    const lane: SignalLane = { key, name, pinType, idle, samples: [], packets: [] }
    this.lanes.push(lane)
    return lane
  }

  set(lane: SignalLane, value: DigitalLogicLevel, timeNs = this.now) {
    lane.samples.push({ timeNs, value })
  }

  packet(
    lane: SignalLane,
    id: string,
    startTimeNs: number,
    endTimeNs: number,
    content: Pick<ProtocolPacket, 'type' | 'label' | 'detail' | 'byte'>,
  ) {
    const packet: ProtocolPacket = {
      id: `${this.bus}-${this.transaction.id}-${id}`,
      transactionId: this.transaction.transactionId,
      bus: this.bus,
      deviceId: this.transaction.deviceId,
      channelId: `${this.transaction.deviceId}:${lane.key}`,
      startTimeNs,
      endTimeNs,
      ...content,
      ...(content.byte === undefined ? {} : { hex: hex(content.byte) }),
    }
    lane.packets.push(packet)
    this.packets.push(packet)
  }
}

/**
 * Byte slots of an SPI transfer. The spidev adapter returns a short response at
 * the end of the transfer. A response longer than the request needs clocks of
 * its own, so it follows the request.
 */
export function spiSlots(requestLength: number, responseLength: number) {
  const count = responseLength > requestLength ? requestLength + responseLength : requestLength
  return { count, responseOffset: count - responseLength }
}

/** Mode 0, MSB first: the only SPI setting that the device runtime accepts. */
function spi(b: SignalBuilder, { request, response }: LiveTransaction) {
  const cs = b.lane('cs', 'CS#', 'CS', 1)
  const sclk = b.lane('sclk', 'SCLK', 'CLK', 0)
  const mosi = b.lane('mosi', 'MOSI', 'MOSI', 0)
  const miso = b.lane('miso', 'MISO', 'MISO', 0)
  const half = BIT_NS.spi / 2
  const { count, responseOffset } = spiSlots(request.length, response.length)

  b.set(cs, 0)
  b.packet(cs, 'cs-assert', b.now, b.now + half, { type: 'control', label: 'CS# ASSERT', detail: 'Chip select driven low' })
  b.now += half

  for (let slot = 0; slot < count; slot += 1) {
    const sent = request.at(slot)
    const responseIndex = slot - responseOffset
    const received = responseIndex >= 0 ? response[responseIndex] : undefined
    const sentBits = bitsOf(sent ?? 0)
    const receivedBits = bitsOf(received ?? 0)
    const byteStart = b.now
    for (let bit = 0; bit < 8; bit += 1) {
      b.set(mosi, sentBits[bit])
      b.set(miso, receivedBits[bit])
      b.set(sclk, 0)
      b.now += half
      b.set(sclk, 1)
      b.now += half
    }
    b.set(sclk, 0)
    if (sent !== undefined) {
      b.packet(mosi, `mosi-${slot}`, byteStart, b.now, {
        type: slot === 0 ? 'control' : 'data',
        label: slot === 0 ? `OP 0x${hex(sent)}` : `0x${hex(sent)}`,
        detail: `MOSI Byte ${slot}: ${byteDetail(sent)}`,
        byte: sent,
      })
    }
    if (received !== undefined) {
      b.packet(miso, `miso-${responseIndex}`, byteStart, b.now, {
        type: 'data',
        label: `0x${hex(received)}`,
        detail: `MISO Byte ${responseIndex}: ${byteDetail(received)}`,
        byte: received,
      })
    }
    b.now += half
  }

  b.set(cs, 1)
  b.set(mosi, 0)
  b.set(miso, 0)
  b.packet(cs, 'cs-deassert', b.now, b.now + half, { type: 'control', label: 'CS# DEASSERT', detail: 'Chip select returned high' })
  b.now += half
}

/** Errors for which the I2C adapter reports that the address was not acknowledged. */
const ADDRESS_NACK_ERRORS = ['device_busy', 'device_not_found']

function i2c(b: SignalBuilder, transaction: LiveTransaction, address?: number) {
  const { request, response, status, errorCode } = transaction
  const scl = b.lane('scl', 'SCL', 'CLK', 1)
  const sda = b.lane('sda', 'SDA', 'SDA', 1)
  const quarter = BIT_NS.i2c / 4
  const failed = status === 'error'

  const clock = (level: DigitalLogicLevel) => {
    b.set(sda, level)
    b.now += quarter
    b.set(scl, 1)
    b.now += quarter * 2
    b.set(scl, 0)
    b.now += quarter
  }
  const frame = (
    id: string,
    bits: DigitalLogicLevel[],
    content: Pick<ProtocolPacket, 'type' | 'label' | 'detail' | 'byte'>,
    nack?: string,
  ) => {
    const start = b.now
    bits.forEach(clock)
    const ackStart = b.now
    clock(nack ? 1 : 0)
    b.packet(sda, id, start, ackStart, content)
    b.packet(sda, `${id}-ack`, ackStart, b.now, nack
      ? { type: 'nack', label: 'NACK', detail: nack }
      : { type: 'ack', label: 'ACK', detail: 'Acknowledged' })
  }
  const start = (id: string, label: string, detail: string) => {
    b.set(sda, 0)
    b.packet(sda, id, b.now, b.now + quarter * 2, { type: 'start', label, detail })
    b.now += quarter
    b.set(scl, 0)
    b.now += quarter
  }
  const restart = () => {
    b.set(sda, 1)
    b.now += quarter
    b.set(scl, 1)
    b.now += quarter
    start('restart', 'RESTART', 'Repeated START condition')
  }
  const addressFrame = (id: string, direction: 'W' | 'R' | '?', nack?: string) => {
    const readBit = direction === '?' ? -1 : direction === 'R' ? 1 : 0
    const operation = { W: 'write', R: 'read', '?': 'direction not reported' }[direction]
    if (address === undefined) {
      frame(id, [...Array<DigitalLogicLevel>(7).fill(-1), readBit], {
        type: 'address',
        label: `ADDR ? [${direction}]`,
        detail: `Device address not known, ${operation}`,
      }, nack)
      return
    }
    // A 10-bit address sends its two high bits behind the reserved prefix 11110.
    const wide = address > 0x7f
    const first = wide ? 0x78 | (address >> 8) : address
    frame(id, [...bitsOf(first << 1).slice(0, 7), readBit], {
      type: 'address',
      label: `ADDR 0x${hex(address)} [${direction}]`,
      detail: `${wide ? '10' : '7'}-bit address 0x${hex(address)} from the adapter binding, ${operation}`,
      byte: direction === '?' ? undefined : (first << 1) | (direction === 'R' ? 1 : 0),
    }, nack)
    if (wide && direction !== 'R' && !nack) {
      frame(`${id}-low`, bitsOf(address & 0xff), {
        type: 'address',
        label: `ADDR low 0x${hex(address & 0xff)}`,
        detail: 'Low byte of the 10-bit address',
        byte: address & 0xff,
      })
    }
  }

  b.set(scl, 1)
  b.set(sda, 1)
  b.now += quarter * 2
  start('start', 'START', 'I2C Bus Start Condition')

  const addressRefused = failed && (ADDRESS_NACK_ERRORS.includes(errorCode ?? '') || request.length === 0)
  const failure = `Transfer failed: ${errorCode ?? 'error'}`
  const readOnly = request.length === 0 && response.length > 0
  const wideRead = readOnly && address !== undefined && address > 0x7f
  if (!readOnly || wideRead) {
    // A failed transfer without written bytes can be a read or a quick write.
    addressFrame('addr-w', failed && request.length === 0 ? '?' : 'W', addressRefused ? failure : undefined)
  }
  if (!addressRefused) {
    request.forEach((byte, index) => {
      const last = index === request.length - 1
      frame(`data-${index}`, bitsOf(byte), { type: 'data', label: `0x${hex(byte)}`, detail: `Written byte ${index}: ${byteDetail(byte)}`, byte },
        failed && last ? `${failure}; the refused byte is not reported` : undefined)
    })
  }
  if (response.length > 0) {
    if (!readOnly || wideRead) restart()
    addressFrame('addr-r', 'R')
    response.forEach((byte, index) => {
      const last = index === response.length - 1
      frame(`read-${index}`, bitsOf(byte), { type: 'data', label: `0x${hex(byte)}`, detail: `Read byte ${index}: ${byteDetail(byte)}`, byte },
        last ? 'The host ends the read' : undefined)
    })
  }

  b.set(sda, 0)
  b.now += quarter
  b.set(scl, 1)
  b.now += quarter
  b.set(sda, 1)
  b.packet(sda, 'stop', b.now - quarter, b.now + quarter, { type: 'stop', label: 'STOP', detail: 'I2C Bus Stop Condition' })
  b.now += quarter * 2
}

/** 8N1, LSB first. The device answers after it received the request. */
function uart(b: SignalBuilder, { request, response }: LiveTransaction) {
  const bit = BIT_NS.uart
  const start = b.now
  const send = (lane: SignalLane, bytes: number[]) => {
    bytes.forEach((byte, index) => {
      const frameStart = b.now
      const levels: DigitalLogicLevel[] = [0, ...bitsOf(byte).reverse(), 1]
      levels.forEach((level) => {
        b.set(lane, level)
        b.now += bit
      })
      b.packet(lane, `${lane.key}-start-${index}`, frameStart, frameStart + bit, { type: 'start', label: 'START', detail: 'UART Frame Start Bit' })
      b.packet(lane, `${lane.key}-data-${index}`, frameStart + bit, frameStart + 9 * bit, {
        type: 'data',
        label: `0x${hex(byte)} ('${asciiChar(byte)}')`,
        detail: `${lane.name} Byte: 0x${hex(byte)} · '${asciiChar(byte)}'`,
        byte,
      })
      b.packet(lane, `${lane.key}-stop-${index}`, frameStart + 9 * bit, b.now, { type: 'stop', label: 'STOP', detail: 'UART Stop Bit' })
    })
  }
  const tx = b.lane('tx', 'TX', 'TX', 1)
  const rx = b.lane('rx', 'RX', 'RX', 1)
  send(tx, request)
  send(rx, response)
  b.now = Math.max(b.now, start + bit)
}

function can(b: SignalBuilder, { transactionId, request }: LiveTransaction) {
  const tx = b.lane('can_tx', 'CAN_TX', 'CAN_TX', 1)
  const rx = b.lane('can_rx', 'CAN_RX', 'CAN_RX', 1)
  const high = b.lane('can_h', 'CAN_H', 'CAN_H', 0)
  const low = b.lane('can_l', 'CAN_L', 'CAN_L', 1)

  // A 0 is dominant: CAN_H high (3.5 V), CAN_L low (1.5 V).
  const send = (value: number, width: number) => {
    const start = b.now
    for (let shift = width - 1; shift >= 0; shift -= 1) {
      const level = ((value >> shift) & 1) as DigitalLogicLevel
      b.set(tx, level)
      b.set(rx, level)
      b.set(high, level ? 0 : 1)
      b.set(low, level)
      b.now += BIT_NS.can
    }
    return start
  }

  b.packet(tx, 'sof', send(0, 1), b.now, { type: 'start', label: 'SOF', detail: 'CAN Start of Frame (Dominant)' })
  const canId = (transactionId * 0x11) & 0x7ff
  const idText = `0x${canId.toString(16).toUpperCase()}`
  b.packet(tx, 'id', send(canId, 11), b.now, { type: 'address', label: `ID ${idText}`, detail: `CAN Standard Identifier ${idText}` })
  send(0, 3) // RTR, IDE and r0
  const dlc = Math.min(request.length, 8)
  b.packet(tx, 'dlc', send(dlc, 4), b.now, { type: 'control', label: `DLC ${dlc}`, detail: `Data Length Code: ${dlc} bytes` })
  request.slice(0, 8).forEach((byte, index) => {
    b.packet(tx, `data-${index}`, send(byte, 8), b.now, { type: 'data', label: `0x${hex(byte)}`, detail: `CAN Data Byte ${index}: 0x${hex(byte)}`, byte })
  })
  // Placeholder pattern, then the recessive delimiter.
  b.packet(tx, 'crc', send(0b0101010101010101, 16), b.now, { type: 'control', label: 'CRC', detail: '15-bit CRC + Delimiter' })
  b.packet(tx, 'ack', send(0b01, 2), b.now, { type: 'ack', label: 'ACK', detail: 'CAN Acknowledge' })
  b.packet(tx, 'eof', send(0x7f, 7), b.now, { type: 'stop', label: 'EOF', detail: 'CAN End of Frame' })
}

/** Level of every GPIO line after the exchange; -1 when it failed. */
export function gpioLevels({ request, response, status }: LiveTransaction): DigitalLogicLevel[] {
  return Array.from({ length: Math.max(request.length, response.length) }, (_, line) => {
    if (status === 'error') return -1
    return (response[line] ?? request[line]) ? 1 : 0
  })
}

function gpio(b: SignalBuilder, transaction: LiveTransaction) {
  const start = b.now
  const end = start + GPIO_PULSE_NS
  const lane = (line: number, idle: DigitalLogicLevel) => b.lane(`io_${line}`, `IO_${line}`, 'PIN', idle)
  const edges = [...transaction.gpioEdges ?? []].sort((left, right) => left.line - right.line)
  edges.forEach(({ line, from, to }) => {
    const pin = lane(line, from)
    b.set(pin, from)
    b.set(pin, to, start + 200)
    b.packet(pin, `line-${line}`, start, end, {
      type: 'edge',
      label: `${from ? 'HIGH' : 'LOW'} → ${to ? 'HIGH' : 'LOW'}`,
      detail: `GPIO line ${line}: ${from} → ${to} (${to > from ? 'Rising Edge' : 'Falling Edge'})`,
    })
  })
  if (edges.length === 0) {
    gpioLevels(transaction).slice(0, MAX_GPIO_LEVEL_LANES).forEach((level, line) => {
      const pin = lane(line, level)
      if (level === -1) {
        b.packet(pin, `line-${line}`, start, end, {
          type: 'error',
          label: 'FAILED',
          detail: `GPIO exchange failed: ${transaction.errorCode ?? 'error'}; line levels not reported`,
        })
        return
      }
      b.set(pin, level)
      b.packet(pin, `line-${line}`, start, end, {
        type: 'edge',
        label: level ? 'HIGH' : 'LOW',
        detail: `GPIO line ${line} is ${level ? 'HIGH' : 'LOW'}`,
      })
    })
  }
  b.now = end
}

/** Signals of one transaction, or null for a bus without signal lines. */
export function synthesizeTransaction(
  transaction: LiveTransaction,
  bus: string,
  { startNs = 0, i2cAddress }: SignalOptions = {},
): TransactionSignals | null {
  const builder = new SignalBuilder(transaction, bus, startNs)
  if (bus === 'spi') spi(builder, transaction)
  else if (bus === 'i2c') i2c(builder, transaction, i2cAddress)
  else if (bus === 'uart') uart(builder, transaction)
  else if (bus === 'can') can(builder, transaction)
  else if (bus === 'gpio') gpio(builder, transaction)
  else return null
  return { lanes: builder.lanes, packets: builder.packets, startNs, endNs: builder.now }
}

/** I2C address per device. A device bound to several addresses is left out. */
export function i2cAddresses(adapters: Adapter[] = []): Map<string, number> {
  const found = new Map<string, Set<number>>()
  for (const adapter of adapters) {
    if (adapter.bus_type !== 'i2c') continue
    for (const { device_id: deviceId, endpoint } of adapter.bindings) {
      found.set(deviceId, (found.get(deviceId) ?? new Set()).add(endpoint))
    }
  }
  return new Map([...found].flatMap(([deviceId, [address, ...others]]) => others.length === 0 ? [[deviceId, address] as const] : []))
}
