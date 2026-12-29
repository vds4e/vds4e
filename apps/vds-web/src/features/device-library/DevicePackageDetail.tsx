import { Plus, Trash2 } from 'lucide-react'
import { Link } from 'react-router-dom'

import { useDeviceCommands, useDeviceTemplates, useRegisters } from '../../api/queries'
import { BusTag } from '../../components/BusTag'
import { StatusBadge } from '../../components/StatusBadge'
import { adapterStateLabel } from '../adapters/adapterModel'
import type { LibraryPackage } from './deviceLibraryCatalog'
import { PackageThumb } from './DevicePackageList'
import type { PackageInstance } from './packageInstances'

interface DevicePackageDetailProps {
  item: LibraryPackage
  instances: PackageInstance[]
  onUninstall?: (item: LibraryPackage) => void
  uninstalling?: boolean
}

function countLabel(query: { data?: unknown[]; isPending: boolean; isError: boolean }) {
  if (query.data) return String(query.data.length)
  if (query.isError) return '—'
  return query.isPending ? '…' : '—'
}

/** Runtime facts of one device created from the package. */
function InstanceFacts({ instance }: { instance: PackageInstance }) {
  const { adapter, device, exposed, nodePath } = instance
  const registers = useRegisters(device.id)
  const commands = useDeviceCommands(device.id)
  return (
    <dl className="kv-grid dl-kv">
      <div><dt>Device</dt><dd><Link className="dl-link mono" to={`/devices/${encodeURIComponent(device.id)}`}>{device.id}</Link></dd></div>
      <div><dt>State</dt><dd>{device.state ? <StatusBadge status={device.state} /> : <span className="faint">no state machine</span>}</dd></div>
      <div><dt>Registers</dt><dd className="mono">{countLabel(registers)}</dd></div>
      <div><dt>Commands</dt><dd className="mono">{countLabel(commands)}</dd></div>
      <div>
        <dt>Adapter</dt>
        <dd>
          {adapter
            ? <><Link className="dl-link mono" to={`/adapters?adapter=${encodeURIComponent(adapter.id)}`}>{adapter.id}</Link><span className="faint"> · {adapterStateLabel(adapter)}</span></>
            : <span className="faint">not attached</span>}
        </dd>
      </div>
      <div>
        <dt>Linux node</dt>
        <dd className="mono">
          {nodePath
            ? <span className={exposed ? '' : 'dl-node-down'} title={exposed ? 'Exposed to applications' : 'Not exposed: adapter is not loaded'}>{nodePath}</span>
            : '—'}
        </dd>
      </div>
    </dl>
  )
}

export function DevicePackageDetail({ item, instances, onUninstall, uninstalling }: DevicePackageDetailProps) {
  const templates = useDeviceTemplates()
  const template = templates.data?.find((candidate) => candidate.id === item.id)

  return (
    <section aria-label={`${item.name} package details`} className="panel dl-detail">
      <header className="dl-detail-head">
        <PackageThumb item={item} size="lg" />
        <div className="dl-detail-title">
          <h2>{item.name}</h2>
          <span className="dl-detail-sub">
            <code>{item.id}</code>
            {item.bus && <BusTag bus={item.bus} />}
            {item.version && <code>v{item.version}</code>}
          </span>
        </div>
        <div style={{ display: 'flex', alignItems: 'center', gap: 'var(--space-2)' }}>
          {onUninstall && (
            <button
              className="button button-danger"
              disabled={uninstalling}
              onClick={() => onUninstall(item)}
              title="Uninstall package from device store"
              type="button"
            >
              <Trash2 aria-hidden="true" size={13} /> {uninstalling ? 'Removing…' : 'Uninstall'}
            </button>
          )}
          {!item.error && (
            <Link className="button button-primary dl-detail-action" to="/devices?add=1">
              <Plus aria-hidden="true" size={13} /> Add Device
            </Link>
          )}
        </div>
      </header>

      <div className="dl-detail-body">
        {item.error && <p className="inline-alert error" role="alert">This package cannot be used: {item.error}</p>}
        <section className="dl-section">
          <h3 className="panel-section-title">Package</h3>
          <dl className="kv-grid dl-kv">
            <div><dt>Package ID</dt><dd className="mono">{item.id}</dd></div>
            <div><dt>Display name</dt><dd>{item.name}</dd></div>
            {template && template.name !== item.name && <div><dt>Model name</dt><dd>{template.name}</dd></div>}
            <div><dt>Version</dt><dd className="mono">{item.version}</dd></div>
            <div><dt>Bus</dt><dd className="mono">{item.bus.toUpperCase() || '—'}</dd></div>
            <div><dt>Runtime model</dt><dd className="mono">{template?.model ?? '—'}</dd></div>
            <div><dt>Status</dt><dd className="package-install-state"><strong>{item.error ? 'Invalid' : 'Installed'}</strong></dd></div>
            <div><dt>Image asset</dt><dd className="mono">{item.image ? 'yes' : 'none'}</dd></div>
            <div><dt>Store path</dt><dd className="mono" title="Default package store; VDS4E_DEVICE_STORE overrides it">{item.storePath}</dd></div>
          </dl>
        </section>

        <section className="dl-section">
          <h3 className="panel-section-title">Runtime devices</h3>
          {instances.map((instance) => <InstanceFacts instance={instance} key={instance.device.id} />)}
          {instances.length === 0 && (
            <p className="dl-empty">No runtime device was created from this package. Use <strong>Add Device</strong>, then attach it to an adapter to expose a Linux node.</p>
          )}
        </section>
      </div>
    </section>
  )
}
