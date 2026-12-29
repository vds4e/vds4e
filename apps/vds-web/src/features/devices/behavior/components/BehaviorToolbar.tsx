import { Braces, CheckCircle2, FlaskConical, PackageOpen, Upload } from 'lucide-react'

export function BehaviorToolbar({ onValidate, onPreview, onTest, onApply, onRestore, canApply, applying, testing }: {
  onValidate: () => void
  onPreview: () => void
  onTest: () => void
  onApply: () => void
  /** Present when the device runs an applied flow instead of its packaged one. */
  onRestore?: () => void
  canApply: boolean
  applying: boolean
  testing: boolean
}) {
  return <>
    <button aria-label="Validate" className="button" onClick={onValidate} title="Validate behavior model" type="button"><CheckCircle2 size={14} /><span className="flow-button-label">Validate</span></button>
    <button aria-label="Compile" className="button" onClick={onPreview} title="Compile preview" type="button"><Braces size={14} /><span className="flow-button-label">Compile</span></button>
    <button aria-label="Test" aria-pressed={testing} className="button" onClick={onTest} title="Observe the runtime device on the canvas" type="button"><FlaskConical size={14} /><span className="flow-button-label">Test</span></button>
    <button aria-label="Apply to device" className="button" disabled={!canApply || applying} onClick={onApply} title={canApply ? 'Save this flow and restart the device with it' : 'Open the editor from a device to apply its flow'} type="button"><Upload size={14} /><span className="flow-button-label">{applying ? 'Applying…' : 'Apply to device'}</span></button>
    {onRestore && <button aria-label="Restore packaged flow" className="button" disabled={applying} onClick={onRestore} title="Restart the device with the flow from its package" type="button"><PackageOpen size={14} /><span className="flow-button-label">Restore packaged</span></button>}
  </>
}
