import { useState } from 'react'

import { useConfirm } from '../../hooks/useConfirm'
import { localFlowRepository } from '../flows/serialization/localFlowRepository'
import { ScenariosPage } from './scenarios/ScenariosPage'

export function DeviceScenarios({ deviceId, inspectorTarget }: { deviceId: string; inspectorTarget?: Element | null }) {
  const [, setLocalRevision] = useState(0)
  const { confirm, confirmDialog } = useConfirm()
  const localScenarios = localFlowRepository.list().filter((item) => {
    if (item.kind !== 'scenario') return false
    const document = localFlowRepository.load(item.id)
    if (!document) return false
    const settings = document.metadata.scenario
    const metadataDevice = settings && typeof settings === 'object' && !Array.isArray(settings) ? settings.device_id : undefined
    return metadataDevice === deviceId || document.nodes.some((node) => node.data.device_id === deviceId)
  })

  const deleteDraft = async (id: string, name: string) => {
    const confirmed = await confirm({
      title: 'Delete draft?',
      body: <p><strong>{name}</strong> is stored only in this browser and cannot be restored.</p>,
      confirmLabel: 'Delete draft',
    })
    if (confirmed && localFlowRepository.remove(id)) setLocalRevision((revision) => revision + 1)
  }

  return (
    <>
      <ScenariosPage
        deviceId={deviceId}
        embedded
        inspectorTarget={inspectorTarget}
        localScenarios={localScenarios}
        onDeleteDraft={(id, name) => void deleteDraft(id, name)}
      />
      {confirmDialog}
    </>
  )
}
