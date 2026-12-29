export type DigitalLogicLevel = 0 | 1 | -1 // -1 is a level that is not known

export interface WaveformSample {
  timeNs: number
  value: DigitalLogicLevel
}

export type ProtocolPacketType =
  | 'start'
  | 'stop'
  | 'address'
  | 'data'
  | 'ack'
  | 'nack'
  | 'control'
  | 'error'
  | 'edge'

export interface ProtocolPacket {
  id: string
  transactionId?: number
  bus: string
  deviceId: string
  channelId?: string
  startTimeNs: number
  endTimeNs: number
  type: ProtocolPacketType
  label: string
  detail?: string
  byte?: number
  hex?: string
  bits?: number[]
}

export interface WaveformChannel {
  id: string
  name: string
  bus: string
  deviceId: string
  pinType: string
  color: string
  visible: boolean
  samples: WaveformSample[]
  packets: ProtocolPacket[]
}
