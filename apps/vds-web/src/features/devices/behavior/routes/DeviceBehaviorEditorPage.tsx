import { useCallback, useEffect, useRef, useState } from 'react'
import { useNavigate, useParams } from 'react-router-dom'

import { useApplyDeviceFlow, useDeviceFlow, useRemoveAppliedFlow } from '../../../../api/queries'
import { useConfirm } from '../../../../hooks/useConfirm'
import { downloadFile, jsonFileName } from '../../../../utils/download'
import { FlowEditorBoundary } from '../../../flows/components/FlowEditorBoundary'
import { FlowBreadcrumb, FlowNotice, type FlowNoticeState } from '../../../flows/components/FlowPageChrome'
import { serializeFlowDocument } from '../../../flows/serialization/flowDocument'
import { localFlowRepository } from '../../../flows/serialization/localFlowRepository'
import { useFlowStore } from '../../../flows/store/flowStore'
import { DeviceBehaviorEditor } from '../components/DeviceBehaviorEditor'
import { createDeviceBehaviorFlowDocument } from '../serialization/deviceBehaviorFlowDocument'
import { behaviorSettings, isAppliedFlow } from '../types/deviceBehaviorFlow'
import '../registry/deviceBehaviorRegistry'

export function DeviceBehaviorEditorPage() {
  const { deviceId, flowId } = useParams()
  const navigate = useNavigate()
  const packagedFlow = useDeviceFlow(deviceId)
  const applyFlow = useApplyDeviceFlow()
  const removeAppliedFlow = useRemoveAppliedFlow()
  const { confirm, confirmDialog } = useConfirm()
  const loaded = useRef<string | null>(null)
  const [notice, setNotice] = useState<FlowNoticeState | null>(null)
  useEffect(() => {
    const key = `${deviceId ?? 'unbound'}:${flowId ?? 'new'}`; if (loaded.current === key) return; loaded.current = key
    if (!flowId) { useFlowStore.getState().newDocument(createDeviceBehaviorFlowDocument({ deviceId })); useFlowStore.getState().setReadOnly(false); return }
    const local = localFlowRepository.load(flowId)
    const packageDocument = packagedFlow.data?.flow.id === flowId ? structuredClone(packagedFlow.data) : null
    if (deviceId && !local && packagedFlow.isPending) {
      loaded.current = null
      return
    }
    const document = local ?? packageDocument
    if (document && deviceId) {
      document.metadata = {
        ...document.metadata,
        behavior: { ...behaviorSettings(document), device_id: deviceId },
      }
      // Describes what the device runs, not this document.
      delete document.metadata.applied
    }
    if (document?.flow.kind === 'device_behavior') useFlowStore.getState().loadDocument(document, { readOnly: false })
    else {
      useFlowStore.getState().loadDocument(createDeviceBehaviorFlowDocument({ id: flowId, name: 'Recovered Device Behavior' }), { readOnly: false })
      const message = `${packagedFlow.error?.message ?? 'The behavior model was not found.'} Opened an empty draft; saving it hides the packaged model.`
      queueMicrotask(() => setNotice({ message, error: true }))
    }
  }, [deviceId, flowId, packagedFlow.data, packagedFlow.error, packagedFlow.isPending])
  const save = useCallback(() => {
    const state = useFlowStore.getState()
    if (state.readOnly) { setNotice({ message: 'Read-only documents cannot be saved.', error: true }); return null }
    let document
    try { document = state.saveLocally((next) => localFlowRepository.save(next)) } catch (error) {
      setNotice({ message: `Not saved: ${error instanceof Error ? error.message : 'the browser refused the write.'}`, error: true }); return null
    }
    setNotice({ message: `Saved behavior model revision ${document.flow.revision} in this browser.${deviceId ? ' The device keeps its current flow until you apply this one.' : ''}`, error: false })
    if (!flowId && deviceId) {
      navigate(`/devices/${encodeURIComponent(deviceId)}/flows/${encodeURIComponent(document.flow.id)}`, { replace: true })
    }
    return document
  }, [deviceId, flowId, navigate])
  const apply = () => {
    const document = save()
    if (!document || !deviceId) return
    applyFlow.mutate({ deviceId, flow: document }, {
      onSuccess: () => setNotice({ message: `${deviceId} restarted with revision ${document.flow.revision} of this flow.`, error: false }),
      onError: (error) => setNotice({ message: `Saved in this browser, but not applied: ${error.message}`, error: true }),
    })
  }
  const restore = async () => {
    if (!deviceId) return
    const confirmed = await confirm({
      title: 'Restore packaged flow?',
      body: <p>The server drops the applied flow and restarts <code>{deviceId}</code>. The flow in this editor is kept.</p>,
      confirmLabel: 'Restore',
    })
    if (!confirmed) return
    removeAppliedFlow.mutate(deviceId, {
      onSuccess: () => setNotice({ message: `${deviceId} restarted with its packaged behavior.`, error: false }),
      onError: (error) => setNotice({ message: `Packaged behavior not restored: ${error.message}`, error: true }),
    })
  }
  const exportFlow = useCallback(() => { const document = useFlowStore.getState().document; downloadFile(serializeFlowDocument(document), jsonFileName(document.flow.name)) }, [])
  const importFlow = useCallback(async (file: File) => {
    const before = structuredClone(useFlowStore.getState().document)
    const result = useFlowStore.getState().importJson(await file.text())
    if (result.ok && useFlowStore.getState().document.flow.kind !== 'device_behavior') {
      useFlowStore.getState().loadDocument(before); setNotice({ message: 'Import rejected: this file is not a behavior model.', error: true }); return
    }
    setNotice({ message: result.ok ? 'Device behavior imported.' : result.error, error: !result.ok })
  }, [])
  return (
    <div className="page flow-page device-behavior-page">
      <FlowEditorBoundary>
        <DeviceBehaviorEditor
          applying={applyFlow.isPending || removeAppliedFlow.isPending}
          canApply={Boolean(deviceId)}
          context={<FlowBreadcrumb deviceId={deviceId} section="Device behavior" sectionPath="flows" />}
          notice={<FlowNotice notice={notice} onDismiss={() => setNotice(null)} />}
          onApply={apply}
          onExport={exportFlow}
          onImport={importFlow}
          onNotice={(message, error = false) => setNotice({ message, error })}
          onRestore={isAppliedFlow(packagedFlow.data) ? () => void restore() : undefined}
          onSave={save}
        />
      </FlowEditorBoundary>
      {confirmDialog}
    </div>
  )
}
