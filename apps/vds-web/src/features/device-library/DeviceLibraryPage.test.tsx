import { fireEvent, screen, waitFor, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { beforeEach, describe, expect, it, vi } from 'vitest'

import { DeviceLibraryPage } from './DeviceLibraryPage'
import { renderRoute } from '../../test/render'

describe('device library', () => {
  beforeEach(() => {
    window.localStorage.clear()
    vi.stubGlobal('fetch', vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input)
      if (url.endsWith('/api/v1/device-packages') && !init?.method) {
        return new Response(JSON.stringify([
          { id: 'micron-mt25ql256aba8esf-0sit', name: 'Micron MT25QL256ABA8ESF-0SIT', version: '0.1.0', bus: 'spi' },
          { id: 'atmel-at24c256', name: 'Atmel AT24C256', version: '1.0.0', bus: 'i2c' },
        ]), { status: 200, headers: { 'Content-Type': 'application/json' } })
      }
      if (url.endsWith('/api/v1/registry/packages')) {
        return new Response(JSON.stringify([
          { id: 'atmel-at24c128', name: 'Atmel AT24C128', version: '1.0.0', bus: 'i2c', image: 'ghcr.io/vds4e/vds4e-atmel-at24c128:1.0.0' },
          { id: 'ethernet-icmp-host', name: 'Ethernet ICMP Host', version: '0.1.0', bus: 'ethernet', image: 'ghcr.io/vds4e/vds4e-ethernet-icmp-host:0.1.0' },
        ]), { status: 200, headers: { 'Content-Type': 'application/json' } })
      }
      if (url.endsWith('/api/v1/device-packages/import')) {
        return new Response(JSON.stringify({
          id: 'imported-sensor',
          name: 'Imported Sensor',
          version: '1.0.0',
          bus: 'i2c',
        }), { status: 201, headers: { 'Content-Type': 'application/json' } })
      }
      return new Response('{}', { status: 404, headers: { 'Content-Type': 'application/json' } })
    }))
  })

  it('renders the package-service catalog and selected details', async () => {
    renderRoute(<DeviceLibraryPage />)

    expect(screen.getByRole('heading', { level: 1, name: 'Device Library' })).toBeInTheDocument()
    expect(await screen.findByText('Micron MT25QL256ABA8ESF-0SIT', { selector: 'h2' })).toBeInTheDocument()
    expect(screen.getByText('2 local packages')).toBeInTheDocument()
    expect(screen.getByRole('button', { name: 'Import Package' })).toBeEnabled()
    expect(screen.queryByText(/Packages are installed into/)).not.toBeInTheDocument()
  })

  it('filters installed packages and changes the detail selection', async () => {
    renderRoute(<DeviceLibraryPage />)

    expect(await screen.findByRole('button', { name: /Micron MT25QL256/i })).toHaveAttribute('aria-pressed', 'true')

    await userEvent.type(screen.getByRole('searchbox', { name: 'Search device packages' }), 'micron')
    expect(screen.getByRole('button', { name: /Micron MT25QL256/i })).toBeInTheDocument()
    expect(screen.queryByRole('button', { name: /Atmel AT24C256/i })).not.toBeInTheDocument()
    expect(screen.getByText('1 of 2 local packages')).toBeInTheDocument()

    await userEvent.clear(screen.getByRole('searchbox', { name: 'Search device packages' }))
    await userEvent.click(screen.getByRole('button', { name: 'I2C' }))
    expect(screen.queryByRole('button', { name: /Micron MT25QL256/i })).not.toBeInTheDocument()
    await userEvent.click(screen.getByRole('button', { name: 'All' }))

    await userEvent.clear(screen.getByRole('searchbox', { name: 'Search device packages' }))
    await userEvent.click(screen.getByRole('button', { name: /Atmel AT24C256/i }))
    expect(screen.getByText('Atmel AT24C256', { selector: 'h2' })).toBeInTheDocument()
    expect(screen.getByText('Installed', { selector: '.package-install-state strong' })).toBeInTheDocument()
    expect(screen.getByRole('link', { name: 'Add Device' })).toHaveAttribute('href', '/devices?add=1')
  })

  it('uploads a selected package directory and adds it to the catalog', async () => {
    renderRoute(<DeviceLibraryPage />)
    const manifest = new File(['manifest'], 'device-package.yaml', { type: 'text/yaml' })
    Object.defineProperty(manifest, 'webkitRelativePath', { value: 'imported-sensor/device-package.yaml' })

    fireEvent.change(screen.getByLabelText('Choose device package directory'), {
      target: { files: [manifest] },
    })

    expect(await screen.findByText('Imported Sensor', { selector: 'h2' })).toBeInTheDocument()
    expect(screen.getByText('Imported Sensor installed')).toBeInTheDocument()
    await waitFor(() => expect(fetch).toHaveBeenCalledWith(
      '/api/v1/device-packages/import',
      expect.objectContaining({ method: 'POST' }),
    ))
  })

  it('switches to the registry tab, searches and views package details', async () => {
    renderRoute(<DeviceLibraryPage />)

    expect(await screen.findByRole('button', { name: /Installed/i })).toBeInTheDocument()
    const registryTab = screen.getByRole('button', { name: /Registry/i })
    await userEvent.click(registryTab)

    expect(await screen.findByText('ghcr.io/vds4e/vds4e-atmel-at24c128:1.0.0')).toBeInTheDocument()
    expect(screen.getByRole('button', { name: /Ethernet ICMP Host/i })).toBeInTheDocument()

    await userEvent.type(screen.getByRole('searchbox', { name: 'Search device packages' }), 'icmp')
    expect(screen.getByRole('button', { name: /Ethernet ICMP Host/i })).toBeInTheDocument()
    expect(screen.queryByRole('button', { name: /Atmel AT24C128/i })).not.toBeInTheDocument()
  })

  it('installs with the keyboard from inside a selectable row', async () => {
    renderRoute(<DeviceLibraryPage />)
    await userEvent.click(await screen.findByRole('button', { name: /Registry/i }))
    const row = await screen.findByRole('button', { name: /Atmel AT24C128/i })
    within(row).getByRole('button', { name: 'Install' }).focus()
    await userEvent.keyboard('{Enter}')
    await waitFor(() => expect(fetch).toHaveBeenCalledWith('/api/v1/registry/install', expect.objectContaining({ method: 'POST' })))
  })

  it('uninstalls a package and shows why the server refused', async () => {
    const answers = [
      new Response(JSON.stringify({ code: 'device_package_in_use', message: 'in use by device(s): sensor-a' }), { status: 409 }),
      new Response(null, { status: 204 }),
    ]
    const catalogFetch = vi.mocked(fetch).getMockImplementation()!
    vi.mocked(fetch).mockImplementation(async (input, init) =>
      init?.method === 'DELETE' ? answers.shift()! : catalogFetch(input, init))
    renderRoute(<DeviceLibraryPage />)

    await userEvent.click(await screen.findByRole('button', { name: 'Uninstall' }))
    await userEvent.click(screen.getByRole('button', { name: 'Uninstall package' }))
    expect(await screen.findByText('in use by device(s): sensor-a')).toBeInTheDocument()
    expect(screen.getByText('2 local packages')).toBeInTheDocument()

    await userEvent.click(screen.getByRole('button', { name: 'Uninstall' }))
    await userEvent.click(screen.getByRole('button', { name: 'Uninstall package' }))
    expect(await screen.findByText('1 local package')).toBeInTheDocument()
    expect(fetch).toHaveBeenCalledWith(
      '/api/v1/device-packages/micron-mt25ql256aba8esf-0sit',
      expect.objectContaining({ method: 'DELETE' }),
    )
  })

  it('shows why an installed package cannot be used', async () => {
    vi.mocked(fetch).mockImplementation(async (input) => new Response(JSON.stringify(
      String(input).endsWith('/api/v1/device-packages')
        ? [{ id: 'broken', name: 'broken', version: '', bus: '', error: 'manifest is not valid' }]
        : [],
    ), { status: 200 }))
    renderRoute(<DeviceLibraryPage />)

    expect(await screen.findByRole('alert')).toHaveTextContent('manifest is not valid')
    expect(screen.getByRole('button', { name: 'Uninstall' })).toBeEnabled()
    expect(screen.queryByRole('link', { name: 'Add Device' })).not.toBeInTheDocument()
  })

  it('surfaces API errors with a Retry action instead of pretending the catalog is empty', async () => {
    let failInstalled = true
    vi.mocked(fetch).mockImplementation(async (input) => {
      const url = String(input)
      if (url.endsWith('/api/v1/device-packages')) {
        if (failInstalled) {
          return new Response(JSON.stringify({ code: 'internal', message: 'package store offline' }), {
            status: 500,
            headers: { 'Content-Type': 'application/json' },
          })
        }
        return new Response(JSON.stringify([
          { id: 'atmel-at24c256', name: 'Atmel AT24C256', version: '1.0.0', bus: 'i2c' },
        ]), { status: 200, headers: { 'Content-Type': 'application/json' } })
      }
      if (url.endsWith('/api/v1/registry/packages')) {
        return new Response(JSON.stringify([]), { status: 200, headers: { 'Content-Type': 'application/json' } })
      }
      return new Response('{}', { status: 404 })
    })

    renderRoute(<DeviceLibraryPage />)

    expect(await screen.findByText('Installed package catalog unavailable')).toBeInTheDocument()
    expect(screen.getByText('package store offline')).toBeInTheDocument()
    expect(screen.queryByText('No device packages installed')).not.toBeInTheDocument()

    failInstalled = false
    await userEvent.click(screen.getByRole('button', { name: 'Retry' }))
    expect(await screen.findByText('Atmel AT24C256', { selector: 'h2' })).toBeInTheDocument()
  })
})
