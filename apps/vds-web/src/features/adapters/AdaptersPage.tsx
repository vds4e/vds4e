import { LockKeyhole, Network, Plus } from 'lucide-react'
import { useMemo, useState } from 'react'
import { useSearchParams } from 'react-router-dom'

import { ApiError } from '../../api/client'
import {
  useAdapters,
  useAttachAdapterDevice,
  useCreateAdapter,
  useDeleteAdapter,
  useDetachAdapterDevice,
  useDevices,
  useLoadAdapter,
  useUnloadAdapter,
} from '../../api/queries'
import { AsyncState } from '../../components/AsyncState'
import { CopyButton } from '../../components/CopyButton'
import { Dialog } from '../../components/Dialog'
import { PageHeader } from '../../components/PageHeader'
import { Panel } from '../../components/Panel'
import { useConfirm } from '../../hooks/useConfirm'
import { useConfirmUnload } from '../../hooks/useConfirmUnload'
import type { Adapter } from '../../types/api'
import { adapterAccessHint } from '../../utils/adapterAccess'
import { AdapterInspector, type AttachDraft } from './AdapterInspector'
import { AdapterTree, type AdapterTreeSelection } from './AdapterTree'
import { kernelModuleFor } from './adapterModel'
import { CreateAdapterForm } from './CreateAdapterForm'
import './adapters.css'

/** First free endpoint on an adapter: SPI from CS0, I²C from 0x50. */
function defaultEndpoint(adapter: Adapter) {
  const used = new Set(adapter.bindings.map((binding) => binding.endpoint))
  if (adapter.bus_type === 'i2c') {
    let address = 0x50
    while (used.has(address) && address < 0x77) address += 1
    return `0x${address.toString(16).padStart(2, '0')}`
  }
  let cs = 0
  while (used.has(cs)) cs += 1
  return String(cs)
}

/**
 * Host integration topology: which Linux device nodes exist, which adapter
 * (CUSE, gpio-sim, PTY) owns them, and which virtual device answers there.
 * URL params: `?adapter=<id>` selects an adapter, `?new=1` opens the create form.
 */
export function AdaptersPage() {
  const adapters = useAdapters()
  const devices = useDevices()
  const createAdapter = useCreateAdapter()
  const loadAdapter = useLoadAdapter()
  const unloadAdapter = useUnloadAdapter()
  const deleteAdapter = useDeleteAdapter()
  const attachDevice = useAttachAdapterDevice()
  const detachDevice = useDetachAdapterDevice()
  const { confirmUnload, confirmDialog } = useConfirmUnload()
  const { confirm: confirmDelete, confirmDialog: deleteDialog } = useConfirm()
  const [searchParams, setSearchParams] = useSearchParams()
  const [drafts, setDrafts] = useState<Record<string, Partial<AttachDraft>>>({})
  const [authorizationAdapter, setAuthorizationAdapter] = useState<string | null>(null)
  const [focusedDeviceId, setFocusedDeviceId] = useState<string>()
  /** Counts the requests to move to the connect form; 0 after a plain selection. */
  const [attachRequest, setAttachRequest] = useState(0)

  const creating = searchParams.get('new') === '1'
  const requestedId = searchParams.get('adapter')
  const adapterList = useMemo(() => adapters.data ?? [], [adapters.data])
  const selectedAdapter = adapterList.find((adapter) => adapter.id === requestedId) ?? adapterList[0]
  const attachedDeviceIds = useMemo(
    () => new Set(adapterList.flatMap((adapter) => adapter.bindings.map((binding) => binding.device_id))),
    [adapterList],
  )
  const bindingCount = attachedDeviceIds.size
  const exposedCount = adapterList.reduce((count, adapter) => count + (adapter.state === 'loaded' ? adapter.bindings.length : 0), 0)
  const busy = loadAdapter.isPending || unloadAdapter.isPending || deleteAdapter.isPending || attachDevice.isPending || detachDevice.isPending
  const operationError = (loadAdapter.error ?? unloadAdapter.error ?? deleteAdapter.error ?? attachDevice.error ?? detachDevice.error)?.message

  const select = (selection: AdapterTreeSelection) => {
    setSearchParams({ adapter: selection.adapterId }, { replace: true })
    setFocusedDeviceId(selection.deviceId)
    setAttachRequest(0)
  }
  const addDevice = (adapterId: string) => {
    setSearchParams({ adapter: adapterId }, { replace: true })
    setFocusedDeviceId(undefined)
    setAttachRequest((count) => count + 1)
  }
  const openCreate = () => {
    createAdapter.reset()
    const next = new URLSearchParams(searchParams)
    next.set('new', '1')
    setSearchParams(next)
  }
  const closeCreate = () => {
    const next = new URLSearchParams(searchParams)
    next.delete('new')
    setSearchParams(next)
  }

  const load = (adapterId: string) => {
    unloadAdapter.reset()
    loadAdapter.mutate(adapterId, {
      onError: (error) => {
        if (error instanceof ApiError && error.code === 'adapter_authorization_required') {
          setAuthorizationAdapter(adapterId)
        }
      },
    })
  }
  const unload = async (adapterId: string) => {
    const adapter = adapterList.find((candidate) => candidate.id === adapterId)
    if (!adapter || !(await confirmUnload(adapter))) return
    loadAdapter.reset()
    unloadAdapter.mutate(adapterId)
  }
  const remove = async (adapter: Adapter) => {
    const running = adapter.state === 'loaded' || adapter.daemon_pids.length > 0
    const accepted = await confirmDelete({
      title: `Delete ${adapter.name}?`,
      body: <p>{running && 'The adapter is stopped, and applications using it lose their connection. '}Its device connections are removed. The virtual devices stay.</p>,
      confirmLabel: 'Delete adapter',
    })
    if (!accepted) return
    loadAdapter.reset()
    unloadAdapter.reset()
    deleteAdapter.mutate(adapter.id, { onSuccess: () => setSearchParams({}, { replace: true }) })
  }

  const inspector = (() => {
    if (creating) {
      return (
        <CreateAdapterForm
          adapters={adapterList}
          errorMessage={createAdapter.error?.message}
          isPending={createAdapter.isPending}
          onCancel={closeCreate}
          onCreate={(input) => createAdapter.mutate(input, {
            onSuccess: () => {
              setSearchParams({ adapter: input.id })
              setFocusedDeviceId(undefined)
            },
          })}
        />
      )
    }
    if (adapters.isPending) return <Panel className="adp-inspector"><AsyncState kind="loading" title="Loading adapters" /></Panel>
    if (adapters.isError) return <Panel className="adp-inspector"><AsyncState detail={adapters.error.message} kind="error" onRetry={() => void adapters.refetch()} title="Adapters unavailable" /></Panel>
    if (!selectedAdapter) {
      return (
        <Panel className="adp-inspector">
          <AsyncState
            centered
            detail={<>An adapter owns a Linux device node such as <code>/dev/spidev0.0</code>, <code>/dev/i2c-1</code> or <code>/dev/gpiochipN</code>.</>}
            kind="empty"
            title="No adapter selected"
          />
        </Panel>
      )
    }
    const adapter = selectedAdapter
    const availableDevices = (devices.data ?? []).filter(
      (device) => device.bus.toLowerCase() === adapter.bus_type && !attachedDeviceIds.has(device.id),
    )
    const draft = drafts[adapter.id] ?? {}
    const attachDraft: AttachDraft = {
      deviceId: draft.deviceId && availableDevices.some((device) => device.id === draft.deviceId) ? draft.deviceId : availableDevices[0]?.id ?? '',
      endpoint: draft.endpoint ?? defaultEndpoint(adapter),
    }
    return (
      <AdapterInspector
        adapter={adapter}
        attachDraft={attachDraft}
        attachRequest={attachRequest}
        availableDevices={availableDevices}
        busy={busy}
        errorMessage={operationError}
        focusedDeviceId={focusedDeviceId}
        key={adapter.id}
        onAttach={(endpoint) => attachDevice.mutate(
          { adapterId: adapter.id, device_id: attachDraft.deviceId, endpoint },
          { onSuccess: () => setDrafts((current) => ({ ...current, [adapter.id]: {} })) },
        )}
        onDelete={() => void remove(adapter)}
        onDetach={(deviceId) => detachDevice.mutate({ adapterId: adapter.id, deviceId })}
        onDraft={(next) => setDrafts((current) => ({ ...current, [adapter.id]: next }))}
        onLoad={() => load(adapter.id)}
        onUnload={() => void unload(adapter.id)}
      />
    )
  })()

  return (
    <div className="page adapters-page">
      <PageHeader
        actions={(
          <button aria-pressed={creating} className="button button-primary" onClick={creating ? closeCreate : openCreate} type="button">
            <Plus aria-hidden="true" size={13} /> New Adapter
          </button>
        )}
        context={adapters.data
          ? <span className="mono">{adapterList.length} adapters · {bindingCount} connected devices · {exposedCount} available in Linux</span>
          : 'Host bus adapters and Linux device nodes'}
        title="Adapters"
      />
      <div className="page-body fill">
        <div className="adp-layout panes">
          <Panel
            aria-label="Adapter topology"
            as="aside"
            className="adp-tree-panel"
            flush
            footer={<span className="adp-legend"><i className="status-dot ok" /> running <i className="status-dot" /> stopped <i className="status-dot err" /> error · <span className="adp-node-down">struck</span> = not exposed</span>}
            icon={Network}
            meta={adapters.data ? `${adapterList.length}` : undefined}
            title="Host adapters"
          >
            <AdapterTree
              adapters={adapterList}
              busy={busy}
              errorMessage={adapters.error?.message}
              isLoading={adapters.isPending}
              onAddDevice={addDevice}
              onLoad={load}
              onSelect={select}
              onUnload={(adapterId) => void unload(adapterId)}
              selection={!creating && selectedAdapter ? { adapterId: selectedAdapter.id, deviceId: focusedDeviceId } : undefined}
            />
          </Panel>
          {inspector}
        </div>
      </div>

      {confirmDialog}
      {deleteDialog}
      {authorizationAdapter && (
        <AuthorizationDialog
          adapter={adapterList.find((adapter) => adapter.id === authorizationAdapter)}
          adapterId={authorizationAdapter}
          onClose={() => setAuthorizationAdapter(null)}
          onRetry={() => {
            const adapterId = authorizationAdapter
            setAuthorizationAdapter(null)
            load(adapterId)
          }}
        />
      )}
    </div>
  )
}

function AuthorizationDialog({ adapter, adapterId, onClose, onRetry }: {
  adapter?: Adapter
  adapterId: string
  onClose: () => void
  onRetry: () => void
}) {
  const module = adapter ? kernelModuleFor(adapter) : undefined
  return (
    <Dialog
      footer={(
        <>
          <button className="button" onClick={onClose} type="button">Close</button>
          <button className="button button-primary" data-autofocus onClick={onRetry} type="button">Try again</button>
        </>
      )}
      icon={<LockKeyhole aria-hidden="true" className="text-warn" size={14} />}
      onClose={onClose}
      title="Permission required"
    >
      <div className="adp-auth-body">
        <p>Linux needs permission to start <code>{adapterId}</code>. VDS4E never asks for your password.</p>
        {module ? (
          <>
            <p>Run this command in a terminal on the Linux host, then try again.</p>
            <div className="adp-fix"><code>sudo modprobe {module}</code><CopyButton text={`sudo modprobe ${module}`} /></div>
          </>
        ) : adapter && <p>{adapterAccessHint(adapter)}.</p>}
      </div>
    </Dialog>
  )
}
