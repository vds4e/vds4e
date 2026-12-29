import type { LiveTransaction } from '../transactions/transactionModel'
import { synthesizeTransaction } from './busSignals'
import type { ProtocolPacket, WaveformChannel } from './types'

/** Channel colour is the bus identity token so traces follow the active theme. */
function busColorToken(bus: string): string {
  return ['spi', 'i2c', 'gpio', 'uart', 'ethernet'].includes(bus) ? `var(--bus-${bus})` : 'var(--bus-unknown)'
}

function inferBusFromDeviceId(busType: string, deviceId: string): string {
  const b = busType.toLowerCase()
  if (b && b !== 'unknown') return b
  const id = deviceId.toLowerCase()
  if (id.includes('spi')) return 'spi'
  if (id.includes('i2c')) return 'i2c'
  if (id.includes('uart')) return 'uart'
  if (id.includes('gpio')) return 'gpio'
  if (id.includes('can')) return 'can'
  return b
}

/** Places the signals of every transaction on one virtual time axis. */
export function synthesizeWaveforms(
  transactions: LiveTransaction[],
  i2cAddresses: ReadonlyMap<string, number> = new Map(),
): {
  channels: WaveformChannel[]
  allPackets: ProtocolPacket[]
  minTimeNs: number
  maxTimeNs: number
} {
  const channelMap = new Map<string, WaveformChannel>()
  const allPackets: ProtocolPacket[] = []

  // Sort transactions chronologically
  const sorted = [...transactions].sort((a, b) => {
    const timeA = a.startedVirtualNs ?? a.completedVirtualNs ?? 0
    const timeB = b.startedVirtualNs ?? b.completedVirtualNs ?? 0
    return timeA - timeB || a.transactionId - b.transactionId
  })

  // Transactions with equal or zero timestamps follow each other
  let currentBaseTimeNs = 0
  let firstActivityNs = 0

  sorted.forEach((txn, txnIdx) => {
    let startNs = txn.startedVirtualNs ?? txn.completedVirtualNs ?? 0
    if (startNs <= currentBaseTimeNs && txnIdx > 0) {
      startNs = currentBaseTimeNs + 2_000 // 2 µs gap between transactions
    }
    if (txnIdx === 0) firstActivityNs = startNs

    const bus = inferBusFromDeviceId(txn.busType, txn.deviceId)
    const signals = synthesizeTransaction(txn, bus, { startNs, i2cAddress: i2cAddresses.get(txn.deviceId) })
    signals?.lanes.forEach((lane) => {
      const id = `${txn.deviceId}:${lane.key}`
      let channel = channelMap.get(id)
      if (!channel) {
        channel = {
          id,
          name: lane.name,
          bus,
          deviceId: txn.deviceId,
          pinType: lane.pinType,
          color: busColorToken(bus),
          visible: true,
          samples: [{ timeNs: 0, value: lane.idle }],
          packets: [],
        }
        channelMap.set(id, channel)
      }
      for (const sample of lane.samples) {
        const last = channel.samples.at(-1)
        if (last?.value !== sample.value || last.timeNs !== sample.timeNs) channel.samples.push(sample)
      }
      channel.packets.push(...lane.packets)
    })
    if (signals) allPackets.push(...signals.packets)
    currentBaseTimeNs = Math.max(currentBaseTimeNs, signals?.endNs ?? startNs)
  })

  // Ensure all channels have samples ending at max time
  const channels = Array.from(channelMap.values())
  const maxTimeNs = Math.max(currentBaseTimeNs, 5_000)
  // Start the capture window shortly before the first activity (not at t=0)
  // so a capture taken late in a session is not a sliver at the right edge.
  const leadInNs = Math.max(2_000, (maxTimeNs - firstActivityNs) * 0.05)
  const minTimeNs = Math.max(0, Math.min(firstActivityNs - leadInNs, maxTimeNs - 5_000))

  channels.forEach((channel) => {
    const lastSample = channel.samples.at(-1)
    if (lastSample && lastSample.timeNs < maxTimeNs) {
      channel.samples.push({
        timeNs: maxTimeNs,
        value: lastSample.value,
      })
    }
  })

  return {
    channels,
    allPackets,
    minTimeNs,
    maxTimeNs,
  }
}
