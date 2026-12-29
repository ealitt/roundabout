import { describe, expect, it } from 'vitest'
import { roomText, weigh } from '../../src/store/room.js'

describe('room on the device', () => {
  it('adds up pictures and number lists wherever they sit', () => {
    const model = { positions: new Float32Array(300), index: new Uint32Array(100), pages: [new Blob([new Uint8Array(50)])], name: 'pot' }
    expect(weigh(model)).toBe(1200 + 400 + 50 + 3)
    expect(weigh(null)).toBe(0)
    expect(weigh(new ArrayBuffer(12))).toBe(12)
  })
  it('says sizes the way people read them', () => {
    expect(roomText(0)).toBe('nothing')
    expect(roomText(2e5)).toBe('under 1 MB')
    expect(roomText(149.6e6)).toBe('150 MB')
    expect(roomText(1.52e9)).toBe('1.5 GB')
  })
})
