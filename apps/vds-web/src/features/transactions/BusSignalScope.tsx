import { Download } from 'lucide-react'
import type { WheelEvent } from 'react'
import { useLayoutEffect, useRef, useState } from 'react'
import { BIT_NS, gpioLevels, hex, spiSlots, synthesizeTransaction, type SignalLane, type TransactionSignals } from '../waveform/busSignals'
import type { DigitalLogicLevel } from '../waveform/types'
import type { LiveTransaction } from './transactionModel'
import { supportsSignalScope } from './signalScopeSupport'
import { downloadSvgRegionAsPng } from './svgSnapshot'

interface BusSignalScopeProps {
  transaction: LiveTransaction
  gpioControllerIndex?: number
  /** From the adapter binding; transactions do not carry it. */
  i2cAddress?: number
}

const LABEL_WIDTH = 66
const IDLE_WIDTH = 18
const MIN_CLOCK_WIDTH = 12
const MIN_HORIZONTAL_SCALE = 0.08
const MAX_HORIZONTAL_SCALE = 4
const SVG_HEIGHT = 232
const GPIO_ROW_HEIGHT = 15

/** Trace of one signal, from the lane labels to the right edge. */
function lanePath(
  lane: SignalLane,
  timeToX: (timeNs: number) => number,
  width: number,
  highY: number,
  lowY: number,
) {
  const levelY = (level: DigitalLogicLevel) => level === -1 ? (highY + lowY) / 2 : level ? highY : lowY
  let y = levelY(lane.idle)
  let path = `M ${LABEL_WIDTH} ${y}`
  for (const { timeNs, value } of lane.samples) {
    const nextY = levelY(value)
    if (nextY === y) continue
    const x = timeToX(timeNs)
    path += ` L ${x} ${y} L ${x} ${nextY}`
    y = nextY
  }
  return `${path} L ${width} ${y}`
}

function dataHexagon(x: number, y: number, dataWidth: number) {
  const left = x + 1
  const right = x + dataWidth - 1
  const bevel = 7
  // Match the data-cell height to the SCLK amplitude (106 - 82 = 24 px).
  const halfHeight = 12
  return [
    `${left},${y}`,
    `${left + bevel},${y - halfHeight}`,
    `${right - bevel},${y - halfHeight}`,
    `${right},${y}`,
    `${right - bevel},${y + halfHeight}`,
    `${left + bevel},${y + halfHeight}`,
  ].join(' ')
}

function downloadVisibleDiagram(
  scroll: HTMLDivElement | null,
  sourceSvg: SVGSVGElement | null,
  width: number,
  height: number,
  fileName: string,
) {
  if (!scroll || !sourceSvg) return
  const captureWidth = Math.max(1, Math.min(scroll.clientWidth, width - scroll.scrollLeft))
  downloadSvgRegionAsPng(sourceSvg, { x: scroll.scrollLeft, width: captureWidth, height }, fileName)
}

function SpiTimingDiagram({ signals, transaction }: { signals: TransactionSignals; transaction: LiveTransaction }) {
  const scrollRef = useRef<HTMLDivElement>(null)
  const svgRef = useRef<SVGSVGElement>(null)
  const [availableWidth, setAvailableWidth] = useState(0)
  const [horizontalScale, setHorizontalScale] = useState(1)

  useLayoutEffect(() => {
    const element = scrollRef.current
    if (!element) return

    const updateWidth = () => setAvailableWidth(element.clientWidth)
    updateWidth()

    if (typeof ResizeObserver === 'undefined') return
    const observer = new ResizeObserver(updateWidth)
    observer.observe(element)
    return () => observer.disconnect()
  }, [])

  const [cs, sclk, mosi, miso] = signals.lanes
  const { count: byteCount, responseOffset } = spiSlots(transaction.request.length, transaction.response.length)
  const bitCount = byteCount * 8
  const activeStart = LABEL_WIDTH + IDLE_WIDTH
  const horizontalUnits = (signals.endNs - signals.startNs) / BIT_NS.spi
  const expandableWidth = Math.max(availableWidth - LABEL_WIDTH - IDLE_WIDTH * 2, 0)
  const baseClockWidth = byteCount < 5
    ? Math.max(MIN_CLOCK_WIDTH, expandableWidth / horizontalUnits)
    : MIN_CLOCK_WIDTH
  const clockWidth = baseClockWidth * horizontalScale
  const byteDataWidth = clockWidth * 8
  const timeToX = (timeNs: number) => activeStart + ((timeNs - signals.startNs) / BIT_NS.spi) * clockWidth
  // Transmitted and received bytes share the byte slots.
  const slotStarts = Array.from({ length: byteCount }, (_, slot) => timeToX(
    (slot < mosi.packets.length ? mosi.packets[slot] : miso.packets[slot - responseOffset]).startTimeNs,
  ))
  const activeEnd = timeToX(cs.packets[1].startTimeNs)
  const width = activeEnd + IDLE_WIDTH
  const csHigh = 38
  const csLow = 58
  const clockHigh = 82
  const clockLow = 106
  const mosiY = 153
  const misoY = 201

  const handleWheel = (event: WheelEvent<HTMLDivElement>) => {
    if (!event.shiftKey) return
    event.preventDefault()
    const factor = Math.exp(-event.deltaY * 0.002)
    setHorizontalScale(current => Math.min(MAX_HORIZONTAL_SCALE, Math.max(MIN_HORIZONTAL_SCALE, current * factor)))
  }

  const downloadPng = () => {
    downloadVisibleDiagram(scrollRef.current, svgRef.current, width, SVG_HEIGHT, `spi-timing-${byteCount}-bytes.png`)
  }

  return (
    <div className="spi-timing-frame">
      <div className="spi-timing-scroll" onWheel={handleWheel} ref={scrollRef}>
        <svg
          aria-label={`SPI timing diagram with ${byteCount} bytes and ${bitCount} clock cycles`}
          className="spi-timing-svg"
          height={SVG_HEIGHT}
          ref={svgRef}
          role="img"
          viewBox={`0 0 ${width} ${SVG_HEIGHT}`}
          width={width}
        >
        <rect className="spi-timing-background" height={SVG_HEIGHT} width={width} />

        <g className="spi-timing-grid">
          {slotStarts.map((byteStart, byte) => {
            const byteEnd = byteStart + byteDataWidth
            return <g key={byteStart}>
              {Array.from({ length: 9 }, (__, bit) => {
                const x = byteStart + bit * clockWidth
                return <line className={bit === 0 || bit === 8 ? 'byte-boundary' : 'bit-boundary'} key={x} x1={x} x2={x} y1="20" y2="221" />
              })}
              {byte < byteCount - 1 && <rect className="clock-gap" height="201" width={slotStarts[byte + 1] - byteEnd} x={byteEnd} y="20" />}
            </g>
          })}
        </g>

        <g className="spi-clock-axis">
          {[...slotStarts, activeEnd].map((x, byte) => <text key={x} x={x} y="14">{byte * 8}</text>)}
          <text className="axis-unit" x={LABEL_WIDTH - 7} y="14">CLK #</text>
        </g>

        <g className="spi-lane-labels">
          <text className="lane-cs" x="9" y={csLow}>/CS</text>
          <text className="lane-clock" x="9" y={clockLow}>SCLK</text>
          <text className="lane-mosi" x="9" y={mosiY + 4}>MOSI</text>
          <text className="lane-miso" x="9" y={misoY + 4}>MISO</text>
        </g>

        <path
          className="spi-trace spi-trace-cs"
          d={lanePath(cs, timeToX, width, csHigh, csLow)}
        />
        <path
          className="spi-trace spi-trace-clock"
          d={lanePath(sclk, timeToX, width, clockHigh, clockLow)}
        />

        <line className="spi-data-low mosi" x1={LABEL_WIDTH} x2={width} y1={mosiY} y2={mosiY} />
        {transaction.request.map((byte, index) => {
          const x = slotStarts[index]
          const label = index === 0 ? `OP ${hex(byte)}` : hex(byte)
          return (
            <g className="spi-byte spi-byte-mosi" key={`mosi-${index}`}>
              <title>{`MOSI byte ${index}: 0x${hex(byte)} · ${byte.toString(2).padStart(8, '0')} · clocks ${index * 8}–${index * 8 + 7}`}</title>
              <polygon points={dataHexagon(x, mosiY, byteDataWidth)} />
              <text x={x + byteDataWidth / 2} y={mosiY + 4}>{label}</text>
            </g>
          )
        })}

        <line className="spi-data-low miso" x1={LABEL_WIDTH} x2={width} y1={misoY} y2={misoY} />
        {transaction.response.map((byte, index) => {
          const byteIndex = responseOffset + index
          const x = slotStarts[byteIndex]
          return (
            <g className="spi-byte spi-byte-miso" key={`miso-${index}`}>
              <title>{`MISO byte ${index}: 0x${hex(byte)} · ${byte.toString(2).padStart(8, '0')} · clocks ${byteIndex * 8}–${byteIndex * 8 + 7}`}</title>
              <polygon points={dataHexagon(x, misoY, byteDataWidth)} />
              <text x={x + byteDataWidth / 2} y={misoY + 4}>{hex(byte)}</text>
            </g>
          )
        })}

        <g className="spi-active-window">
          <line x1={activeStart} x2={activeEnd} y1="226" y2="226" />
          <text x={(activeStart + activeEnd) / 2} y="224">{`${byteCount} bytes · ${bitCount} clocks`}</text>
        </g>
        </svg>
      </div>
      <button
        aria-label="Download visible timing diagram as PNG"
        className="spi-timing-download"
        onClick={downloadPng}
        title="Download visible timing diagram as PNG"
        type="button"
      >
        <Download aria-hidden="true" size={12} />
        PNG
      </button>
    </div>
  )
}

type DecodedBus = 'i2c' | 'uart' | 'gpio' | 'can'
function gpioRowsPerBankLabel(lineCount: number) {
  const first = Math.ceil(lineCount / 2)
  return `${first}/${lineCount - first}`
}

function ProtocolTimingDiagram({
  bus,
  gpioControllerIndex,
  signals,
  transaction,
}: {
  bus: DecodedBus
  gpioControllerIndex?: number
  signals: TransactionSignals
  transaction: LiveTransaction
}) {
  const { gpioOutputLines, request, response } = transaction
  const scrollRef = useRef<HTMLDivElement>(null)
  const svgRef = useRef<SVGSVGElement>(null)
  const [availableWidth, setAvailableWidth] = useState(0)
  const [horizontalScale, setHorizontalScale] = useState(1)

  useLayoutEffect(() => {
    const element = scrollRef.current
    if (!element) return
    const updateWidth = () => setAvailableWidth(element.clientWidth)
    updateWidth()
    if (typeof ResizeObserver === 'undefined') return
    const observer = new ResizeObserver(updateWidth)
    observer.observe(element)
    return () => observer.disconnect()
  }, [])

  const gpioValues = gpioLevels(transaction)
  const gpioLineCount = gpioValues.length
  const byteCount = request.length + response.length
  const unitCount = bus === 'gpio' ? 1 : (signals.endNs - signals.startNs) / BIT_NS[bus]
  const minUnitWidth = bus === 'gpio' ? 64 : MIN_CLOCK_WIDTH
  const expandableWidth = Math.max(availableWidth - LABEL_WIDTH - IDLE_WIDTH * 2, 0)
  const baseUnitWidth = byteCount < 5
    ? Math.max(minUnitWidth, expandableWidth / unitCount)
    : minUnitWidth
  const unitWidth = baseUnitWidth * horizontalScale
  const activeStart = LABEL_WIDTH + IDLE_WIDTH
  const activeEnd = activeStart + unitCount * unitWidth
  const width = activeEnd + IDLE_WIDTH
  const timeToX = (timeNs: number) => activeStart + ((timeNs - signals.startNs) / (signals.endNs - signals.startNs)) * (activeEnd - activeStart)
  const gpioRowsPerBank = Math.ceil(gpioLineCount / 2)
  const gpioSummaryY = 32 + gpioRowsPerBank * GPIO_ROW_HEIGHT
  const svgHeight = bus === 'gpio' ? Math.max(SVG_HEIGHT, gpioSummaryY + 14) : SVG_HEIGHT

  const handleWheel = (event: WheelEvent<HTMLDivElement>) => {
    if (!event.shiftKey) return
    event.preventDefault()
    const factor = Math.exp(-event.deltaY * 0.002)
    setHorizontalScale(current => Math.min(MAX_HORIZONTAL_SCALE, Math.max(MIN_HORIZONTAL_SCALE, current * factor)))
  }

  const downloadPng = () => {
    downloadVisibleDiagram(
      scrollRef.current,
      svgRef.current,
      width,
      svgHeight,
      bus === 'gpio'
        ? `gpio-timing-${gpioLineCount}-lines.png`
        : `${bus}-timing-${byteCount}-bytes.png`,
    )
  }

  // Address and data frames that are on the wire; a refused transfer ends early.
  const i2cFrames = signals.packets.filter((packet) => packet.type === 'address' || packet.type === 'data')
  const i2cDataBytes = i2cFrames.filter((packet) => packet.type === 'data').length

  const renderI2c = () => {
    const sclHigh = 48
    const sclLow = 72
    const sdaHigh = 101
    const sdaLow = 125
    const decodeY = 174
    const [scl, sda] = signals.lanes
    const acks = sda.packets.filter((packet) => packet.type === 'ack' || packet.type === 'nack')
    const conditions = sda.packets.filter((packet) => packet.type === 'start' || packet.type === 'stop')
    const firstRead = i2cFrames.length - response.length

    return <>
      <g className="protocol-grid i2c-grid">
        {i2cFrames.map((frame) => Array.from({ length: 10 }, (_, boundary) => {
          const x = timeToX(frame.startTimeNs) + boundary * unitWidth
          return <line className={boundary === 0 || boundary === 9 ? 'frame-boundary' : ''} key={`${frame.id}-${boundary}`} x1={x} x2={x} y1="21" y2="219" />
        }))}
      </g>
      <g className="protocol-axis">
        <text className="axis-unit" x={LABEL_WIDTH - 7} y="14">I2C</text>
        {conditions.map((packet) => <text key={packet.id} x={timeToX((packet.startTimeNs + packet.endTimeNs) / 2)} y="14">{packet.label}</text>)}
      </g>
      <g className="protocol-lane-labels">
        <text className="lane-i2c-clock" x="9" y={sclLow}>SCL</text>
        <text className="lane-i2c-data" x="9" y={sdaLow}>SDA</text>
        <text className="lane-decode" x="9" y={decodeY + 4}>DATA</text>
      </g>
      <path className="protocol-trace i2c-clock-trace" d={lanePath(scl, timeToX, width, sclHigh, sclLow)} />
      <path className="protocol-trace i2c-data-trace" d={lanePath(sda, timeToX, width, sdaHigh, sdaLow)} />
      {i2cFrames.map((frame, index) => {
        const x = timeToX(frame.startTimeNs)
        const direction = index >= firstRead ? 'rx' : 'tx'
        const ack = acks[index]
        return <g className={`protocol-byte protocol-byte-${direction}`} key={frame.id}>
          <title>{`${frame.detail} · MSB first · ${ack.label}: ${ack.detail}`}</title>
          <polygon points={dataHexagon(x, decodeY, unitWidth * 8)} />
          <text x={x + unitWidth * 4} y={decodeY + 4}>{frame.type === 'address' ? frame.label : `${direction.toUpperCase()} ${frame.hex}`}</text>
          <text className={`ack-label${ack.type === 'nack' ? ' nack' : ''}`} x={x + unitWidth * 8.5} y={decodeY + 4}>{ack.type === 'nack' ? 'N' : 'A'}</text>
        </g>
      })}
      <g className="protocol-summary">
        <line x1={activeStart} x2={activeEnd} y1="226" y2="226" />
        <text x={(activeStart + activeEnd) / 2} y="224">{`${i2cDataBytes} bytes · ${i2cFrames.length * 9} SCL pulses`}</text>
      </g>
    </>
  }

  const renderUart = () => {
    const txHigh = 63
    const txLow = 87
    const rxHigh = 151
    const rxLow = 175
    const [tx, rx] = signals.lanes
    const frames = signals.packets.filter((packet) => packet.type === 'data').map((packet, index) => ({
      packet,
      direction: index < request.length ? 'tx' as const : 'rx' as const,
      x: timeToX(packet.startTimeNs) - unitWidth,
    }))

    return <>
      <g className="protocol-grid uart-grid">
        {frames.map(({ packet, x: frameStart }) => Array.from({ length: 11 }, (_, boundary) => {
          const x = frameStart + boundary * unitWidth
          return <line className={boundary === 0 || boundary === 10 ? 'frame-boundary' : ''} key={`${packet.id}-${boundary}`} x1={x} x2={x} y1="21" y2="219" />
        }))}
      </g>
      <g className="protocol-axis">
        <text className="axis-unit" x={LABEL_WIDTH - 7} y="14">8N1</text>
        {frames.map(({ packet, direction, x }) => <text className={`axis-${direction}`} key={packet.id} x={x + unitWidth * 5} y="14">{`${direction.toUpperCase()} ${packet.hex}`}</text>)}
      </g>
      <g className="protocol-lane-labels">
        <text className="lane-uart-tx" x="9" y={txLow}>TX</text>
        <text className="lane-uart-rx" x="9" y={rxLow}>RX</text>
      </g>
      <path className="protocol-trace uart-tx-trace" d={lanePath(tx, timeToX, width, txHigh, txLow)} />
      <path className="protocol-trace uart-rx-trace" d={lanePath(rx, timeToX, width, rxHigh, rxLow)} />
      {frames.map(({ packet, direction, x }) => {
        const y = direction === 'tx' ? 111 : 199
        return <g className={`uart-frame-label frame-${direction}`} key={packet.id}>
          <text x={x + unitWidth * .5} y={y}>S</text>
          <text x={x + unitWidth * 5} y={y}>D0…D7</text>
          <text x={x + unitWidth * 9.5} y={y}>P</text>
        </g>
      })}
      <g className="protocol-summary">
        <line x1={activeStart} x2={activeEnd} y1="226" y2="226" />
        <text x={(activeStart + activeEnd) / 2} y="224">{`${byteCount} frames · start + 8 data (LSB first) + stop`}</text>
      </g>
    </>
  }

  const renderCan = () => {
    const txHigh = 63
    const txLow = 87
    const rxHigh = 151
    const rxLow = 175
    const decodeY = 119
    const [tx, rx] = signals.lanes

    return <>
      <g className="protocol-axis">
        <text className="axis-unit" x={LABEL_WIDTH - 7} y="14">CAN</text>
      </g>
      <g className="protocol-lane-labels">
        <text className="lane-can-tx" x="9" y={txLow}>CAN_TX</text>
        <text className="lane-can-rx" x="9" y={rxLow}>CAN_RX</text>
      </g>
      <path className="protocol-trace can-tx-trace" d={lanePath(tx, timeToX, width, txHigh, txLow)} />
      <path className="protocol-trace can-rx-trace" d={lanePath(rx, timeToX, width, rxHigh, rxLow)} />
      {tx.packets.map((packet) => {
        const x = timeToX(packet.startTimeNs)
        const cellWidth = timeToX(packet.endTimeNs) - x
        return <g className="protocol-byte protocol-byte-tx" key={packet.id}>
          <title>{packet.detail}</title>
          {cellWidth > 16 && <polygon points={dataHexagon(x, decodeY, cellWidth)} />}
          <text x={x + cellWidth / 2} y={decodeY + 4}>{packet.label}</text>
        </g>
      })}
      <g className="protocol-summary">
        <line x1={activeStart} x2={activeEnd} y1="226" y2="226" />
        <text x={(activeStart + activeEnd) / 2} y="224">{`1 frame · ${Math.min(request.length, 8)} data bytes`}</text>
      </g>
    </>
  }

  const renderGpio = () => {
    const outerPadding = 9
    const bankGap = 14
    const bankWidth = (width - outerPadding * 2 - bankGap) / 2
    const bankSeparatorX = outerPadding + bankWidth + bankGap / 2
    const renderBank = (bank: number) => {
      const bankStart = outerPadding + bank * (bankWidth + bankGap)
      const bankEnd = bankStart + bankWidth
      const directionDivider = bankStart + bankWidth * .34
      const valueDivider = bankStart + bankWidth * .62
      const indicatorDivider = bankStart + bankWidth * .81
      const directionX = (directionDivider + valueDivider) / 2
      const valueX = (valueDivider + indicatorDivider) / 2
      const indicatorX = indicatorDivider + (bankEnd - indicatorDivider) / 2
      const firstLine = bank * gpioRowsPerBank

      return <g className={`gpio-bank gpio-bank-${bank + 1}`} key={bank}>
        <g className="protocol-grid gpio-grid">
          {[directionDivider, valueDivider, indicatorDivider].map((x) =>
            <line className="gpio-column-divider" key={x} x1={x} x2={x} y1="3" y2={gpioSummaryY - 12} />,
          )}
          {Array.from({ length: gpioRowsPerBank + 1 }, (_, index) => {
            const y = 18 + index * GPIO_ROW_HEIGHT
            return <line className="gpio-row-divider" key={y} x1={bankStart} x2={bankEnd} y1={y} y2={y} />
          })}
        </g>
        <g className="protocol-axis gpio-axis">
          <text className="gpio-column-heading gpio-line-heading" x={bankStart + 3} y="14">GPIOx_IOy</text>
          <text className="gpio-column-heading gpio-direction-heading" textAnchor="middle" x={directionX} y="14">INPUT/OUTPUT</text>
          <text className="gpio-column-heading gpio-value-heading" textAnchor="middle" x={valueX} y="14">HIGH/LOW</text>
          <text className="gpio-column-heading gpio-indicator-heading" textAnchor="middle" x={indicatorX} y="14">INDICATOR</text>
        </g>
        {Array.from({ length: gpioRowsPerBank }, (_, row) => {
          const line = firstLine + row
          if (line >= gpioLineCount) return null
          const centerY = 25 + row * GPIO_ROW_HEIGHT
          const level = gpioValues[line]
          const high = level === 1
          const direction = gpioOutputLines?.[line] === undefined
            ? '—'
            : gpioOutputLines[line]
              ? 'OUTPUT'
              : 'INPUT'
          return <g className="gpio-line" key={line}>
            <text className="gpio-line-label" x={bankStart + 3} y={centerY + 4}>{`GPIO${gpioControllerIndex ?? 0}_IO${line}`}</text>
            <text className="gpio-direction-label" textAnchor="middle" x={directionX} y={centerY + 4}>{direction}</text>
            <text className={`gpio-value-label ${high ? 'high' : 'low'}`} textAnchor="middle" x={valueX} y={centerY + 4}>{level === -1 ? '—' : high ? 'HIGH' : 'LOW'}</text>
            {level !== -1 && <circle className={`gpio-value-indicator ${high ? 'high' : 'low'}`} cx={indicatorX} cy={centerY} r="4" />}
          </g>
        })}
      </g>
    }

    return <>
      {renderBank(0)}
      <g className="gpio-bank-separator">
        <line x1={bankSeparatorX} x2={bankSeparatorX} y1="3" y2={gpioSummaryY - 12} />
      </g>
      {renderBank(1)}
      <g className="protocol-summary">
        <line x1={outerPadding} x2={width - outerPadding} y1={gpioSummaryY} y2={gpioSummaryY} />
        <text x={width / 2} y={gpioSummaryY - 2}>{`${gpioLineCount} GPIO lines · ${gpioRowsPerBank} + ${gpioLineCount - gpioRowsPerBank} bank split`}</text>
      </g>
    </>
  }

  const ariaLabel = bus === 'i2c'
    ? `I2C timing diagram with ${i2cDataBytes} bytes and ${i2cFrames.length * 9} clock pulses`
    : bus === 'uart'
      ? `UART 8N1 timing diagram with ${byteCount} frames`
      : bus === 'can'
        ? `CAN timing diagram with ${Math.min(request.length, 8)} data bytes`
        : `GPIO line-state table with ${gpioLineCount} lines`

  return <div className={`spi-timing-frame protocol-timing-frame protocol-${bus}`}>
    <div className="spi-timing-scroll" onWheel={handleWheel} ref={scrollRef}>
      <svg
        aria-label={ariaLabel}
        className="spi-timing-svg protocol-timing-svg"
        height={svgHeight}
        ref={svgRef}
        role="img"
        viewBox={`0 0 ${width} ${svgHeight}`}
        width={width}
      >
        <rect className="spi-timing-background" height={svgHeight} width={width} />
        {bus === 'i2c' ? renderI2c() : bus === 'uart' ? renderUart() : bus === 'can' ? renderCan() : renderGpio()}
      </svg>
    </div>
    <button
      aria-label={`Download visible ${bus.toUpperCase()} timing diagram as PNG`}
      className="spi-timing-download"
      onClick={downloadPng}
      title={`Download visible ${bus.toUpperCase()} timing diagram as PNG`}
      type="button"
    >
      <Download aria-hidden="true" size={12} />
      PNG
    </button>
  </div>
}

function ScopeHeader({ title, detail, pins, synthesized = true }: { title: string; detail: string; pins: string[]; synthesized?: boolean }) {
  return (
    <header className="scope-head">
      <strong>{title}</strong>
      <small title={detail}>{detail}</small>
      {synthesized && <span className="chip" title="Drawn from the transaction bytes; not captured signal timing.">Synthesized</span>}
      <div aria-label="Active pins" className="signal-pin-rail">{pins.map((pin) => <i key={pin}>{pin}</i>)}</div>
    </header>
  )
}

export function BusSignalScope({
  gpioControllerIndex,
  i2cAddress,
  transaction,
}: BusSignalScopeProps) {
  const bus = transaction.busType.toLowerCase()
  const signals = synthesizeTransaction(transaction, bus, { i2cAddress })
  if (!signals || !supportsSignalScope(bus)) return null
  const gpioLineCount = Math.max(transaction.request.length, transaction.response.length)
  if (bus === 'spi') {
    return <section className="bus-signal-scope bus-spi">
      <ScopeHeader
        detail="Drawn as mode 0 · /CS active low · 8 clocks/byte · half-cycle gap"
        pins={['/CS', 'SCLK', 'MOSI', 'MISO']}
        title="SPI signal scope"
      />
      <SpiTimingDiagram signals={signals} transaction={transaction} />
    </section>
  }
  const scopeCopy = {
    i2c: {
      title: 'I2C signal scope',
      detail: 'START · address + R/W · MSB first · 8 data clocks + ACK/NACK · repeated START · STOP',
      pins: ['SCL', 'SDA'],
    },
    uart: {
      title: 'UART signal scope',
      detail: '8N1 · idle high · start low · 8 data bits LSB first · stop high',
      pins: ['TX', 'RX'],
    },
    can: {
      title: 'CAN signal scope',
      detail: 'Standard 2.0A · 11-bit ID · DLC · CRC · ACK',
      pins: ['CAN_TX', 'CAN_RX'],
    },
    gpio: {
      title: 'GPIO line states',
      detail: `${gpioLineCount} lines · ${gpioRowsPerBankLabel(gpioLineCount)} banks · current I/O`,
      pins: gpioLineCount > 0 ? [`G0…G${gpioLineCount - 1}`] : ['No lines'],
    },
  }[bus as DecodedBus]
  return <section className={`bus-signal-scope bus-${bus}${bus === 'gpio' ? ' gpio-line-state-scope' : ''}`}>
    <ScopeHeader
      detail={scopeCopy.detail}
      pins={scopeCopy.pins}
      synthesized={bus !== 'gpio'}
      title={bus === 'gpio' ? 'GPIO Line State View' : scopeCopy.title}
    />
    <ProtocolTimingDiagram
      bus={bus as DecodedBus}
      gpioControllerIndex={gpioControllerIndex}
      signals={signals}
      transaction={transaction}
    />
  </section>
}
