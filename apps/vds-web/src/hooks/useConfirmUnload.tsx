import type { Adapter } from '../types/api'
import { useConfirm } from './useConfirm'

/** Asks before removing device nodes that a running application may have open. */
export function useConfirmUnload() {
  const { confirm, confirmDialog } = useConfirm()
  const confirmUnload = async (adapter: Adapter) => {
    // Without a running helper there is no node an application could lose. A
    // failed adapter may still have some.
    if (adapter.state !== 'loaded' && adapter.daemon_pids.length === 0) return true
    if (adapter.bindings.length === 0) return true
    const paths = [...new Set(adapter.bindings.map((binding) => binding.device_path))]
    return confirm({
      title: 'Unload adapter?',
      body: <p><code>{paths.join(', ')}</code> will disappear, and applications using it lose their connection. The attached devices keep their contents.</p>,
      confirmLabel: 'Unload adapter',
    })
  }
  return { confirmUnload, confirmDialog }
}
