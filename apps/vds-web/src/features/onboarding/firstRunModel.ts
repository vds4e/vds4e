import type { Adapter, AdapterBinding, BusTelemetry, Device } from '../../types/api'
import type { EventConnectionStatus } from '../../types/events'
import { deviceLabels } from '../../utils/deviceLabels'
import type { LiveTransaction } from '../transactions/transactionModel'

export type ChecklistStepId = 'server' | 'device' | 'adapter' | 'transaction'
export type ChecklistStepStatus = 'done' | 'pending' | 'error' | 'unknown'

export interface ChecklistStepAction {
  label: string
  to: string
}

export interface ChecklistStep {
  id: ChecklistStepId
  title: string
  status: ChecklistStepStatus
  statusLabel: string
  summary: string
  detail?: string
  command?: string
  action?: ChecklistStepAction
}

export interface AdapterOverviewItem {
  id: string
  name: string
  busType: string
  driver: string
  state: Adapter['state']
  readiness: Adapter['readiness']
  waiting?: boolean
  bindingCount: number
  devicePath?: string
  prerequisiteNote?: string
}

export interface ExampleTarget {
  key: string
  adapterId: string
  adapterName: string
  busType: string
  deviceId: string
  deviceLabel: string
  devicePath: string
  command: string
  guidePath: string
  note?: string
}

export interface FirstRunInputs {
  health: {
    status: 'pending' | 'ok' | 'error' | 'unknown'
    rawStatus?: string
  }
  connectionStatus: EventConnectionStatus
  devices: {
    status: 'pending' | 'ready' | 'error'
    items?: Device[]
  }
  adapters: {
    status: 'pending' | 'ready' | 'error'
    items?: Adapter[]
  }
  telemetry: {
    status: 'pending' | 'ready' | 'error'
    buses?: BusTelemetry[]
  }
  transactions: LiveTransaction[]
  scenariosCount?: number
}

export interface FirstRunSummary {
  steps: ChecklistStep[]
  completedCount: number
  totalCount: number
  allComplete: boolean
  adapters: AdapterOverviewItem[]
  loadableAdapters: Adapter[]
  missingPrerequisites: string[]
  prerequisitesKnown: boolean
  exampleTargets: ExampleTarget[]
  fallbackExampleCommand: string
  observedTransactions: number
  hasScenarios: boolean
}

const FALLBACK_EXAMPLE_COMMAND = './examples/run_all.sh'

function isErrorDevice(device: Device): boolean {
  return /error|fault/i.test(device.state ?? '')
}

/** True when an adapter snapshot reports a concrete Linux node rather than a wildcard placeholder. */
export function isConcreteDevicePath(path: string | null | undefined): path is string {
  if (!path) return false
  const trimmed = path.trim()
  if (!trimmed) return false
  if (trimmed.includes('*')) return false
  if (/(?:gpiochipX|pts\/X|after load)$/i.test(trimmed)) return false
  return true
}

function resolvedBindingPath(adapter: Adapter, binding: AdapterBinding): string | undefined {
  const bus = adapter.bus_type.toLowerCase()
  const candidate = bus === 'gpio' || bus === 'uart' || bus === 'ethernet'
    ? (adapter.device_path ?? binding.device_path)
    : binding.device_path
  return isConcreteDevicePath(candidate) ? candidate.trim() : undefined
}

function adapterPrerequisiteNote(adapter: Adapter): string | undefined {
  if (adapter.state === 'error') return adapter.error ? `error: ${adapter.error}` : 'adapter error'
  if (adapter.state === 'loaded') return undefined
  if (adapter.readiness === 'unavailable') return `${adapter.driver} unavailable`
  if (adapter.readiness === 'authorization_required') return `${adapter.driver} needs permission`
  return undefined
}

function buildAdapterOverview(adapters: Adapter[]): AdapterOverviewItem[] {
  return adapters.map((adapter) => {
    const firstConcrete = adapter.bindings
      .map((binding) => resolvedBindingPath(adapter, binding))
      .find((path): path is string => Boolean(path))
    const directPath = isConcreteDevicePath(adapter.device_path) ? adapter.device_path.trim() : undefined
    return {
      id: adapter.id,
      name: adapter.name,
      busType: adapter.bus_type,
      driver: adapter.driver,
      state: adapter.state,
      readiness: adapter.readiness,
      waiting: adapter.restore_pending,
      bindingCount: adapter.bindings.length,
      devicePath: firstConcrete ?? directPath,
      prerequisiteNote: adapterPrerequisiteNote(adapter),
    }
  })
}

function collectMissingPrerequisites(adapters: Adapter[]): string[] {
  const notes: string[] = []
  const unavailableDrivers = [...new Set(adapters
    .filter((adapter) => adapter.state !== 'loaded' && adapter.readiness === 'unavailable')
    .map((adapter) => adapter.driver))].sort()
  if (unavailableDrivers.length > 0) {
    notes.push(`Driver unavailable: ${unavailableDrivers.join(', ')}`)
  }
  const authDrivers = [...new Set(adapters
    .filter((adapter) => adapter.state !== 'loaded' && adapter.readiness === 'authorization_required')
    .map((adapter) => adapter.driver))].sort()
  if (authDrivers.length > 0) {
    notes.push(`Permission required: ${authDrivers.join(', ')}`)
  }
  for (const adapter of adapters) {
    if (adapter.state === 'error') {
      notes.push(`${adapter.name}: ${adapter.error ?? 'error'}`)
    }
  }
  return notes
}

/**
 * Builds runnable example commands grounded strictly in files under `examples/`
 * and `docs/guides/*`, targeting the concrete Linux device nodes reported by
 * currently loaded adapters.
 */
export function buildExampleTargets(adapters: Adapter[] | undefined, devices: Device[] | undefined): ExampleTarget[] {
  if (!adapters?.length) return []
  const deviceById = new Map((devices ?? []).map((device) => [device.id, device]))
  const labels = deviceLabels(devices)
  const targets: ExampleTarget[] = []

  for (const adapter of adapters) {
    if (adapter.state !== 'loaded' || adapter.bindings.length === 0) continue
    const bus = adapter.bus_type.toLowerCase()
    const sorted = [...adapter.bindings].sort((left, right) => left.endpoint - right.endpoint)
    for (const binding of sorted) {
      const path = resolvedBindingPath(adapter, binding)
      if (!path) continue
      const device = deviceById.get(binding.device_id)
      const deviceLabel = labels.get(binding.device_id) ?? binding.device_id
      // The package tells what the device is; its instance ID is free text.
      const fingerprint = device?.package_id ?? binding.device_id

      let command: string
      let guidePath: string
      let note: string | undefined

      if (bus === 'spi') {
        command = `make -C examples/micron-mt25ql256-embedded && ./examples/micron-mt25ql256-embedded/mt25ql256_tool -d ${path} id`
        guidePath = 'docs/guides/spi.md'
        if (!/mt25q/i.test(fingerprint)) {
          note = 'Built for micron-mt25ql256aba8esf-0sit; see docs/guides/spi.md for generic-spidev or spidev_test.'
        }
      } else if (bus === 'i2c') {
        const addrHex = `0x${binding.endpoint.toString(16).padStart(2, '0')}`
        guidePath = 'docs/guides/i2c.md'
        if (/at24c/i.test(fingerprint)) {
          const modelFlag = /at24c128/i.test(fingerprint) ? ' -m 128' : ''
          command = `make -C examples/atmel-at24c256-embedded && ./examples/atmel-at24c256-embedded/at24c256_tool -d ${path} -a ${addrHex}${modelFlag} info`
        } else if (/bme280/i.test(fingerprint)) {
          command = `make -C examples/bosch-bme280-embedded && ./examples/bosch-bme280-embedded/bme280_read ${path} ${addrHex}`
        } else {
          command = `i2cdetect -y ${adapter.bus_number}`
          note = `Scans ${path} (endpoint ${addrHex}) with i2c-tools; add sudo if permissions deny access.`
        }
      } else if (bus === 'gpio') {
        command = `make -C examples/generic-gpio-embedded && ./examples/generic-gpio-embedded/gpio_tool -c ${path} get 16`
        guidePath = 'docs/guides/gpio.md'
        note = `Reads line 16 on ${path} (needs libgpiod-dev; see docs/guides/gpio.md for gpiodetect/gpioget).`
      } else if (bus === 'uart') {
        command = `make -C examples/generic-uart-embedded && ./examples/generic-uart-embedded/uart_ping ${path}`
        guidePath = 'docs/guides/uart.md'
      } else if (bus === 'ethernet') {
        command = `sudo ip address add 192.0.2.1/24 dev ${path} && sudo ip link set ${path} up && ping -I ${path} -c 3 192.0.2.2`
        guidePath = 'docs/guides/ethernet.md'
      } else {
        command = FALLBACK_EXAMPLE_COMMAND
        guidePath = 'docs/guides/getting-started.md'
        note = `No dedicated example for ${bus}; reported node is ${path}.`
      }

      targets.push({
        key: `${adapter.id}:${binding.device_id}`,
        adapterId: adapter.id,
        adapterName: adapter.name,
        busType: bus,
        deviceId: binding.device_id,
        deviceLabel,
        devicePath: path,
        command,
        guidePath,
        note,
      })
    }
  }

  return targets
}

function buildServerStep(inputs: FirstRunInputs): ChecklistStep {
  if (inputs.health.status === 'ok') {
    const streamLabel = inputs.connectionStatus === 'connected'
      ? 'event stream connected'
      : inputs.connectionStatus === 'disconnected'
        ? 'event stream disconnected'
        : `event stream ${inputs.connectionStatus}`
    return {
      id: 'server',
      title: 'Server reachable',
      status: 'done',
      statusLabel: 'Done',
      summary: `Server online · ${streamLabel}`,
    }
  }
  if (inputs.health.status === 'error') {
    return {
      id: 'server',
      title: 'Server reachable',
      status: 'error',
      statusLabel: 'Unreachable',
      summary: 'Server is not responding',
      detail: 'Start the local workspace from the repository root (or run ./dev.sh).',
      command: './run.sh',
    }
  }
  return {
    id: 'server',
    title: 'Server reachable',
    status: 'unknown',
    statusLabel: 'Unknown',
    summary: inputs.health.rawStatus ? `Server status: ${inputs.health.rawStatus}` : 'Server status unknown',
  }
}

function buildDeviceStep(inputs: FirstRunInputs): ChecklistStep {
  if (inputs.devices.status !== 'ready' || !inputs.devices.items) {
    return {
      id: 'device',
      title: 'Device active',
      status: 'unknown',
      statusLabel: 'Unknown',
      summary: 'Active devices unknown',
      detail: inputs.devices.status === 'error' ? 'Control API did not return /devices.' : undefined,
    }
  }

  const devices = inputs.devices.items
  if (devices.length === 0) {
    return {
      id: 'device',
      title: 'Device active',
      status: 'pending',
      statusLabel: 'Pending',
      summary: 'No virtual devices active',
      detail: 'Add a device from a bundled package to begin.',
      action: { label: 'Add device', to: '/devices?add=1' },
    }
  }

  const labels = deviceLabels(devices)
  const active = devices.filter((device) => !isErrorDevice(device))
  const errored = devices.filter(isErrorDevice)

  if (active.length === 0) {
    return {
      id: 'device',
      title: 'Device active',
      status: 'error',
      statusLabel: 'Blocked',
      summary: `${errored.length} device${errored.length === 1 ? '' : 's'} in error state`,
      detail: errored.map((device) => labels.get(device.id)).join(', '),
      action: { label: 'Inspect devices', to: '/devices' },
    }
  }

  const previewNames = active.slice(0, 3).map((device) => labels.get(device.id)).join(', ')
  const overflow = active.length > 3 ? ` +${active.length - 3} more` : ''
  let detail: string | undefined
  if (errored.length > 0) {
    detail = `${errored.length} in error state`
  } else if (inputs.adapters.status === 'ready' && inputs.adapters.items) {
    const boundIds = new Set(inputs.adapters.items.flatMap((adapter) => adapter.bindings.map((binding) => binding.device_id)))
    const unboundCount = active.filter((device) => !boundIds.has(device.id)).length
    if (unboundCount > 0) {
      detail = `${unboundCount} without an adapter`
    }
  }

  return {
    id: 'device',
    title: 'Device active',
    status: 'done',
    statusLabel: 'Done',
    summary: `${active.length} active: ${previewNames}${overflow}`,
    detail,
    action: { label: 'Devices', to: '/devices' },
  }
}

function buildAdapterStep(
  inputs: FirstRunInputs,
  missingPrerequisites: string[],
  loadableAdapters: Adapter[],
): ChecklistStep {
  if (inputs.adapters.status !== 'ready' || !inputs.adapters.items) {
    return {
      id: 'adapter',
      title: 'Adapter running',
      status: 'unknown',
      statusLabel: 'Unknown',
      summary: 'Adapter status unknown',
      detail: inputs.adapters.status === 'error' ? 'Control API did not return /adapters.' : undefined,
    }
  }

  const adapters = inputs.adapters.items
  if (adapters.length === 0) {
    return {
      id: 'adapter',
      title: 'Adapter running',
      status: 'pending',
      statusLabel: 'Pending',
      summary: 'No adapters configured',
      detail: 'Choose an adapter to connect a device to Linux.',
      action: { label: 'New adapter', to: '/adapters?new=1' },
    }
  }

  const loaded = adapters.filter((adapter) => adapter.state === 'loaded')
  const readyUnloaded = adapters.filter((adapter) => !adapter.restore_pending && adapter.state === 'unloaded' && adapter.readiness === 'ready')
  const authRequired = adapters.filter((adapter) => adapter.state !== 'loaded' && adapter.readiness === 'authorization_required')
  const unavailable = adapters.filter((adapter) => adapter.state !== 'loaded' && adapter.readiness === 'unavailable')
  const errored = adapters.filter((adapter) => adapter.state === 'error')

  if (loaded.length > 0) {
    const exposedBindings = loaded.reduce((total, adapter) => total + adapter.bindings.length, 0)
    const suffix = exposedBindings > 0
      ? `${exposedBindings} device node${exposedBindings === 1 ? '' : 's'} exposed`
      : 'no device attached'
    const detail = missingPrerequisites.length > 0
      ? missingPrerequisites.join(' · ')
      : readyUnloaded.length > 0
        ? `${readyUnloaded.length} more ready to start`
        : undefined
    return {
      id: 'adapter',
      title: 'Adapter running',
      status: 'done',
      statusLabel: 'Done',
      summary: `${loaded.length} of ${adapters.length} running · ${suffix}`,
      detail,
      action: { label: 'Adapters', to: '/adapters' },
    }
  }

  const waiting = adapters.filter((adapter) => adapter.restore_pending).length
  const parts = [`0 of ${adapters.length} running`]
  if (waiting) parts.push(`${waiting} waiting to start`)
  if (readyUnloaded.length > 0) parts.push(`${readyUnloaded.length} ready`)
  if (authRequired.length > 0) parts.push(`${authRequired.length} needs permission`)
  if (unavailable.length > 0) parts.push(`${unavailable.length} unavailable`)
  if (errored.length > 0) parts.push(`${errored.length} error`)

  const blocked = errored.length > 0 || unavailable.length === adapters.length
  const detail = missingPrerequisites.length > 0
    ? missingPrerequisites.join(' · ')
    : loadableAdapters.length > 0
      ? 'Start the adapter to connect to Linux.'
      : readyUnloaded.length > 0
        ? 'Connect a device before starting the adapter.'
        : undefined

  return {
    id: 'adapter',
    title: 'Adapter running',
    status: blocked ? 'error' : 'pending',
    statusLabel: blocked ? 'Blocked' : 'Pending',
    summary: parts.join(' · '),
    detail,
    action: { label: 'Adapters', to: '/adapters' },
  }
}

function buildTransactionStep(
  inputs: FirstRunInputs,
  observedTransactions: number,
  exampleTargets: ExampleTarget[],
  hasScenarios: boolean,
): ChecklistStep {
  if (observedTransactions > 0) {
    return {
      id: 'transaction',
      title: 'First transaction',
      status: 'done',
      statusLabel: 'Done',
      summary: `${observedTransactions} transaction${observedTransactions === 1 ? '' : 's'} observed`,
      detail: inputs.transactions.length > 0
        ? 'Live entries appear in Recent transactions below.'
        : 'Reported by bus telemetry; new live traffic appears below.',
      action: { label: 'Transactions', to: '/transactions' },
    }
  }

  if (inputs.health.status === 'error' || (inputs.telemetry.status === 'error' && inputs.connectionStatus !== 'connected')) {
    return {
      id: 'transaction',
      title: 'First transaction',
      status: 'unknown',
      statusLabel: 'Unknown',
      summary: 'Transactions unknown',
      detail: 'Reconnect to the control API or event stream to observe traffic.',
    }
  }

  const detail = exampleTargets.length > 0
    ? 'Try the command below or run a scenario.'
    : hasScenarios
      ? 'Start an adapter for Linux access or run a scenario.'
      : 'Connect a device, start the adapter and try the command below.'

  return {
    id: 'transaction',
    title: 'First transaction',
    status: 'pending',
    statusLabel: 'Pending',
    summary: 'No transactions observed yet',
    detail,
    action: { label: 'Transactions', to: '/transactions' },
  }
}

/** Pure derivation of the first-run onboarding state from live API snapshots. */
export function buildFirstRunSummary(inputs: FirstRunInputs): FirstRunSummary {
  const adapterItems = inputs.adapters.status === 'ready' ? (inputs.adapters.items ?? []) : []
  const deviceItems = inputs.devices.status === 'ready' ? (inputs.devices.items ?? []) : []
  const prerequisitesKnown = inputs.adapters.status === 'ready' && adapterItems.length > 0
  const missingPrerequisites = prerequisitesKnown ? collectMissingPrerequisites(adapterItems) : []
  const loadableAdapters = adapterItems.filter(
    (adapter) => !adapter.restore_pending && adapter.state === 'unloaded' && adapter.readiness === 'ready' && adapter.bindings.length > 0,
  )
  const exampleTargets = buildExampleTargets(adapterItems, deviceItems)
  const telemetryCount = (inputs.telemetry.buses ?? []).reduce((total, bus) => total + bus.transactions_total, 0)
  const observedTransactions = Math.max(inputs.transactions.length, telemetryCount)
  const hasScenarios = (inputs.scenariosCount ?? 0) > 0

  const steps: ChecklistStep[] = [
    buildServerStep(inputs),
    buildDeviceStep(inputs),
    buildAdapterStep(inputs, missingPrerequisites, loadableAdapters),
    buildTransactionStep(inputs, observedTransactions, exampleTargets, hasScenarios),
  ]

  const completedCount = steps.filter((step) => step.status === 'done').length
  return {
    steps,
    completedCount,
    totalCount: steps.length,
    allComplete: completedCount === steps.length,
    adapters: buildAdapterOverview(adapterItems),
    loadableAdapters,
    missingPrerequisites,
    prerequisitesKnown,
    exampleTargets,
    fallbackExampleCommand: FALLBACK_EXAMPLE_COMMAND,
    observedTransactions,
    hasScenarios,
  }
}
