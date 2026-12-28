import { Check, Copy, Cpu, Download } from 'lucide-react'
import { useState } from 'react'

import { BusTag } from '../../components/BusTag'
import type { RegistryPackage } from '../../types/api'

interface RegistryPackageDetailProps {
  item: RegistryPackage
  isInstalled: boolean
  onInstall: (pkg: RegistryPackage) => void
  installing: boolean
}

export function RegistryPackageDetail({
  item,
  isInstalled,
  onInstall,
  installing,
}: RegistryPackageDetailProps) {
  const [copied, setCopied] = useState(false)
  const cliCommand = `vds-cli package install ${item.image}`

  const copyCli = () => {
    void navigator.clipboard?.writeText(cliCommand)
    setCopied(true)
    setTimeout(() => setCopied(false), 2000)
  }

  return (
    <section aria-label={`${item.name} registry package details`} className="panel dl-detail">
      <header className="dl-detail-head">
        <span aria-hidden="true" className={`dl-thumb dl-thumb-lg dl-monogram bus-${item.bus}`}>
          <Cpu size={22} />
        </span>
        <div className="dl-detail-title">
          <h2>{item.name}</h2>
          <span className="dl-detail-sub">
            <code>{item.id}</code>
            <BusTag bus={item.bus} />
            <code>v{item.version}</code>
          </span>
        </div>
        <div className="dl-detail-action">
          {isInstalled ? (
            <span className="package-install-state" style={{ display: 'inline-flex', alignItems: 'center', gap: 6 }}>
              <Check color="var(--ok)" size={14} /> <strong>Installed</strong>
            </span>
          ) : (
            <button
              className="button button-primary"
              disabled={installing}
              onClick={() => onInstall(item)}
              type="button"
            >
              <Download aria-hidden="true" size={13} /> {installing ? 'Installing…' : 'Install Package'}
            </button>
          )}
        </div>
      </header>

      <div className="dl-detail-body">
        {item.description && (
          <section className="dl-section">
            <h3 className="panel-section-title">Description</h3>
            <p className="dl-empty" style={{ margin: 0 }}>{item.description}</p>
          </section>
        )}

        <section className="dl-section">
          <h3 className="panel-section-title">Package Specs</h3>
          <dl className="kv-grid dl-kv">
            <div><dt>Package ID</dt><dd className="mono">{item.id}</dd></div>
            <div><dt>Display Name</dt><dd>{item.name}</dd></div>
            <div><dt>Version</dt><dd className="mono">{item.version}</dd></div>
            <div><dt>Bus</dt><dd className="mono">{item.bus.toUpperCase()}</dd></div>
            <div><dt>Registry</dt><dd className="mono">ghcr.io/vds4e</dd></div>
            <div><dt>OCI Artifact</dt><dd className="mono truncate">{item.image}</dd></div>
            <div><dt>Status</dt><dd className="package-install-state">{isInstalled ? <strong>Installed Locally</strong> : 'Available in Registry'}</dd></div>
          </dl>
        </section>

        <section className="dl-section">
          <h3 className="panel-section-title">CLI Command</h3>
          <div style={{ display: 'flex', alignItems: 'center', gap: 8, background: 'var(--bg-inset)', padding: '6px 10px', borderRadius: 'var(--radius-sm)', border: '1px solid var(--border)' }}>
            <code className="mono" style={{ flex: 1, fontSize: 'var(--fs-xs)', userSelect: 'all' }}>
              {cliCommand}
            </code>
            <button className="icon-button sm" onClick={copyCli} title="Copy CLI Command" type="button">
              {copied ? <Check color="var(--ok)" size={13} /> : <Copy size={13} />}
            </button>
          </div>
        </section>
      </div>
    </section>
  )
}
