import { Check } from 'lucide-react'

export function SetupSteps({ step }: { step: number }) {
  return (
    <ol className="dv-add-steps" aria-label="Device setup">
      {['Model', 'Configure', 'Connect', 'Ready'].map((title, i) => (
        <li key={title} aria-current={step === i ? 'step' : undefined}>
          <span>{step > i ? <Check aria-hidden="true" size={12} /> : i + 1}</span>
          {title}
        </li>
      ))}
    </ol>
  )
}
