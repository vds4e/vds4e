import { afterEach, describe, expect, it, vi } from 'vitest'

import { downloadFile, jsonFileName } from './download'

describe('downloadFile', () => {
  afterEach(() => {
    vi.restoreAllMocks()
    vi.unstubAllGlobals()
  })

  function stubBrowser() {
    const blobs: Blob[] = []
    const saved: { href: string; name: string }[] = []
    const revoked: string[] = []
    vi.stubGlobal('URL', class extends URL {
      static createObjectURL = (blob: Blob) => { blobs.push(blob); return 'blob:file' }
      static revokeObjectURL = (url: string) => { revoked.push(url) }
    })
    vi.spyOn(HTMLAnchorElement.prototype, 'click').mockImplementation(function click(this: HTMLAnchorElement) {
      saved.push({ href: this.href, name: this.download })
    })
    return { blobs, saved, revoked }
  }

  it('saves text under the given name and type, then cleans up', async () => {
    const { blobs, saved, revoked } = stubBrowser()
    downloadFile('time,value', 'capture.csv', 'text/csv')

    expect(saved).toEqual([{ href: 'blob:file', name: 'capture.csv' }])
    expect(blobs[0].type).toBe('text/csv')
    expect(await blobs[0].text()).toBe('time,value')
    expect(revoked).toEqual(['blob:file'])
    expect(document.querySelector('a')).toBeNull()
  })

  it('saves an existing blob unchanged', () => {
    const { blobs } = stubBrowser()
    const blob = new Blob(['<testsuite/>'], { type: 'application/xml' })
    downloadFile(blob, 'result.xml')
    expect(blobs).toEqual([blob])
  })

  it('makes a safe file name from a document name', () => {
    expect(jsonFileName('My Flow / v2')).toBe('my-flow-v2.json')
  })
})
