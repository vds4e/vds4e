import { ArrowLeftRight, AudioWaveform, BookCopy, Cpu, FileText, FlaskConical, LayoutDashboard, SlidersHorizontal, type LucideIcon } from 'lucide-react'

interface NavigationGroup {
  label?: string
  items: { to: string; label: string; icon: LucideIcon }[]
}

export const navigationGroups: NavigationGroup[] = [
  { items: [{ to: '/', label: 'Overview', icon: LayoutDashboard }] },
  {
    label: 'Workspace',
    items: [
      { to: '/devices', label: 'Devices', icon: Cpu },
      { to: '/adapters', label: 'Adapters', icon: SlidersHorizontal },
      { to: '/device-library', label: 'Device Library', icon: BookCopy },
    ],
  },
  {
    label: 'Test & debug',
    items: [
      { to: '/scenarios', label: 'Scenarios', icon: FlaskConical },
      { to: '/transactions', label: 'Transactions', icon: ArrowLeftRight },
      { to: '/waveform', label: 'Logic Analyzer', icon: AudioWaveform },
      { to: '/logs', label: 'Event Log', icon: FileText },
    ],
  },
]
