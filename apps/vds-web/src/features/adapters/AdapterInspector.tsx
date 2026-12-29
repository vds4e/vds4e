import { CircleAlert, Link2, LoaderCircle, Power, PowerOff, RotateCcw, Trash2, Unlink } from 'lucide-react'
import { useEffect, useRef, type ReactNode } from 'react'
import { Link } from 'react-router-dom'

import { CopyButton } from '../../components/CopyButton'
import { BusTag } from '../../components/BusTag'
import { StatusBadge } from '../../components/StatusBadge'
import type { Adapter, Device } from '../../types/api'
import {
  adapterNodePath,
  adapterStateLabel,
  adapterStateTone,
  bindingEndpointLabel,
  bindingNodePath,
  busLabel,
  expectedNodePath,
  formatFrequency,
  isPortFull,
  kernelModuleFor,
  parseEndpoint,
} from './adapterModel'
import { adapterAccessHint } from '../../utils/adapterAccess'
import { formatEndpoint } from '../../utils/endpoints'

export interface AttachDraft {
  deviceId: string
  endpoint: string
}

interface AdapterInspectorProps {
  adapter: Adapter
  availableDevices: Device[]
  attachDraft: AttachDraft
  /** Moves the focus to the connect form whenever it changes to a value above 0. */
  attachRequest: number
  busy: boolean
  errorMessage?: string
  focusedDeviceId?: string
  onAttach: (endpoint: number) => void
  onDelete: () => void
  onDetach: (deviceId: string) => void
  onDraft: (draft: AttachDraft) => void
  onLoad: () => void
  onUnload: () => void
}

/** Right-hand inspector for one host adapter: identity, runtime state, bindings and lifecycle. */
export function AdapterInspector(props: AdapterInspectorProps) {
  const { adapter, busy, errorMessage, onDelete, onLoad, onUnload } = props
  const loaded = adapter.state === 'loaded'
  const failed = adapter.state === 'error'
  const waiting = adapter.restore_pending === true
  const transitioning = adapter.state === 'loading' || adapter.state === 'unloading'
  const loadBlockedReason = adapter.bindings.length === 0
    ? 'Connect a device before starting the adapter.'
    : adapter.readiness === 'unavailable'
      ? `${adapter.driver} is unavailable on this host.`
      : undefined
  const exposed = loaded ? adapter.bindings.length : 0

  return (
    <section aria-label={`${adapter.name} adapter`} className="panel adp-inspector">
      <header className="adp-inspector-head">
        <i aria-hidden="true" className={`status-dot ${waiting ? 'warn' : adapterStateTone(adapter.state)}`} />
        <h2>{adapter.name}</h2>
        <BusTag bus={adapter.bus_type} />
        <code className="adp-inspector-id">{adapter.id}</code>
        <StatusBadge label={waiting ? 'Waiting to start' : adapterStateLabel(adapter)} status={adapter.state} tone={waiting ? 'warning' : undefined} />
        <div className="adp-inspector-actions">
          <button className="button" disabled={busy || transitioning} onClick={onDelete} type="button">
            <Trash2 aria-hidden="true" size={13} /> Delete
          </button>
          {waiting && (
            <button className="button" disabled={busy} onClick={onUnload} title="The adapter stays stopped." type="button">
              <PowerOff aria-hidden="true" size={13} /> Cancel start
            </button>
          )}
          {(loaded || failed) && (
            <button className="button button-danger" disabled={busy} onClick={onUnload} type="button">
              <PowerOff aria-hidden="true" size={13} /> Stop
            </button>
          )}
          {!loaded && !waiting && (
            <button
              className="button button-primary"
              disabled={busy || transitioning || Boolean(loadBlockedReason)}
              onClick={onLoad}
              title={loadBlockedReason}
              type="button"
            >
              {transitioning
                ? <LoaderCircle aria-hidden="true" className="spin" size={13} />
                : failed ? <RotateCcw aria-hidden="true" size={13} /> : <Power aria-hidden="true" size={13} />}
              {failed ? 'Try again' : 'Start adapter'}
            </button>
          )}
        </div>
      </header>

      <div className="adp-inspector-body">
        {errorMessage && errorMessage !== adapter.error && (
          <div className="inline-alert error" role="alert">
            <CircleAlert aria-hidden="true" size={14} />
            <span><strong>Adapter operation failed.</strong> {errorMessage}</span>
          </div>
        )}
        <ReadinessNotice adapter={adapter} />
        {adapter.error && (
          <div className="inline-alert error" role="alert">
            <CircleAlert aria-hidden="true" size={14} />
            <span><strong>Adapter error.</strong> {adapter.error}</span>
          </div>
        )}

        <BindingsSection {...props} />
        <AttachSection {...props} />
        <details className="adp-advanced">
          <summary>Advanced details</summary>
          <div className="adp-facts">
            <section className="adp-section">
              <h3 className="panel-section-title">Identity</h3>
              <dl className="kv-grid adp-kv">
                <div><dt>Name</dt><dd>{adapter.name}</dd></div>
                <div><dt>Adapter ID</dt><dd className="mono">{adapter.id}</dd></div>
                <div><dt>Bus</dt><dd className="mono">{adapter.bus_type === 'gpio' ? 'GPIO' : `${adapter.bus_type.toUpperCase()}${adapter.bus_number}`}</dd></div>
                <div><dt>Driver</dt><dd className="mono">{adapter.driver}</dd></div>
                {adapter.bus_type !== 'gpio' && <div><dt>Bus number</dt><dd className="mono">{adapter.bus_number}</dd></div>}
                {(adapter.bus_type === 'spi' || adapter.bus_type === 'i2c') && (
                  <div><dt>Max frequency</dt><dd className="mono" title={adapter.max_frequency_hz ? `${adapter.max_frequency_hz} Hz` : undefined}>{formatFrequency(adapter.max_frequency_hz)}</dd></div>
                )}
                {adapter.bus_type === 'gpio' && <div><dt>Line count</dt><dd className="mono">{adapter.line_count ?? '—'}</dd></div>}
                <div><dt>Device path</dt><dd className="mono">{adapterNodePath(adapter)}</dd></div>
              </dl>
            </section>
            <section className="adp-section">
              <h3 className="panel-section-title">Runtime</h3>
              <dl className="kv-grid adp-kv">
                <div><dt>Readiness</dt><dd><StatusBadge label={adapter.readiness === 'authorization_required' ? 'Permission required' : undefined} status={adapter.readiness} /></dd></div>
                <div>
                  <dt>Daemon PIDs</dt>
                  <dd className="adp-pids">
                    {adapter.daemon_pids.length
                      ? adapter.daemon_pids.map((pid) => <code className="chip mono" key={pid} title="Adapter daemon process id">#{pid}</code>)
                      : <span className="faint">—</span>}
                  </dd>
                </div>
                <div><dt>Exposed nodes</dt><dd className="mono">{exposed} / {adapter.bindings.length}{!loaded && adapter.bindings.length > 0 ? <span className="faint"> · {waiting ? adapterStateLabel(adapter) : 'start to enable'}</span> : null}</dd></div>
              </dl>
            </section>
          </div>
        </details>
      </div>
    </section>
  )
}

function ReadinessNotice({ adapter }: { adapter: Adapter }) {
  if (adapter.readiness === 'ready') return null
  const module = kernelModuleFor(adapter)
  if (adapter.readiness === 'authorization_required') {
    return (
      <div className="inline-alert warn">
        <CircleAlert aria-hidden="true" size={14} />
        <div className="adp-alert-text">
          <strong>Permission required for {adapter.name}</strong>
          {module ? (
            <>
              <span>Run this command in a terminal on the Linux host, then start the adapter.</span>
              <div className="adp-fix"><code>sudo modprobe {module}</code><CopyButton text={`sudo modprobe ${module}`} /></div>
            </>
          ) : <span>{adapterAccessHint(adapter)}.</span>}
        </div>
      </div>
    )
  }
  return (
    <div className="inline-alert error">
      <CircleAlert aria-hidden="true" size={14} />
      <div className="adp-alert-text">
        <span>{adapterAccessHint(adapter)}, so the adapter cannot start.</span>
      </div>
    </div>
  )
}

function BindingsSection({ adapter, busy, focusedDeviceId, onDetach }: AdapterInspectorProps) {
  const loaded = adapter.state === 'loaded'
  const detachLocked = adapter.state === 'error' || (loaded && adapter.bus_type !== 'spi')
  const showLines = adapter.bus_type === 'gpio'
  return (
    <section className="adp-section">
      <h3 className="panel-section-title">Device connections <span className="count">{adapter.bindings.length}</span></h3>
      {adapter.bindings.length === 0 ? (
        <p className="adp-empty">Connect a virtual device and start the adapter to use <code>{adapterNodePath(adapter)}</code> in Linux.</p>
      ) : (
        <div className="adp-table-wrap">
          <table className="data-table adp-bindings">
            <thead>
              <tr>
                <th>Device</th>
                <th>{adapter.bus_type === 'i2c' ? 'Addr' : adapter.bus_type === 'spi' ? 'CS' : 'EP'}</th>
                <th>Node</th>
                {showLines && <th>Line names</th>}
                <th aria-label="Actions" />
              </tr>
            </thead>
            <tbody>
              {adapter.bindings.map((binding) => (
                <tr className={focusedDeviceId === binding.device_id ? 'selected' : ''} key={binding.device_id}>
                  <td><Link className="adp-device-link" to={`/devices/${encodeURIComponent(binding.device_id)}`}>{binding.device_id}</Link></td>
                  <td className="mono">{bindingEndpointLabel(adapter, binding)}</td>
                  <td><code className={loaded ? 'adp-node' : 'adp-node adp-node-down'}>{bindingNodePath(adapter, binding)}</code></td>
                  {showLines && (
                    <td className="mono dim adp-lines" title={binding.line_names?.join(', ')}>
                      {binding.line_names?.length
                        ? `${binding.line_names[0]} … ${binding.line_names.at(-1)}`
                        : '—'}
                    </td>
                  )}
                  <td className="adp-row-actions">
                    <button
                      aria-label={`Disconnect ${binding.device_id}`}
                      className="icon-button sm"
                      disabled={busy || detachLocked}
                      onClick={() => onDetach(binding.device_id)}
                      title={detachLocked ? 'Stop the adapter before disconnecting this device.' : 'Disconnect device'}
                      type="button"
                    >
                      <Unlink aria-hidden="true" size={13} />
                    </button>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </section>
  )
}

function Guidance({ title, children }: { title: string; children: ReactNode }) {
  return (
    <div className="adp-guidance">
      <strong>{title}</strong>
      <span>{children}</span>
    </div>
  )
}

function AttachSection({ adapter, availableDevices, attachDraft, attachRequest, busy, onAttach, onDraft }: AdapterInspectorProps) {
  const sectionRef = useRef<HTMLElement>(null)
  useEffect(() => {
    const section = sectionRef.current
    if (attachRequest === 0 || !section) return
    section.scrollIntoView?.({ block: 'nearest' })
    const field = section.querySelector<HTMLElement>('select, a')
    ;(field ?? section).focus()
  }, [attachRequest])
  const loaded = adapter.state === 'loaded'
  const busName = busLabel(adapter.bus_type)
  const isGpio = adapter.bus_type === 'gpio'
  const isUart = adapter.bus_type === 'uart'
  const isEthernet = adapter.bus_type === 'ethernet'
  const topologyLocked = loaded && adapter.bus_type !== 'spi'
  const portFull = isPortFull(adapter)
  const endpoint = isGpio || isUart || isEthernet ? 0 : parseEndpoint(adapter.bus_type, attachDraft.endpoint)
  const conflict = endpoint === null || isGpio || isUart || isEthernet
    ? undefined
    : adapter.bindings.find((binding) => binding.endpoint === endpoint)
  const endpointError = !isGpio && !isUart && !isEthernet && attachDraft.endpoint.trim() !== '' && endpoint === null
    ? adapter.bus_type === 'i2c' ? 'Use a 7-bit address, e.g. 0x50.' : 'Use a non-negative chip-select index.'
    : conflict
      ? `${formatEndpoint(adapter.bus_type, conflict.endpoint)} is used by ${conflict.device_id}.`
      : undefined
  const canAttach = !busy && Boolean(attachDraft.deviceId) && endpoint !== null && !conflict

  let body: ReactNode
  if (adapter.state === 'error') {
    body = <Guidance title="Connections are locked after an error.">Try again or stop the adapter to connect or disconnect devices.</Guidance>
  } else if (portFull && isEthernet) {
    body = <Guidance title="This TAP interface is assigned.">Stop the Ethernet adapter before changing its virtual host binding.</Guidance>
  } else if (portFull && isUart) {
    body = <Guidance title="This UART port is fully assigned.">Create another UART adapter when you need a second independent serial device.</Guidance>
  } else if (portFull) {
    body = <Guidance title="This GPIO controller is assigned.">One GPIO bank maps onto the controller lines. Disconnect {adapter.bindings[0].device_id}{loaded ? ' after stopping the adapter' : ''} to connect a different bank.</Guidance>
  } else if (topologyLocked) {
    body = <Guidance title="This adapter is running.">Stop the {busName} adapter to connect or disconnect devices. Existing Linux clients will temporarily lose this endpoint.</Guidance>
  } else if (availableDevices.length === 0) {
    body = <Guidance title="No available devices for this interface.">Add a {busName} device on the <Link className="inline-link" to="/devices?add=1">Devices</Link> page, or disconnect one from another adapter.</Guidance>
  } else {
    body = (
      <form
        className="adp-attach-form"
        onSubmit={(event) => {
          event.preventDefault()
          if (canAttach && endpoint !== null) onAttach(endpoint)
        }}
      >
        <label className="field">
          <span>{isGpio ? 'Device' : 'Virtual device'}</span>
          <select disabled={busy} onChange={(event) => onDraft({ ...attachDraft, deviceId: event.target.value })} value={attachDraft.deviceId}>
            {availableDevices.map((device) => <option key={device.id} value={device.id}>{device.id}</option>)}
          </select>
        </label>
        {!isGpio && !isUart && !isEthernet && (
          <label className="field adp-endpoint-field">
            <span>{adapter.bus_type === 'i2c' ? 'Slave address' : 'Chip select'}</span>
            <input
              aria-invalid={Boolean(endpointError)}
              className="mono"
              disabled={busy}
              inputMode={adapter.bus_type === 'i2c' ? 'text' : 'numeric'}
              onChange={(event) => onDraft({ ...attachDraft, endpoint: event.target.value })}
              placeholder={adapter.bus_type === 'i2c' ? '0x50' : '0'}
              value={attachDraft.endpoint}
            />
          </label>
        )}
        <div className="adp-attach-preview" aria-label="Adapter connection preview">
          <span className="field-label">Linux node</span>
          <code>{expectedNodePath(adapter, endpoint)}</code>
        </div>
        <button className="button" disabled={!canAttach} type="submit">
          <Link2 aria-hidden="true" size={13} /> Connect device
        </button>
        {endpointError && <span className="adp-field-error" role="status">{endpointError}</span>}
      </form>
    )
  }

  return (
    <section aria-label="Connect a device" className="adp-section adp-attach" ref={sectionRef} tabIndex={-1}>
      <h3 className="panel-section-title">Connect a device</h3>
      {body}
    </section>
  )
}
