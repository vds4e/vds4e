import { describe, expect, it } from 'vitest'

import { testDevice } from '../../test/fixtures'
import type { Adapter, BusTelemetry, Device } from '../../types/api'
import type { LiveTransaction } from '../transactions/transactionModel'
import {
  buildExampleTargets,
  buildFirstRunSummary,
  isConcreteDevicePath,
  type FirstRunInputs,
} from './firstRunModel'

const spiAdapter = (overrides: Partial<Adapter> = {}): Adapter => ({
  id: 'spi0',
  name: 'SPI 0',
  bus_type: 'spi',
  driver: 'cuse',
  state: 'loaded',
  readiness: 'ready',
  bus_number: 0,
  device_path: '/dev/spidev0.*',
  bindings: [{ device_id: 'micron-mt25ql256aba8esf-0sit', endpoint: 0, device_path: '/dev/spidev0.0' }],
  daemon_pids: [101],
  ...overrides,
})

const flashDevice = testDevice({ id: 'micron-mt25ql256aba8esf-0sit', name: 'Micron MT25QL256' })

const tx = (id = 1): LiveTransaction => ({
  id: `flash:${id}`,
  transactionId: id,
  deviceId: flashDevice.id,
  busType: 'spi',
  request: [0x9f],
  response: [0x20, 0xba, 0x19],
  status: 'success',
  completedWallNs: 1_000_000,
})

const baseInputs = (overrides: Partial<FirstRunInputs> = {}): FirstRunInputs => ({
  health: { status: 'ok' },
  connectionStatus: 'connected',
  devices: { status: 'ready', items: [flashDevice] },
  adapters: { status: 'ready', items: [spiAdapter()] },
  telemetry: { status: 'ready', buses: [] },
  transactions: [tx()],
  scenariosCount: 1,
  ...overrides,
})

describe('first-run summary', () => {
  it('marks all 4 steps complete when server, device, adapter, and a transaction are live', () => {
    const summary = buildFirstRunSummary(baseInputs())
    expect(summary.allComplete).toBe(true)
    expect(summary.completedCount).toBe(4)
    expect(summary.steps.map((step) => [step.id, step.status])).toEqual([
      ['server', 'done'],
      ['device', 'done'],
      ['adapter', 'done'],
      ['transaction', 'done'],
    ])
    expect(summary.missingPrerequisites).toEqual([])
    expect(summary.prerequisitesKnown).toBe(true)
  })

  it('keeps unknown states as unknown when API data has not loaded or failed', () => {
    const pending = buildFirstRunSummary({
      health: { status: 'pending' },
      connectionStatus: 'connecting',
      devices: { status: 'pending' },
      adapters: { status: 'pending' },
      telemetry: { status: 'pending' },
      transactions: [],
    })
    expect(pending.allComplete).toBe(false)
    expect(pending.prerequisitesKnown).toBe(false)
    expect(pending.steps.find((step) => step.id === 'server')?.status).toBe('unknown')
    expect(pending.steps.find((step) => step.id === 'device')?.summary).toMatch(/unknown/i)
    expect(pending.steps.find((step) => step.id === 'adapter')?.summary).toMatch(/unknown/i)

    const unreachable = buildFirstRunSummary({
      health: { status: 'error' },
      connectionStatus: 'disconnected',
      devices: { status: 'error' },
      adapters: { status: 'error' },
      telemetry: { status: 'error' },
      transactions: [],
    })
    const serverStep = unreachable.steps.find((step) => step.id === 'server')
    expect(serverStep?.status).toBe('error')
    expect(serverStep?.command).toBe('./run.sh')
    expect(unreachable.steps.find((step) => step.id === 'transaction')?.status).toBe('unknown')
  })

  it('reports prerequisites as unknown when no adapters are configured', () => {
    const summary = buildFirstRunSummary(baseInputs({
      adapters: { status: 'ready', items: [] },
      transactions: [],
    }))
    expect(summary.prerequisitesKnown).toBe(false)
    expect(summary.missingPrerequisites).toEqual([])
    const adapterStep = summary.steps.find((step) => step.id === 'adapter')
    expect(adapterStep?.status).toBe('pending')
    expect(adapterStep?.summary).toContain('No adapters configured')
    expect(adapterStep?.action?.to).toBe('/adapters?new=1')
  })

  it('surfaces missing prerequisites and loadable adapters strictly from adapter snapshots', () => {
    const unavailable = spiAdapter({ id: 'spi0', state: 'unloaded', readiness: 'unavailable' })
    const auth = spiAdapter({
      id: 'gpio0',
      name: 'GPIO 0',
      bus_type: 'gpio',
      driver: 'gpio-sim',
      state: 'unloaded',
      readiness: 'authorization_required',
      device_path: null,
      bindings: [{ device_id: 'bank', endpoint: 0, device_path: '/dev/gpiochipX' }],
    })
    const ready = spiAdapter({
      id: 'i2c0',
      name: 'I2C 0',
      bus_type: 'i2c',
      driver: 'cuse',
      state: 'unloaded',
      readiness: 'ready',
      device_path: '/dev/i2c-0',
      bindings: [{ device_id: 'eeprom', endpoint: 0x50, device_path: '/dev/i2c-0' }],
    })
    const summary = buildFirstRunSummary(baseInputs({
      adapters: { status: 'ready', items: [unavailable, auth, ready] },
      transactions: [],
    }))
    expect(summary.missingPrerequisites).toEqual([
      'Driver unavailable: cuse',
      'Permission required: gpio-sim',
    ])
    expect(summary.loadableAdapters.map((adapter) => adapter.id)).toEqual(['i2c0'])
    const adapterStep = summary.steps.find((step) => step.id === 'adapter')
    expect(adapterStep?.status).toBe('pending')
    expect(adapterStep?.summary).toBe('0 of 3 running · 1 ready · 1 needs permission · 1 unavailable')
  })

  it('counts transactions reported by bus telemetry even before new WebSocket traffic arrives', () => {
    const buses: BusTelemetry[] = [{
      device_id: flashDevice.id,
      bus_type: 'spi',
      health: 'healthy',
      transactions_total: 4,
      in_flight: 0,
      throughput: { tx_bytes_per_second: 0, rx_bytes_per_second: 0 },
      latency: { wall_avg_us: 10, wall_p95_us: 12, wall_max_us: 20, virtual_avg_ns: 100, virtual_p95_ns: 120, virtual_max_ns: 200 },
      errors: { count: 0, rate: 0 },
      retries: { count: 0 },
    }]
    const summary = buildFirstRunSummary(baseInputs({
      telemetry: { status: 'ready', buses },
      transactions: [],
    }))
    expect(summary.observedTransactions).toBe(4)
    expect(summary.allComplete).toBe(true)
    expect(summary.steps.find((step) => step.id === 'transaction')?.summary).toBe('4 transactions observed')
  })

  it('flags devices in error state when no active device is available', () => {
    const summary = buildFirstRunSummary(baseInputs({
      devices: { status: 'ready', items: [testDevice({ id: 'broken', bus: 'spi', state: 'error' })] },
      transactions: [],
    }))
    const deviceStep = summary.steps.find((step) => step.id === 'device')
    expect(deviceStep?.status).toBe('error')
    expect(deviceStep?.summary).toBe('1 device in error state')
  })
})

describe('example command targets', () => {
  it('filters out wildcard or placeholder device paths', () => {
    expect(isConcreteDevicePath('/dev/spidev0.0')).toBe(true)
    expect(isConcreteDevicePath('/dev/gpiochip2')).toBe(true)
    expect(isConcreteDevicePath('/dev/pts/7')).toBe(true)
    expect(isConcreteDevicePath('vds0')).toBe(true)
    expect(isConcreteDevicePath('/dev/spidev0.*')).toBe(false)
    expect(isConcreteDevicePath('/dev/gpiochipX')).toBe(false)
    expect(isConcreteDevicePath('/dev/pts/X')).toBe(false)
    expect(isConcreteDevicePath(null)).toBe(false)
  })

  it('builds real repo commands using reported device nodes for every supported bus', () => {
    const adapters: Adapter[] = [
      spiAdapter({ bindings: [{ device_id: 'micron-mt25ql256aba8esf-0sit', endpoint: 1, device_path: '/dev/spidev0.1' }] }),
      {
        id: 'i2c0',
        name: 'I2C 0',
        bus_type: 'i2c',
        driver: 'cuse',
        state: 'loaded',
        readiness: 'ready',
        bus_number: 2,
        device_path: '/dev/i2c-2',
        bindings: [
          { device_id: 'atmel-at24c256', endpoint: 0x50, device_path: '/dev/i2c-2' },
          { device_id: 'bosch-bme280', endpoint: 0x76, device_path: '/dev/i2c-2' },
          { device_id: 'generic-i2c-register', endpoint: 0x52, device_path: '/dev/i2c-2' },
        ],
        daemon_pids: [102],
      },
      {
        id: 'gpio0',
        name: 'GPIO 0',
        bus_type: 'gpio',
        driver: 'gpio-sim',
        state: 'loaded',
        readiness: 'ready',
        bus_number: 0,
        device_path: '/dev/gpiochip3',
        bindings: [{ device_id: 'generic-gpio-bank-32', endpoint: 0, device_path: '/dev/gpiochipX' }],
        daemon_pids: [103],
      },
      {
        id: 'uart0',
        name: 'UART 0',
        bus_type: 'uart',
        driver: 'pty',
        state: 'loaded',
        readiness: 'ready',
        bus_number: 0,
        device_path: '/dev/pts/9',
        bindings: [{ device_id: 'generic-uart-responder', endpoint: 0, device_path: '/dev/pts/X' }],
        daemon_pids: [104],
      },
      {
        id: 'eth0',
        name: 'Ethernet 0',
        bus_type: 'ethernet',
        driver: 'tap',
        state: 'loaded',
        readiness: 'ready',
        bus_number: 0,
        device_path: 'vds0',
        bindings: [{ device_id: 'ethernet-icmp-host', endpoint: 0, device_path: 'vds0' }],
        daemon_pids: [105],
      },
      spiAdapter({ id: 'spi1', state: 'unloaded', bindings: [{ device_id: 'unloaded-dev', endpoint: 0, device_path: '/dev/spidev1.0' }] }),
    ]
    const devices: Device[] = [
      flashDevice,
      testDevice({ id: 'atmel-at24c256', bus: 'i2c', state: null, name: 'Atmel AT24C256', model: 'at24c-eeprom' }),
      testDevice({ id: 'generic-i2c-register', bus: 'i2c', state: null, name: 'Generic I2C Register', model: 'generic-i2c-register' }),
      testDevice({ id: 'generic-gpio-bank-32', bus: 'gpio', state: null, name: 'Generic GPIO Bank' }),
      testDevice({ id: 'generic-uart-responder', bus: 'uart', state: null, name: 'Generic UART Responder' }),
      testDevice({ id: 'ethernet-icmp-host', bus: 'ethernet', state: null, name: 'Virtual Ethernet ICMP Host' }),
    ]

    const targets = buildExampleTargets(adapters, devices)
    expect(targets.map((target) => [target.busType, target.devicePath, target.command])).toEqual([
      [
        'spi',
        '/dev/spidev0.1',
        'make -C examples/micron-mt25ql256-embedded && ./examples/micron-mt25ql256-embedded/mt25ql256_tool -d /dev/spidev0.1 id',
      ],
      [
        'i2c',
        '/dev/i2c-2',
        'make -C examples/atmel-at24c256-embedded && ./examples/atmel-at24c256-embedded/at24c256_tool -d /dev/i2c-2 -a 0x50 info',
      ],
      [
        'i2c',
        '/dev/i2c-2',
        'i2cdetect -y 2',
      ],
      [
        'i2c',
        '/dev/i2c-2',
        'make -C examples/bosch-bme280-embedded && ./examples/bosch-bme280-embedded/bme280_read /dev/i2c-2 0x76',
      ],
      [
        'gpio',
        '/dev/gpiochip3',
        'make -C examples/generic-gpio-embedded && ./examples/generic-gpio-embedded/gpio_tool -c /dev/gpiochip3 get 16',
      ],
      [
        'uart',
        '/dev/pts/9',
        'make -C examples/generic-uart-embedded && ./examples/generic-uart-embedded/uart_ping /dev/pts/9',
      ],
      [
        'ethernet',
        'vds0',
        'sudo ip address add 192.0.2.1/24 dev vds0 && sudo ip link set vds0 up && ping -I vds0 -c 3 192.0.2.2',
      ],
    ])
  })

  it('never invents a device path when a loaded GPIO or UART adapter still has a placeholder path', () => {
    const targets = buildExampleTargets([
      {
        id: 'gpio0',
        name: 'GPIO 0',
        bus_type: 'gpio',
        driver: 'gpio-sim',
        state: 'loaded',
        readiness: 'ready',
        bus_number: 0,
        device_path: null,
        bindings: [{ device_id: 'generic-gpio-bank-32', endpoint: 0, device_path: '/dev/gpiochipX' }],
        daemon_pids: [10],
      },
    ], [])
    expect(targets).toEqual([])
  })
})
