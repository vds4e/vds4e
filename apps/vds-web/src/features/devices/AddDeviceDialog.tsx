import { Cpu } from 'lucide-react'
import { useState } from 'react'
import { Link } from 'react-router-dom'

import { useCreateDevice, useDeviceTemplates } from '../../api/queries'
import { BusTag } from '../../components/BusTag'
import { Dialog } from '../../components/Dialog'
import type { DeviceTemplate } from '../../types/api'
import { busLabel } from '../adapters/adapterModel'
import { SetupSteps } from './SetupSteps'
import { DeviceConnectionDialog } from './DeviceConnectionDialog'

interface AddDeviceDialogProps {
  deviceIds: string[]
  onClose: () => void
  onView: (id: string) => void
}

function suggestId(templateId: string, ids: string[]) {
  const stem = templateId.replace(/-\d+$/, '').replace(/[^A-Za-z0-9._-]/g, '-').replace(/^[^A-Za-z0-9]+/, '').slice(0, 56) || 'device'
  let n = 1
  while (ids.includes(`${stem}-${n}`)) n += 1
  return `${stem}-${n}`
}

export function AddDeviceDialog({ deviceIds, onClose, onView }: AddDeviceDialogProps) {
  const templates = useDeviceTemplates()
  const create = useCreateDevice()
  const [bus, setBus] = useState('')
  const [selectedId, setSelectedId] = useState('')
  const [model, setModel] = useState<DeviceTemplate>()
  const [deviceId, setDeviceId] = useState('')
  const choices = (templates.data ?? []).filter((item) => !bus || item.bus === bus)
  const selected = choices.find((item) => item.id === selectedId) ?? choices[0]
  const error = !/^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$/.test(deviceId)
    ? 'Start with a letter or number. Use only letters, numbers, dots, underscores and hyphens.'
    : deviceIds.includes(deviceId) ? 'This ID is already in use.' : undefined

  if (create.data) {
    const device = create.data
    return <DeviceConnectionDialog device={device} onView={() => onView(device.id)} />
  }

  return (
    <Dialog
      key={model ? 'configure' : 'model'}
      className="dv-add-dialog"
      closeDisabled={create.isPending}
      footer={(
        <>
          <button className="button" disabled={create.isPending} onClick={() => {
            if (!model) return onClose()
            create.reset()
            setModel(undefined)
          }} type="button">{model ? 'Back' : 'Cancel'}</button>
          <button className="button button-primary" disabled={model ? Boolean(error) || create.isPending : !selected} form="add-device-form" type="submit">
            {create.isPending ? 'Creating…' : model ? 'Create device' : 'Next'}
          </button>
        </>
      )}
      icon={<Cpu aria-hidden="true" size={16} />}
      onClose={onClose}
      title="Add Device"
    >
      <form className="dv-add-fields" id="add-device-form" onSubmit={(event) => {
        event.preventDefault()
        if (model) {
          if (!error && !create.isPending) create.mutate({ template_id: model.id, device_id: deviceId })
        } else if (selected) {
          setDeviceId(suggestId(selected.id, deviceIds))
          setModel(selected)
        }
      }}>
        <SetupSteps step={model ? 1 : 0} />
        {model ? (
          <>
            <h3><BusTag bus={model.bus} /> {model.name}</h3>
            <label className="field">
              <span>Device ID</span>
              <input aria-label="Device ID" aria-describedby="device-id-help" aria-invalid={Boolean(error)} className="mono" data-autofocus
                disabled={create.isPending} maxLength={64} onChange={(event) => setDeviceId(event.target.value)} spellCheck={false} value={deviceId} />
            </label>
            <p id="device-id-help" className={error ? 'text-err' : 'dim'}>{error ?? 'Use this unique name to find your device in the workbench.'}</p>
            <p>Creating a virtual device starts the simulation. You can connect it to Linux in the next step or skip that step.</p>
            {create.error && <p className="inline-alert error" role="alert">{create.error.message}</p>}
          </>
        ) : (
          <>
            <div className="dv-add-row">
              <h3>Choose a device model</h3>
              <select aria-label="Bus type" data-autofocus onChange={(event) => setBus(event.target.value)} value={bus}>
                <option value="">All buses</option>
                {[...new Set(templates.data?.map((item) => item.bus))].map((type) => <option key={type} value={type}>{busLabel(type)}</option>)}
              </select>
            </div>
            {templates.isPending && <p role="status">Loading models…</p>}
            {templates.isError && <p role="alert">{templates.error.message} <button className="button" type="button" onClick={() => void templates.refetch()}>Retry</button></p>}
            {templates.isSuccess && !choices.length && <p>No models available. <Link className="inline-link" to="/device-library">Open Device Library</Link></p>}
            <div role="radiogroup" aria-label="Device model" className="dv-add-models">
              {choices.map((item) => (
                <label key={item.id}>
                  <input checked={selected?.id === item.id} name="model" onChange={() => setSelectedId(item.id)} type="radio" />
                  <span>{item.name}<small className="mono">{item.id}</small></span>
                  <BusTag bus={item.bus} />
                </label>
              ))}
            </div>
          </>
        )}
      </form>
    </Dialog>
  )
}
