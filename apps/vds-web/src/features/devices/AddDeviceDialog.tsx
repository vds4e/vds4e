import { Plus } from 'lucide-react'
import { type FormEvent, useState } from 'react'

import { Dialog } from '../../components/Dialog'
import type { CreateDeviceInput, DeviceTemplate } from '../../types/api'

interface AddDeviceDialogProps {
  defaultDeviceId: string
  errorMessage?: string
  isCreating: boolean
  isLoadingTemplates: boolean
  onClose: () => void
  onSubmit: (input: CreateDeviceInput) => void
  templates: DeviceTemplate[]
}

const deviceIdPattern = /^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$/
const busTypes = ['gpio', 'spi', 'i2c', 'qspi', 'uart', 'ethernet'] as const

export function AddDeviceDialog({
  defaultDeviceId,
  errorMessage,
  isCreating,
  isLoadingTemplates,
  onClose,
  onSubmit,
  templates,
}: AddDeviceDialogProps) {
  const [deviceId, setDeviceId] = useState(defaultDeviceId)
  const [busType, setBusType] = useState('')
  const [templateId, setTemplateId] = useState('')
  const effectiveTemplateId = templates.some((template) => template.id === templateId)
    ? templateId
    : templates[0]?.id || ''
  const selectedTemplate = templates.find((template) => template.id === effectiveTemplateId)
  const effectiveBusType = busType || selectedTemplate?.bus.toLowerCase() || 'spi'
  const availableBusTypes = new Set(templates.map((template) => template.bus.toLowerCase()))
  const idError = deviceId.length > 0 && !deviceIdPattern.test(deviceId)
    ? 'Use 1–64 letters, numbers, dots, underscores or hyphens.'
    : undefined
  const canSubmit = Boolean(effectiveTemplateId && deviceId && !idError && !isCreating)

  const submit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault()
    if (!canSubmit) return
    onSubmit({ template_id: effectiveTemplateId, device_id: deviceId })
  }

  return (
    <Dialog
      className="dv-add-dialog"
      closeDisabled={isCreating}
      footer={(
        <>
          <button className="button" disabled={isCreating} onClick={onClose} type="button">Cancel</button>
          <button className="button button-primary" disabled={!canSubmit} form="add-device-form" type="submit">
            <Plus aria-hidden="true" size={13} /> {isCreating ? 'Creating…' : 'Create Instance'}
          </button>
        </>
      )}
      onClose={onClose}
      subtitle="new runtime instance from a configured model"
      title="Add Device"
    >
      <form className="dv-add-fields" id="add-device-form" onSubmit={submit}>
        <label className="field">
          <span>Bus type</span>
          <select
            aria-label="Bus type"
            onChange={(event) => {
              setBusType(event.target.value)
              const matchingTemplate = templates.find(
                (template) => template.bus.toLowerCase() === event.target.value,
              )
              setTemplateId(matchingTemplate?.id ?? '')
            }}
            value={effectiveBusType}
          >
            {busTypes.map((bus) => (
              <option disabled={!availableBusTypes.has(bus)} key={bus} value={bus}>{bus.toUpperCase()}</option>
            ))}
          </select>
        </label>

        <label className="field">
          <span>Device model</span>
          <select
            aria-label="Device model"
            disabled={isLoadingTemplates || templates.length === 0}
            onChange={(event) => {
              setTemplateId(event.target.value)
              const template = templates.find((item) => item.id === event.target.value)
              setBusType(template?.bus.toLowerCase() ?? '')
            }}
            value={effectiveTemplateId}
          >
            {isLoadingTemplates && <option value="">Loading configured models…</option>}
            {!isLoadingTemplates && templates.length === 0 && <option value="">No configured models</option>}
            {templates.map((template) => (
              <option key={template.id} value={template.id}>{template.name} · {template.bus.toUpperCase()}</option>
            ))}
          </select>
        </label>

        <div className="field dv-add-wide">
          <label className="field-label" htmlFor="new-device-id">Device instance ID</label>
          <input
            aria-describedby={idError ? 'device-id-error' : 'device-id-help'}
            aria-invalid={Boolean(idError)}
            data-autofocus
            className="mono"
            id="new-device-id"
            maxLength={64}
            onChange={(event) => setDeviceId(event.target.value)}
            placeholder="spi-flash-1"
            spellCheck={false}
            value={deviceId}
          />
          {idError
            ? <small className="text-err" id="device-id-error">{idError}</small>
            : <small id="device-id-help">Must be unique in the current environment.</small>}
        </div>

        <p className="inline-alert info dv-add-wide">
          Creates an in-memory runtime instance. Attach it to an adapter in Configuration to expose a Linux device node.
        </p>

        {errorMessage && <p className="inline-alert error dv-add-wide" role="alert">{errorMessage}</p>}
      </form>
    </Dialog>
  )
}
