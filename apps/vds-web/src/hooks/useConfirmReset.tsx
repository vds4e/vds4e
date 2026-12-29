import { useConfirm } from './useConfirm'

/** The question asked wherever a device can be reset. */
export function useConfirmReset() {
  const { confirm, confirmDialog } = useConfirm()
  const confirmReset = (deviceId: string) => confirm({
    title: 'Reset device?',
    body: <p>Register values, line levels and the current state of <code>{deviceId}</code> return to their start values. Memory contents are kept.</p>,
    confirmLabel: 'Reset device',
  })
  return { confirmReset, confirmDialog }
}
