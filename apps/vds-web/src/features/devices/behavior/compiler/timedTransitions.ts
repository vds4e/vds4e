import type { FlowDocument, FlowEdgeDocument } from '../../../flows/types/flow'
import { ACTIVE_BEHAVIOR_NODE_KINDS, BEHAVIOR_SIGNAL_EDGE } from '../types/deviceBehaviorFlow'

export interface TimedTransition {
  /** Signal edge from the timing node to the state it starts. */
  edge: FlowEdgeDocument
  /** States whose signals reach the timing node. */
  sources: string[]
}

/** The runtime event a timing node sends when it starts a state. */
export function timerEvent(nodeId: string) {
  return `signal:${nodeId}`
}

/** State changes drawn as State → timing node → State, in stable order. */
export function timedTransitions(document: FlowDocument): TimedTransition[] {
  const states = new Set(document.nodes.filter((node) => ACTIVE_BEHAVIOR_NODE_KINDS.has(node.kind)).map((node) => node.id))
  const signals = document.edges.filter((edge) => edge.kind === BEHAVIOR_SIGNAL_EDGE)
  const sourcesOf = (nodeId: string) => {
    const seen = new Set<string>()
    const visit = (id: string) => signals.filter((edge) => edge.target === id && !seen.has(edge.source)).forEach((edge) => {
      seen.add(edge.source)
      if (!states.has(edge.source)) visit(edge.source)
    })
    visit(nodeId)
    return [...seen].filter((id) => states.has(id)).sort()
  }
  return signals
    .filter((edge) => states.has(edge.target))
    .map((edge) => ({ edge, sources: sourcesOf(edge.source) }))
    .sort((left, right) => (left.edge.source < right.edge.source ? -1 : left.edge.source > right.edge.source ? 1 : 0))
}
