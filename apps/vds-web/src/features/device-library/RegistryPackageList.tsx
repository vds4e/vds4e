import { Check, Cpu, Download } from 'lucide-react'
import { memo } from 'react'

import { AsyncState } from '../../components/AsyncState'
import { BusTag } from '../../components/BusTag'
import type { RegistryPackage } from '../../types/api'

interface RegistryPackageListProps {
  packages: RegistryPackage[]
  installedIds: Set<string>
  selectedId: string
  onSelect: (id: string) => void
  onInstall: (pkg: RegistryPackage) => void
  installingId: string | null
}

const RegistryRow = memo(function RegistryRow({
  item,
  isInstalled,
  isInstalling,
  selected,
  onSelect,
  onInstall,
}: {
  item: RegistryPackage
  isInstalled: boolean
  isInstalling: boolean
  selected: boolean
  onSelect: (id: string) => void
  onInstall: (pkg: RegistryPackage) => void
}) {
  return (
    <div
      aria-pressed={selected}
      className={`list-row dl-row${selected ? ' selected' : ''}`}
      onClick={() => onSelect(item.id)}
      onKeyDown={(e) => {
        if (e.key === 'Enter' || e.key === ' ') {
          e.preventDefault()
          onSelect(item.id)
        }
      }}
      role="button"
      tabIndex={0}
    >
      <span aria-hidden="true" className={`dl-thumb dl-thumb-sm dl-monogram bus-${item.bus}`}>
        <Cpu size={14} />
      </span>
      <span className="dl-row-name">
        <strong className="truncate">{item.name}</strong>
        <code className="truncate">{item.id}</code>
      </span>
      <BusTag bus={item.bus} />
      <code className="dl-row-version">{item.version}</code>
      <span className="dl-row-node truncate">
        {isInstalled ? (
          <span className="package-install-state" style={{ display: 'inline-flex', alignItems: 'center', gap: 4 }}>
            <Check color="var(--ok)" size={12} /> <strong>Installed</strong>
          </span>
        ) : (
          <button
            className="button button-sm button-secondary"
            disabled={isInstalling}
            onClick={(e) => {
              e.stopPropagation()
              onInstall(item)
            }}
            type="button"
          >
            <Download size={11} /> {isInstalling ? 'Installing…' : 'Install'}
          </button>
        )}
      </span>
    </div>
  )
})

export function RegistryPackageList({
  packages,
  installedIds,
  selectedId,
  onSelect,
  onInstall,
  installingId,
}: RegistryPackageListProps) {
  return (
    <section aria-label="Registry package catalog" className="panel flush dl-list">
      <div aria-hidden="true" className="dl-row dl-list-head">
        <span />
        <span>Package</span>
        <span>Bus</span>
        <span>Version</span>
        <span>Status</span>
      </div>
      <div className="dl-list-body">
        {packages.map((item) => (
          <RegistryRow
            isInstalled={installedIds.has(item.id)}
            isInstalling={installingId === item.id}
            item={item}
            key={item.id}
            onInstall={onInstall}
            onSelect={onSelect}
            selected={selectedId === item.id}
          />
        ))}
        {packages.length === 0 && (
          <AsyncState detail="Try a different search or bus filter." kind="empty" title="No matching registry packages" />
        )}
      </div>
    </section>
  )
}
