import { useQueryClient } from '@tanstack/react-query'
import { Download, Globe, HardDrive, Search, X } from 'lucide-react'
import { useCallback, useEffect, useMemo, useRef, useState } from 'react'

import { api } from '../../api/client'
import { queryKeys, useAdapters, useDevices } from '../../api/queries'
import { AsyncState } from '../../components/AsyncState'
import { PageHeader } from '../../components/PageHeader'
import { useConfirm } from '../../hooks/useConfirm'
import type { RegistryPackage } from '../../types/api'
import { DevicePackageDetail } from './DevicePackageDetail'
import { DevicePackageList } from './DevicePackageList'
import { RegistryPackageDetail } from './RegistryPackageDetail'
import { RegistryPackageList } from './RegistryPackageList'
import { libraryPackageFromApi, matchesPackage, type LibraryPackage } from './deviceLibraryCatalog'
import { buildPackageInstances } from './packageInstances'
import './device-library.css'

function readFileAsBase64(file: File) {
  return new Promise<string>((resolve, reject) => {
    const reader = new FileReader()
    reader.onerror = () => reject(reader.error ?? new Error(`Could not read ${file.name}`))
    reader.onload = () => resolve(String(reader.result).split(',', 2)[1] ?? '')
    reader.readAsDataURL(file)
  })
}

const busFilters = ['all', 'spi', 'i2c', 'gpio', 'uart', 'ethernet']

interface Notice {
  tone: 'ok' | 'error'
  text: string
}

export function DeviceLibraryPage() {
  const importInput = useRef<HTMLInputElement>(null)
  const [tab, setTab] = useState<'installed' | 'registry'>('installed')
  const [query, setQuery] = useState('')
  const [bus, setBus] = useState('all')
  const [selectedId, setSelectedId] = useState('')
  const [selectedRegistryId, setSelectedRegistryId] = useState('')
  const [catalog, setCatalog] = useState<LibraryPackage[]>([])
  const [registryCatalog, setRegistryCatalog] = useState<RegistryPackage[]>([])
  const [loading, setLoading] = useState(true)
  const [installedError, setInstalledError] = useState<string | null>(null)
  const [registryError, setRegistryError] = useState<string | null>(null)
  const [reloadToken, setReloadToken] = useState(0)
  const [importing, setImporting] = useState(false)
  const [installingId, setInstallingId] = useState<string | null>(null)
  const [uninstallingId, setUninstallingId] = useState<string | null>(null)
  const [notice, setNotice] = useState<Notice | null>(null)
  const queryClient = useQueryClient()
  const { confirm, confirmDialog } = useConfirm()
  const devices = useDevices()
  const adapters = useAdapters()

  const retryLoad = useCallback(() => {
    setLoading(true)
    setInstalledError(null)
    setRegistryError(null)
    setReloadToken((count) => count + 1)
  }, [])

  useEffect(() => {
    let active = true
    void Promise.allSettled([
      api.devicePackages(),
      api.registryPackages(),
    ]).then(([installedResult, registryResult]) => {
      if (!active) return
      if (installedResult.status === 'fulfilled') {
        const packages = installedResult.value.map(libraryPackageFromApi)
        setCatalog(packages)
        setSelectedId((current) => current || packages[0]?.id || '')
        setInstalledError(null)
      } else {
        setCatalog([])
        setInstalledError(installedResult.reason instanceof Error ? installedResult.reason.message : 'Failed to load installed packages.')
      }

      if (registryResult.status === 'fulfilled') {
        setRegistryCatalog(registryResult.value)
        setSelectedRegistryId((current) => current || registryResult.value[0]?.id || '')
        setRegistryError(null)
      } else {
        setRegistryCatalog([])
        setRegistryError(registryResult.reason instanceof Error ? registryResult.reason.message : 'Failed to load registry catalog.')
      }
    }).finally(() => {
      if (active) setLoading(false)
    })
    return () => {
      active = false
    }
  }, [reloadToken])

  const installedIds = useMemo(() => new Set(catalog.map((item) => item.id)), [catalog])

  const packages = useMemo(() => {
    const needle = query.trim().toLowerCase()
    return catalog.filter((item) => matchesPackage(item, needle, bus))
  }, [bus, catalog, query])

  const filteredRegistryPackages = useMemo(() => {
    const needle = query.trim().toLowerCase()
    return registryCatalog.filter((item) => {
      if (bus !== 'all' && item.bus.toLowerCase() !== bus) return false
      if (!needle) return true
      return `${item.name} ${item.id} ${item.bus} ${item.description ?? ''} ${item.version}`
        .toLowerCase()
        .includes(needle)
    })
  }, [bus, query, registryCatalog])

  const instances = useMemo(
    () => buildPackageInstances(devices.data, adapters.data),
    [adapters.data, devices.data],
  )
  const selected = catalog.find((item) => item.id === selectedId) ?? catalog[0]
  const selectedRegistry = registryCatalog.find((item) => item.id === selectedRegistryId) ?? filteredRegistryPackages[0]

  const presentBuses = useMemo(() => {
    const source = tab === 'installed' ? catalog.map((i) => i.bus) : registryCatalog.map((i) => i.bus.toLowerCase())
    return new Set(source)
  }, [catalog, registryCatalog, tab])

  /** Lists a new package and lets the "Add Device" templates pick it up. */
  const addToCatalog = (added: LibraryPackage) => {
    setCatalog((current) => current.some((item) => item.id === added.id) ? current : [...current, added])
    void queryClient.invalidateQueries({ queryKey: queryKeys.deviceTemplates })
  }

  const uninstallPackage = async (item: LibraryPackage) => {
    const confirmed = await confirm({
      title: 'Uninstall package?',
      body: <p>The files of <strong>{item.name}</strong> are deleted from the device store.</p>,
      confirmLabel: 'Uninstall package',
    })
    if (!confirmed) return
    setUninstallingId(item.id)
    setNotice(null)
    try {
      await api.uninstallDevicePackage(item.id)
      setCatalog((current) => current.filter((other) => other.id !== item.id))
      setSelectedId('')
      void queryClient.invalidateQueries({ queryKey: queryKeys.deviceTemplates })
      setNotice({ tone: 'ok', text: `${item.name} uninstalled` })
    } catch (error) {
      setNotice({ tone: 'error', text: error instanceof Error ? error.message : 'Uninstall failed' })
    } finally {
      setUninstallingId(null)
    }
  }

  const importPackage = async (files: FileList | null) => {
    if (!files?.length) return
    setImporting(true)
    setNotice(null)
    try {
      const entries = await Promise.all([...files].map(async (file) => {
        const relativePath = file.webkitRelativePath || file.name
        const segments = relativePath.split('/').filter(Boolean)
        const path = segments.length > 1 ? segments.slice(1).join('/') : segments[0]
        return { path, content_base64: await readFileAsBase64(file) }
      }))
      const imported = libraryPackageFromApi(await api.importDevicePackage(entries))
      addToCatalog(imported)
      setSelectedId(imported.id)
      setNotice({ tone: 'ok', text: `${imported.name} installed` })
    } catch (error) {
      setNotice({ tone: 'error', text: error instanceof Error ? error.message : 'Package import failed' })
    } finally {
      setImporting(false)
      if (importInput.current) importInput.current.value = ''
    }
  }

  const installRegistryPackage = async (pkg: RegistryPackage) => {
    setInstallingId(pkg.id)
    setNotice(null)
    try {
      const imported = libraryPackageFromApi(await api.installRegistryPackage(pkg.image))
      addToCatalog(imported)
      setNotice({ tone: 'ok', text: `${pkg.name} installed successfully` })
    } catch (error) {
      setNotice({ tone: 'error', text: error instanceof Error ? error.message : 'Package installation failed' })
    } finally {
      setInstallingId(null)
    }
  }

  const countLabel = packages.length === catalog.length
    ? `${catalog.length} local package${catalog.length === 1 ? '' : 's'}`
    : `${packages.length} of ${catalog.length} local packages`

  const registryCountLabel = filteredRegistryPackages.length === registryCatalog.length
    ? `${registryCatalog.length} registry package${registryCatalog.length === 1 ? '' : 's'}`
    : `${filteredRegistryPackages.length} of ${registryCatalog.length} registry packages`

  return (
    <div className="page device-library-page">
      <PageHeader
        actions={(
          <div style={{ display: 'flex', alignItems: 'center', gap: 'var(--space-2)' }}>
            <div aria-label="Catalog source" className="segmented" role="group">
              <button
                aria-pressed={tab === 'installed'}
                onClick={() => setTab('installed')}
                type="button"
              >
                <HardDrive aria-hidden="true" size={12} /> Installed ({catalog.length})
              </button>
              <button
                aria-pressed={tab === 'registry'}
                onClick={() => setTab('registry')}
                type="button"
              >
                <Globe aria-hidden="true" size={12} /> Registry ({registryCatalog.length})
              </button>
            </div>
            {tab === 'installed' && (
              <>
                <input
                  {...{ webkitdirectory: '' }}
                  aria-label="Choose device package directory"
                  hidden
                  multiple
                  onChange={(event) => void importPackage(event.target.files)}
                  ref={importInput}
                  type="file"
                />
                <button
                  className="button"
                  disabled={importing}
                  onClick={() => importInput.current?.click()}
                  title="Import a device package directory (device-package.yaml, model/, docs/, assets/)"
                  type="button"
                >
                  <Download aria-hidden="true" size={13} /> {importing ? 'Importing…' : 'Import Package'}
                </button>
              </>
            )}
          </div>
        )}
        context={<span className="mono">{tab === 'installed' ? countLabel : registryCountLabel}</span>}
        title="Device Library"
      >
        <label className="search-input dl-search">
          <Search aria-hidden="true" size={13} />
          <input
            aria-label="Search device packages"
            onChange={(event) => setQuery(event.target.value)}
            placeholder="Search name, id, bus, version"
            type="search"
            value={query}
          />
        </label>
        <div aria-label="Filter packages by bus" className="segmented" role="group">
          {busFilters.map((value) => (
            <button
              aria-pressed={bus === value}
              disabled={value !== 'all' && !presentBuses.has(value)}
              key={value}
              onClick={() => setBus(value)}
              type="button"
            >
              {value === 'all' ? 'All' : value.toUpperCase()}
            </button>
          ))}
        </div>
      </PageHeader>

      {notice && (
        <div className={`inline-alert ${notice.tone} dl-notice`} role="status">
          <span className="dl-notice-text">{notice.text}</span>
          <button aria-label="Dismiss" className="icon-button sm" onClick={() => setNotice(null)} type="button"><X aria-hidden="true" size={12} /></button>
        </div>
      )}

      <div className="page-body fill">
        {loading && <AsyncState kind="loading" title="Loading device catalog" />}
        {!loading && tab === 'installed' && installedError && (
          <AsyncState
            centered
            detail={installedError}
            kind="error"
            onRetry={retryLoad}
            title="Installed package catalog unavailable"
          />
        )}
        {!loading && tab === 'installed' && !installedError && selected && (
          <div className="dl-layout panes">
            <DevicePackageList
              instances={instances}
              onSelect={setSelectedId}
              packages={packages}
              selectedId={selected.id}
            />
            <DevicePackageDetail
              instances={instances.get(selected.id) ?? []}
              item={selected}
              key={selected.id}
              onUninstall={(item) => void uninstallPackage(item)}
              uninstalling={uninstallingId === selected.id}
            />
          </div>
        )}
        {!loading && tab === 'installed' && !installedError && !selected && (
          <AsyncState
            centered
            detail="Import a package directory containing device-package.yaml to add a device model, or explore the Registry."
            kind="empty"
            title="No device packages installed"
          />
        )}
        {!loading && tab === 'registry' && registryError && (
          <AsyncState
            centered
            detail={registryError}
            kind="error"
            onRetry={retryLoad}
            title="Registry catalog unavailable"
          />
        )}
        {!loading && tab === 'registry' && !registryError && selectedRegistry && (
          <div className="dl-layout panes">
            <RegistryPackageList
              installedIds={installedIds}
              installingId={installingId}
              onInstall={(pkg) => void installRegistryPackage(pkg)}
              onSelect={setSelectedRegistryId}
              packages={filteredRegistryPackages}
              selectedId={selectedRegistry.id}
            />
            <RegistryPackageDetail
              installing={installingId === selectedRegistry.id}
              isInstalled={installedIds.has(selectedRegistry.id)}
              item={selectedRegistry}
              key={selectedRegistry.id}
              onInstall={(pkg) => void installRegistryPackage(pkg)}
            />
          </div>
        )}
        {!loading && tab === 'registry' && !registryError && !selectedRegistry && (
          <AsyncState
            centered
            detail="No packages found matching your search in the registry."
            kind="empty"
            title="No registry packages available"
          />
        )}
      </div>
      {confirmDialog}
    </div>
  )
}
