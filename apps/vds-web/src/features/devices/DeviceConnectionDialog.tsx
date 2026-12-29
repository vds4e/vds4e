import { Cable, CircleCheck } from 'lucide-react'
import { useState } from 'react'
import { Link } from 'react-router-dom'

import { useAdapters, useAttachAdapterDevice, useCreateAdapter, useLoadAdapter } from '../../api/queries'
import { CopyButton } from '../../components/CopyButton'
import { Dialog } from '../../components/Dialog'
import type { Adapter, Device } from '../../types/api'
import { adapterAccessHint, missingKernelModule } from '../../utils/adapterAccess'
import { adapterBuses, adapterBusSpecs, bindingEndpointLabel, bindingNodePath, busLabel, parseEndpoint, suggestAdapter } from '../adapters/adapterModel'
import { isConcreteDevicePath } from '../onboarding/firstRunModel'
import { SetupSteps } from './SetupSteps'

function suggestEndpoint(device: Device, adapter?: Adapter) {
  const taken = new Set(adapter?.bindings.map((binding) => binding.endpoint))
  if (device.bus.toLowerCase() === 'i2c') {
    const start = device.package_id === 'bosch-bme280' ? 0x76 : 0x50
    for (let n = 0; n < 112; n++) {
      const address = 8 + ((start - 8 + n) % 112)
      if (!taken.has(address)) return `0x${address.toString(16).padStart(2, '0')}`
    }
    return ''
  }
  let cs = 0
  while (taken.has(cs)) cs++
  return String(cs)
}

function Command({ command }: { command: string }) {
  return <div className="dv-add-row dv-add-command"><code>{command}</code><CopyButton text={command} /></div>
}

/** Keep the created device and any completed setup steps when a later host operation fails. */
export function DeviceConnectionDialog({ device, existing = false, onView }: { device: Device; existing?: boolean; onView: () => void }) {
  const adapters = useAdapters()
  const create = useCreateAdapter()
  const attach = useAttachAdapterDevice()
  const start = useLoadAdapter()
  const [adapterId, setAdapterId] = useState('')
  const [rawEndpoint, setRawEndpoint] = useState<string>()
  const [lines, setLines] = useState(32)
  const bus = adapterBuses.find((type) => type === device.bus.toLowerCase())
  const all = adapters.data ?? []
  const hasEndpoint = bus === 'spi' || bus === 'i2c'
  const compatible = all.filter((item) => item.bus_type === bus && item.state === 'unloaded' && !item.restore_pending && (hasEndpoint || !item.bindings.length))
  const bound = all.find((item) => item.bindings.some((binding) => binding.device_id === device.id))
  const adapter = bound ?? compatible.find((item) => item.id === adapterId)
  const binding = bound?.bindings.find((item) => item.device_id === device.id)
  const path = bound && binding && bound.state === 'loaded' && !adapters.isError ? bindingNodePath(bound, binding) : undefined
  const ready = isConcreteDevicePath(path)
  const suggestion = bus && suggestAdapter(bus, all)
  const value = rawEndpoint ?? suggestEndpoint(device, adapter)
  const endpoint = binding?.endpoint ?? (hasEndpoint ? parseEndpoint(bus, value) : 0)
  const conflict = adapter?.bindings.some((item) => item.endpoint === endpoint)
  const invalid = endpoint === null || endpoint > 65535 || Boolean(conflict)
  const busy = create.isPending || attach.isPending || start.isPending
  const unavailable = adapter?.readiness === 'unavailable'
  const pending = bound && (bound.restore_pending || (bound.state !== 'unloaded' && bound.state !== 'error'))
  const disabled = busy || adapters.isPending || adapters.isError || unavailable || pending || (!bound && (invalid || (!!adapterId && !adapter)))
  const error = create.error ?? attach.error ?? start.error
  const module = adapter && missingKernelModule(adapter)

  const connect = async () => {
    if (!suggestion || !bus || disabled || endpoint === null) return
    const id = adapter?.id ?? suggestion.id
    start.reset()
    try {
      if (!adapter) {
        await create.mutateAsync({
          id, name: suggestion.name, bus_type: bus,
          ...(bus === 'gpio' ? { line_count: lines } : { bus_number: suggestion.busNumber }),
          max_frequency_hz: adapterBusSpecs[bus].defaultMaxFrequencyHz,
        })
        setAdapterId(id)
      }
      if (!bound) {
        await attach.mutateAsync({ adapterId: id, device_id: device.id, endpoint })
      }
      await start.mutateAsync(id)
    } catch {
      // The failed mutation exposes its own error. Each operation refreshes the adapter list.
    }
  }

  const chipId = ready && bus === 'i2c' && device.package_id === 'bosch-bme280' && bound && binding && binding.endpoint >= 8 && binding.endpoint <= 0x77
    ? `i2cget -y ${bound.bus_number} 0x${binding.endpoint.toString(16)} 0xD0` : undefined

  return (
    <Dialog
      className="dv-add-dialog"
      closeDisabled={busy}
      footer={(
        <>
          {ready && !busy && <Link className="button" replace={!existing} to={`/transactions?bus=${encodeURIComponent(device.bus)}&device=${encodeURIComponent(device.id)}`}>Monitor traffic</Link>}
          <button className={ready || !bus ? 'button button-primary' : 'button'} disabled={busy} onClick={onView} type="button">
            {ready || !bus || bound ? 'View device' : 'Connect later'}
          </button>
          {!ready && bus && (
            <button className="button button-primary" disabled={disabled} onClick={() => void connect()} type="button">
              {busy ? 'Connecting…' : bound ? 'Start adapter' : 'Connect and start'}
            </button>
          )}
        </>
      )}
      icon={ready ? <CircleCheck className="text-ok" size={16} /> : <Cable size={16} />}
      onClose={onView}
      title={existing ? 'Connect device' : 'Add Device'}
    >
      <div className="dv-add-fields">
        {!existing && <SetupSteps step={ready ? 3 : 2} />}
        <h3 role="status">{device.id} {ready ? 'is ready' : existing ? '' : 'has been created'}</h3>
        {ready && bound && binding ? (
          <>
            <dl className="kv-grid">
              <div><dt>Interface</dt><dd>{busLabel(device.bus)} · {bindingEndpointLabel(bound, binding)}</dd></div>
              <div><dt>Linux endpoint</dt><dd><code>{path}</code></dd></div>
            </dl>
            {chipId ? (
              <>
                <p>Check the chip ID in a terminal on the Linux host. Expect <code>0x60</code> with the default sensor settings.</p>
                <Command command={chipId} />
              </>
            ) : (
              <p>{bus === 'ethernet' ? 'Configure the TAP interface on the host before sending traffic.' : 'Use this path in your Linux application.'} Open Monitor traffic to inspect requests and responses.</p>
            )}
          </>
        ) : !bus ? (
          <p>This model supports simulation only. No Linux adapter is available for {busLabel(device.bus)}.</p>
        ) : adapters.isError ? (
          <p role="alert">Could not check adapters. <button className="button" onClick={() => void adapters.refetch()} type="button">Retry</button></p>
        ) : adapters.isPending ? <p role="status">Checking adapters…</p> : (
          <>
            {bound ? (
              <p>Connected to {bound.name}. {pending ? 'Waiting for a Linux endpoint…' : 'Start the adapter to use the device from Linux.'}</p>
            ) : (
              <>
                <p>Start an adapter to let Linux applications use this device. You can also keep it in the simulator and connect later.</p>
                <label className="field">
                  <span>Linux adapter</span>
                  <select aria-label="Linux adapter" disabled={busy} onChange={(event) => {
                    setAdapterId(event.target.value)
                    setRawEndpoint(undefined)
                    create.reset()
                    attach.reset()
                  }} value={adapterId}>
                    <option value="">New adapter · {suggestion?.name}</option>
                    {adapterId && !adapter && <option disabled value={adapterId}>Adapter no longer available</option>}
                    {compatible.map((item) => <option key={item.id} value={item.id}>{item.name} · {item.id}</option>)}
                  </select>
                </label>
                {hasEndpoint && (
                  <label className="field">
                    <span>{bus === 'spi' ? 'Chip select' : 'I²C address'}</span>
                    <input aria-invalid={invalid} className="mono" disabled={busy} onChange={(event) => setRawEndpoint(event.target.value)} value={value} />
                    {invalid && <small role="alert">{conflict ? 'Already in use on this adapter.' : bus === 'i2c' ? 'Enter a 7-bit address, such as 0x50.' : 'Enter a chip select from 0 to 65535.'}</small>}
                  </label>
                )}
                {bus === 'gpio' && !adapter && (
                  <label className="field">
                    <span>GPIO lines</span>
                    <select disabled={busy} onChange={(event) => setLines(Number(event.target.value))} value={lines}>
                      {[8, 16, 32].map((count) => <option key={count}>{count}</option>)}
                    </select>
                  </label>
                )}
              </>
            )}
            {!pending && adapter && adapter.bindings.some((item) => item.device_id !== device.id) && <p>Starting this adapter also exposes its other connected devices.</p>}
            {adapter && module ? (
              <>
                <p>Linux needs the {module} module. Run this on the host if prompted for permission, then retry.</p>
                <Command command={adapterAccessHint(adapter)} />
              </>
            ) : adapter && adapter.readiness !== 'ready' ? <p>{adapterAccessHint(adapter)}.</p>
              : !pending && bus !== 'uart' && <p className="dim">Linux may ask for permission when the adapter starts.</p>}
            {(error || bound?.error) && <p className="inline-alert error" role="alert">{error?.message ?? bound?.error}</p>}
            {adapter && !busy && <Link className="inline-link" replace={!existing} to={`/adapters?adapter=${encodeURIComponent(adapter.id)}`}>Open adapter settings</Link>}
          </>
        )}
      </div>
    </Dialog>
  )
}
